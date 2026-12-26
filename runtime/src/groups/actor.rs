//! A device engine is thread-affine. Commands cross the thread boundary,
//! never driver pointers, OS handles, the policy journal or a session file.
use super::*;
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};

pub(super) enum Work {
    Authorize(u64, u64),
    Share(bool),
    Interest,
    Check(Option<Request>),
    Yield(Option<Request>),
    Tick,
    Start(App, Placement),
    Stop(String),
}
impl Work {
    fn operation(&self) -> Operation {
        match self {
            Self::Authorize(..) | Self::Share(_) => Operation::Authorize,
            Self::Interest => Operation::Interest,
            Self::Check(_) => Operation::SafePoint,
            Self::Yield(_) => Operation::Park,
            Self::Tick => Operation::Schedule,
            Self::Start(..) => Operation::Start,
            Self::Stop(_) => Operation::Stop,
        }
    }
    fn execute(self, e: &mut Engine, r: &mut WorkerReport) -> Result<Answer> {
        match self {
            Self::Authorize(home, busy) => e.authorize(home, busy)?,
            Self::Share(_partitioned) => {
                e.authorize_shared()?;
                #[cfg(windows)]
                {
                    e.partitioned = _partitioned;
                }
            }
            Self::Check(req) => e.can_yield(req.as_ref(), r)?,
            Self::Yield(req) => e.yield_group(req.as_ref(), r)?,
            Self::Interest => return Ok(Answer::Interest(e.interest(r)?)),
            Self::Tick => e.tick(r)?,
            Self::Start(a, p) => return Ok(Answer::Started(e.start(&a, r, &p)?)),
            Self::Stop(key) => {
                ensure!(e.contains(&key), "No matching worker.");
                e.stop(&key, r)?
            }
        }
        Ok(Answer::Done)
    }
}
pub(super) enum Answer {
    Observed,
    Done,
    Interest(Option<Request>),
    Started(V),
}

struct Job {
    serial: u64,
    work: Work,
    report: WorkerReport,
}
struct Completion {
    serial: u64,
    result: Result<Answer>,
    report: WorkerReport,
    owner: Option<String>,
    occupied: bool,
    #[cfg(windows)]
    reserved: (u64, u64),
}

struct Mailbox {
    tx: SyncSender<Job>,
    rx: Receiver<Completion>,
}
impl Mailbox {
    fn new() -> Result<Self> {
        let (tx, jobs) = mpsc::sync_channel::<Job>(1);
        let (finished, rx) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("GPU group".into())
            .spawn(move || {
                let mut engine = Engine::default();
                while let Ok(Job {
                    serial,
                    work,
                    mut report,
                }) = jobs.recv()
                {
                    let result = work.execute(&mut engine, &mut report);
                    // A failed launch can retire a worker before it was published.
                    report.rows.retain(|key, _| engine.contains(key));
                    debug_assert_eq!(engine.empty(), report.rows.is_empty());
                    if finished
                        .send(Completion {
                            serial,
                            result,
                            report,
                            owner: engine.owner.clone(),
                            occupied: engine.occupied(),
                            #[cfg(windows)]
                            reserved: engine.reserved(),
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })?;
        Ok(Self { tx, rx })
    }
}

#[derive(Default)]
pub(super) struct Slot {
    mailbox: Option<Mailbox>,
    serial: u64,
    pending: Option<(Operation, Instant)>,
    pub owner: Option<String>,
    occupied: bool,
    keys: Vec<String>,
    #[cfg(windows)]
    pub reserved: (u64, u64),
}
impl Slot {
    pub fn occupied(&self) -> bool {
        self.owner.is_some() || self.occupied || self.busy()
    }
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }
    pub fn empty(&self) -> bool {
        !self.busy() && self.keys.is_empty() && !self.occupied()
    }
    pub fn contains(&self, k: &str) -> bool {
        self.keys.iter().any(|v| v == k)
    }
    pub fn status(&self, slot: u64) -> Option<Pending> {
        let (operation, since) = self.pending?;
        let elapsed_ms = since.elapsed().as_millis() as u64;
        (elapsed_ms >= 250).then_some(Pending {
            slot,
            operation,
            serial: self.serial,
            elapsed_ms: elapsed_ms / 250 * 250,
        })
    }
    pub fn submit(&mut self, work: Work, r: &RoutingReport) -> Result<()> {
        ensure!(!self.busy(), "Command already in flight.");
        let operation = work.operation();
        if self.mailbox.is_none() {
            self.mailbox = Some(Mailbox::new()?);
        }
        let serial = self
            .serial
            .checked_add(1)
            .context("Operation sequence exhausted.")?;
        let mut report = WorkerReport::default();
        for key in &self.keys {
            report.rows.insert(
                key.clone(),
                r.workers
                    .rows
                    .get(key)
                    .context("Missing worker row.")?
                    .clone(),
            );
        }
        self.mailbox
            .as_ref()
            .unwrap()
            .tx
            .try_send(Job {
                serial,
                work,
                report,
            })
            .map_err(|_| anyhow::anyhow!("Device worker channel unavailable."))?;
        self.serial = serial;
        self.pending = Some((operation, Instant::now()));
        Ok(())
    }
    // Keep the reservation on disconnect or stale completion. Neither
    // proves that a mapping was released. Never reissue the command.
    pub fn poll(&mut self, r: &mut RoutingReport) -> Result<Option<Answer>> {
        if !self.busy() {
            return Ok(None);
        }
        let c = match self.mailbox.as_ref().unwrap().rx.try_recv() {
            Ok(c) => c,
            Err(TryRecvError::Empty) => return Ok(None),
            Err(TryRecvError::Disconnected) => bail!("Lost device worker. Group remains reserved."),
        };
        self.complete(r, c).map(Some)
    }
    fn complete(&mut self, r: &mut RoutingReport, mut c: Completion) -> Result<Answer> {
        ensure!(
            self.busy() && self.serial == c.serial,
            "Stale device completion."
        );
        let (operation, _) = self.pending.take().unwrap();
        self.owner = c.owner;
        self.occupied = c.occupied;
        #[cfg(windows)]
        {
            self.reserved = c.reserved;
        }
        let dst = &mut r.workers;
        for key in self.keys.drain(..) {
            dst.rows.remove(&key);
        }
        self.keys = c.report.rows.keys().cloned().collect();
        dst.rows.append(&mut c.report.rows);
        dst.events.append(&mut c.report.events);
        if c.report.warning.is_some() {
            dst.warning = c.report.warning;
        }
        #[cfg(windows)]
        if let Some(pid) = c.report.controller {
            dst.controller = Some(pid);
            dst.telemetry = c.report.telemetry;
        }
        // Tick runs independently of the next user command. Its error
        // belongs to this report. Keep the reported reservation, then
        // let the next command pass its own engine checks.
        match (operation, c.result) {
            (Operation::Schedule, Err(e)) => {
                dst.warning = Some(e.to_string());
                Ok(Answer::Observed)
            }
            (_, result) => result,
        }
    }
}

impl Router {
    // Only already-granted, independent slots may progress during a
    // transaction. Never grant or schedule a conflicting parked engine.
    fn advance_peers(&mut self, mask: u64, protected: u64, r: &mut RoutingReport) {
        let home = self.physical(mask) | protected;
        let single = self.all.len() == 1;
        for (&id, slot) in &mut self.engines {
            if id == mask || (!self.adaptive.concurrent && (single || id & home != 0)) {
                continue;
            }
            if let Err(err) = slot.poll(r) {
                r.workers.warning = Some(err.to_string());
                continue;
            }
            if !slot.busy() && slot.owner.is_some() {
                if let Err(err) = slot.submit(Work::Tick, r) {
                    r.workers.warning = Some(err.to_string());
                }
            }
        }
    }

    pub(super) fn finish(
        &mut self,
        mask: u64,
        protected: u64,
        r: &mut RoutingReport,
    ) -> Result<Answer> {
        let mut next = Instant::now() + Duration::from_millis(15);
        loop {
            if let Some(answer) = self.engines.get_mut(&mask).unwrap().poll(r)? {
                return Ok(answer);
            }
            if Instant::now() >= next {
                self.advance_peers(mask, protected, r);
                self.emit(r, None)?;
                next = Instant::now() + Duration::from_millis(15);
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    pub(super) fn call(&mut self, mask: u64, work: Work, r: &mut RoutingReport) -> Result<Answer> {
        self.call_for(mask, work, 0, r)
    }
    // While negotiating a set, a previously checked peer cannot change
    // owners between its safe-point check and its yield.
    pub(super) fn call_for(
        &mut self,
        mask: u64,
        work: Work,
        protected: u64,
        r: &mut RoutingReport,
    ) -> Result<Answer> {
        if self.engines[&mask].busy() {
            self.finish(mask, protected, r)?;
        }
        self.engines.get_mut(&mask).unwrap().submit(work, r)?;
        self.finish(mask, protected, r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device() -> (Slot, Receiver<Job>, SyncSender<Completion>) {
        let (tx, jobs) = mpsc::sync_channel(1);
        let (reply, rx) = mpsc::sync_channel(1);
        let slot = Slot {
            mailbox: Some(Mailbox { tx, rx }),
            ..Slot::default()
        };
        (slot, jobs, reply)
    }
    fn released(serial: u64) -> Completion {
        Completion {
            serial,
            result: Ok(Answer::Done),
            report: WorkerReport::default(),
            owner: None,
            occupied: false,
            #[cfg(windows)]
            reserved: (0, 0),
        }
    }
    #[test]
    fn only_the_current_receipt_can_retire_a_worker() -> Result<()> {
        let (mut slot, jobs, _reply) = device();
        let mut r = RoutingReport::default();
        r.workers.rows.insert("a".into(), json!({"pid": 1}));
        slot.owner = Some("a".into());
        slot.keys.push("a".into());
        slot.submit(Work::Stop("a".into()), &r)?;
        let job = jobs.try_recv()?;
        assert!(slot.submit(Work::Tick, &r).is_err());
        for serial in [job.serial - 1, job.serial + 1] {
            assert!(slot.complete(&mut r, released(serial)).is_err());
            assert!(slot.busy() && slot.occupied());
            assert_eq!(slot.owner.as_deref(), Some("a"));
            assert_eq!(r.workers.rows["a"]["pid"], 1);
        }
        slot.complete(&mut r, released(job.serial))?;
        assert!(slot.empty() && r.workers.rows.is_empty());
        assert!(slot.complete(&mut r, released(job.serial)).is_err());
        slot.submit(Work::Tick, &r)?;
        assert!(slot.complete(&mut r, released(job.serial)).is_err());
        assert!(slot.busy());
        Ok(())
    }
    #[test]
    fn disconnected_device_stays_reserved_even_before_first_owner() -> Result<()> {
        let (mut slot, jobs, reply) = device();
        let mut r = RoutingReport::default();
        slot.submit(Work::Tick, &r)?;
        drop(reply);
        assert!(slot.poll(&mut r).is_err());
        assert!(slot.busy() && slot.occupied() && !slot.empty());
        assert!(slot.submit(Work::Tick, &r).is_err());
        assert_eq!(jobs.try_iter().count(), 1);
        Ok(())
    }
    #[test]
    fn delayed_completion_allows_only_disjoint_owners_to_progress() -> Result<()> {
        let (mut slow, jobs, reply) = device();
        let (mut peer, independent, _tx) = device();
        let (mut overlap, conflicting, _tx2) = device();
        let mut r = RoutingReport::default();
        slow.submit(Work::Tick, &r)?;
        let serial = jobs.try_recv()?.serial;
        peer.owner = Some("other".into());
        overlap.owner = Some("overlap".into());
        let mut router = Router {
            all: vec!["a".into(), "b".into(), "c".into()],
            engines: BTreeMap::from([(3, slow), (4, peer), (2, overlap)]),
            ..Router::default()
        };
        assert!(router.conflicts(1).contains(&3));
        // Device 3 cannot complete until 4 has actually advanced.
        let sender = std::thread::spawn(move || {
            let job = independent.recv_timeout(Duration::from_secs(3)).unwrap();
            assert!(matches!(job.work, Work::Tick));
            assert!(reply.send(released(serial)).is_ok());
        });
        router.finish(3, 0, &mut r)?;
        sender.join().unwrap();
        assert!(conflicting.try_recv().is_err());
        assert!(router.conflicts(1).is_empty());
        assert!(router.engines[&4].busy());
        Ok(())
    }
    #[test]
    fn tick_failure_is_not_a_stop_receipt() -> Result<()> {
        let (mut slot, jobs, reply) = device();
        let mut r = RoutingReport::default();
        slot.submit(Work::Tick, &r)?;
        let mut failure = released(jobs.try_recv()?.serial);
        failure.occupied = true;
        failure.result = Err(anyhow::anyhow!("restore unconfirmed"));
        assert!(reply.send(failure).is_ok());
        assert!(matches!(slot.poll(&mut r)?, Some(Answer::Observed)));
        assert!(slot.occupied() && !slot.busy());
        assert_eq!(r.workers.warning.as_deref(), Some("restore unconfirmed"));
        slot.submit(Work::Stop("b".into()), &r)?;
        let mut denied = released(jobs.try_recv()?.serial);
        denied.occupied = true;
        denied.result = Err(anyhow::anyhow!("worker busy"));
        assert!(reply.send(denied).is_ok());
        assert_eq!(slot.poll(&mut r).err().unwrap().to_string(), "worker busy");
        assert!(slot.occupied());
        Ok(())
    }
    #[test]
    fn exhausted_sequence_never_dispatches() {
        let (mut slot, jobs, _reply) = device();
        slot.serial = u64::MAX;
        assert!(slot.submit(Work::Tick, &RoutingReport::default()).is_err());
        assert!(!slot.busy() && jobs.try_recv().is_err());
    }

    #[test]
    fn a_group_transaction_keeps_all_checked_owners_stable() {
        let (mut peer, jobs, _reply) = device();
        let mut router = Router {
            all: vec!["a".into(), "b".into()],
            ..Router::default()
        };
        peer.owner = Some("b".into());
        router.engines.insert(2, peer);
        let mut r = RoutingReport::default();
        router.advance_peers(1, 3, &mut r);
        assert!(jobs.try_recv().is_err());
        router.advance_peers(1, 1, &mut r);
        assert!(jobs.try_recv().is_ok());
    }
}
