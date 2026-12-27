//! The receive counter and the CUDA driver are the only native handoff boundaries.
use crate::{
    catalog::App,
    policy::{class, Policy},
    session::Owned,
    *,
};
use groups::WorkerReport;
use std::{
    collections::BTreeMap,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::process::CommandExt,
    },
    sync::atomic::{AtomicU32, Ordering::SeqCst},
};
mod driver;
mod gate;
use driver::{Action, Driver, LOCKED, PARKED, RUNNING};
use gate::Gate;
#[path = "checkpoint.rs"]
mod checkpoint;
type CudaFn = unsafe extern "C" fn(i32, *mut libc::c_void) -> i32;

struct Worker {
    child: Guardian,
    pid: u32,
    born: u64,
    plan: groups::Placement,
    gate: Gate,
    native_peak: Option<u64>,
    managed: bool,
    storage: Option<std::cell::RefCell<checkpoint::Storage>>,
    server: server::Server,
    rank: u8,
    engine: u32,
    created: u64,
    baseline: u32,
    pending: Option<Instant>,
    preempt: bool,
    // An interrupted job has no reason to send a new HTTP request. It must
    // stay eligible even when no client polls its status.
    resume: bool,
}
mod worker;
pub(crate) use worker::guard;
use worker::Guardian;
/// Only a pre-admission restore may roll back. After a save or unlock
/// the next observation cannot authorize replay of the driver operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PendingEffect {
    Save,
    Restore,
    Admit,
}
#[derive(Clone)]
struct Unconfirmed {
    key: String,
    effect: PendingEffect,
}
#[derive(Default)]
pub struct Engine {
    workers: BTreeMap<String, Worker>,
    pub(super) owner: Option<String>,
    // From the first restore call until confirmed admission or rollback,
    // the GPU set cannot be offered to a different engine.
    uncertain: Option<Unconfirmed>,
    runtime: Option<(Driver, Policy)>,
    since: Option<Instant>,
    retry: Option<Instant>,
}
mod transfer;
#[cfg(test)]
use transfer::freeze_mode;
fn demand(owner: bool, resume: bool, baseline: u32, count: u32) -> bool {
    !owner && (resume || count != baseline)
}

impl Engine {
    pub fn occupied(&self) -> bool {
        self.owner.is_some() || self.uncertain.is_some()
    }
    pub fn empty(&self) -> bool {
        self.workers.is_empty()
    }
    pub fn contains(&self, key: &str) -> bool {
        self.workers.contains_key(key)
    }
    // The router already received the joint admission grant from Lean.
    pub fn authorize_shared(&mut self) -> Result<()> {
        ensure!(self.empty(), "Shared lease needs a fresh worker.");
        self.runtime = Some((Driver::new()?, Policy::new()?));
        Ok(())
    }
    pub fn authorize(&mut self, mask: u64, occupied: u64) -> Result<()> {
        ensure!(
            self.uncertain.is_none(),
            "Unconfirmed GPU restore. Keep the group reserved."
        );
        if self.runtime.is_none() {
            self.runtime = Some((Driver::new()?, Policy::new()?));
        }
        self.runtime.as_mut().unwrap().1.authorize(mask, occupied)
    }
    pub fn interest(&mut self, state: &mut WorkerReport) -> Result<Option<groups::Request>> {
        let mut waiting = self.collect(state)?;
        waiting.sort_by_key(|r| r.2);
        let q = waiting.iter().map(|r| (r.1, r.2)).collect::<Vec<_>>();
        Ok(self
            .runtime
            .as_mut()
            .unwrap()
            .1
            .pick(0, 0, 0, &q)?
            .map(|i| {
                let (key, rank, since) = &waiting[i];
                groups::Request {
                    rank: *rank,
                    since: *since,
                    llama: self.workers[key].server.mode == "llama",
                }
            }))
    }
    pub fn can_yield(&mut self, req: Option<&groups::Request>, _: &mut WorkerReport) -> Result<()> {
        let w = &self.workers[self.owner.as_ref().context("Unconfirmed GPU restore.")?];
        let requester = req.filter(|r| r.llama).map(|r| r.rank);
        if let Some(r) = req {
            let elapsed = self.since.unwrap().elapsed().as_millis();
            ensure!(
                elapsed >= 350
                    && self
                        .runtime
                        .as_mut()
                        .unwrap()
                        .1
                        .pick(w.rank, elapsed, 250, &[(r.rank, r.since)])?
                        .is_some(),
                "Waiting for GPU group."
            );
        }
        if !w.server.idle()? {
            let p = &mut self.runtime.as_mut().unwrap().1;
            ensure!(
                requester.is_some()
                    && p.call(&format!(
                        "interrupt {} {} {} {}",
                        class(w.rank),
                        p.epoch,
                        class(requester.unwrap()),
                        u8::from(w.preempt)
                    ))? == "ok",
                "Waiting for an idle server before switching."
            );
        }
        Ok(())
    }
    pub fn yield_group(
        &mut self,
        req: Option<&groups::Request>,
        state: &mut WorkerReport,
    ) -> Result<()> {
        self.park(state, req.filter(|r| r.llama).map(|r| r.rank))
    }
    pub fn start(
        &mut self,
        a: &App,
        state: &mut WorkerReport,
        plan: &groups::Placement,
    ) -> Result<V> {
        self.park(state, None)?;
        let key = catalog::binding(a)?;
        self.grant(&key, Some((a, plan)), state)?;
        Ok(state.rows[&key].clone())
    }
    fn retire(&mut self, key: &str, state: &mut WorkerReport) -> Result<()> {
        let w = self.workers.get_mut(key).context("Worker exited.")?;
        w.child.close()?;
        let t = Instant::now();
        while host::started(w.engine) == Some(w.created) || host::started(w.pid) == Some(w.born) {
            ensure!(t.elapsed().as_secs() < 10, "App engine still running.");
            std::thread::sleep(Duration::from_millis(10))
        }
        if self.owner.as_deref() == Some(key)
            || self.uncertain.as_ref().is_some_and(|u| u.key == key)
        {
            self.runtime.as_mut().unwrap().1.ack("departed", w.rank)?;
            self.uncertain = None;

            self.owner = None;
        }
        self.workers.remove(key);
        state.rows.remove(key);
        Ok(())
    }
    pub fn stop(&mut self, key: &str, state: &mut WorkerReport) -> Result<()> {
        ensure!(
            !self.workers[key].resume,
            "An interrupted render is waiting to resume."
        );
        if self.owner.as_deref() == Some(key) {
            ensure!(
                self.workers[key].server.idle()?,
                "App is busy. Leave it running until its work finishes."
            );
        }
        self.retire(key, state)
    }
    fn collect(&mut self, state: &mut WorkerReport) -> Result<Vec<(String, u8, Instant)>> {
        let mut waiting = vec![];
        for key in self.workers.keys().cloned().collect::<Vec<_>>() {
            let w = self.workers.get_mut(&key).unwrap();
            if !w.alive() {
                state.worker(&key, "worker_exited", "intervention");
                self.retire(&key, state)?;
                continue;
            }
            if self.owner.as_ref() != Some(&key) {
                if let Some(storage) = w.storage.as_mut() {
                    storage.get_mut().reclaim();
                }
            }
            if demand(
                self.owner.as_ref() == Some(&key),
                w.resume,
                w.baseline,
                w.gate.count(),
            ) {
                let since = *w.pending.get_or_insert_with(Instant::now);
                waiting.push((key, w.rank, since));
            }
        }
        Ok(waiting)
    }
    fn reconcile(&mut self, state: &mut WorkerReport) -> Result<()> {
        if let Some(Unconfirmed { key, effect }) = self.uncertain.clone() {
            let w = &self.workers[&key];
            if !w.alive() {
                state.worker(&key, "worker_exited", "intervention");
                return self.retire(&key, state);
            }
            let (d, p) = self.runtime.as_mut().unwrap();
            if effect == PendingEffect::Restore
                && !w.storage.as_ref().is_some_and(|s| s.borrow().incomplete())
                && d.expect(w, PARKED).is_ok()
            {
                // Only reconcile a failed restore before admission. Never
                // repeat Restore or Unlock after an ambiguous completion.
                p.ack("rollback", w.rank)?;

                self.uncertain = None;
                state.rows.get_mut(&key).expect("live worker row")["gpu"] = json!("Parked");
                state.worker(&key, "restore_deferred", "waiting");
                self.retry = Some(Instant::now() + Duration::from_secs(1));
                return Ok(());
            }
            let saving = self.owner.as_ref() == Some(&key);
            state.worker(
                &key,
                if saving {
                    "checkpoint_unconfirmed"
                } else {
                    "restore_unconfirmed"
                },
                "intervention",
            );
            state.rows.get_mut(&key).expect("live worker row")["gpu"] = json!(if saving {
                "Checkpoint unconfirmed"
            } else {
                "Restore unconfirmed"
            });
            bail!("Unconfirmed GPU restore. Keeping the group reserved.")
        }
        Ok(())
    }
    pub fn tick(&mut self, state: &mut WorkerReport) -> Result<()> {
        if self.uncertain.is_some() {
            return self.reconcile(state);
        }
        if self.workers.is_empty() {
            return Ok(());
        }
        if self.retry.is_some_and(|time| time > Instant::now()) {
            return Ok(());
        }
        self.retry = Some(Instant::now() + Duration::from_secs(1));
        let mut waiting = self.collect(state)?;
        if waiting.is_empty() && self.owner.is_none() {
            // Fall back to idle workers only in the absence of real demand.
            waiting.extend(
                self.workers
                    .iter()
                    .map(|(k, w)| (k.clone(), w.rank, Instant::now())),
            );
        }
        if !waiting.is_empty() {
            waiting.sort_by_key(|t| t.2);
            let rank = self.owner.as_ref().map_or(0, |k| self.workers[k].rank);
            let elapsed = self.since.map_or(0, |t| t.elapsed().as_millis());
            if rank == 0 || elapsed >= 350 {
                let q = waiting.iter().map(|v| (v.1, v.2)).collect::<Vec<_>>();
                if let Some(i) = self
                    .runtime
                    .as_mut()
                    .unwrap()
                    .1
                    .pick(rank, elapsed, 250, &q)?
                {
                    let target = &self.workers[&waiting[i].0];
                    let requester =
                        (target.server.mode == "llama" && target.alive()).then_some(target.rank);
                    self.park(state, requester)?;
                    self.grant(&waiting[i].0, None, state)?;
                }
            }
        }
        self.retry = Some(Instant::now() + Duration::from_millis(60));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resumed_jobs_do_not_depend_on_new_network_activity() {
        assert!(demand(false, true, 17, 17));
        assert!(!demand(true, true, 17, 18));
        assert!(!demand(false, false, 17, 17));
        assert!(demand(false, false, u32::MAX, 0));
    }
    #[test]
    fn managed_lock_skips_checkpoint_and_requires_confirmation() {
        for final_state in [LOCKED, RUNNING, PARKED, 4] {
            let (gate, _fd) = Gate::create().unwrap();
            let mut script = [
                (Action::GetState, RUNNING),
                (Action::Lock, 0),
                (Action::GetState, final_state),
            ]
            .into_iter();
            let outcome = freeze_mode(&gate, true, |name| {
                let (expected, value) = script.next().unwrap();
                assert_eq!(expected, name);
                assert_eq!(gate.word(0).load(SeqCst), 1);
                Ok(value)
            });
            assert_eq!(outcome.is_ok(), final_state == LOCKED);
            assert!(script.next().is_none());
            assert_eq!(gate.word(0).load(SeqCst), 1);
        }
    }

    #[test]
    fn managed_fence_requires_a_closed_gate_and_fresh_ack() {
        let (gate, _fd) = Gate::create().unwrap();
        gate.word(3).store(1, SeqCst);
        assert!(gate.drain_managed().is_err());
        gate.hold(true);
        let signal = gate.word(3);
        for reply in [1, 3] {
            std::thread::scope(|scope| {
                scope.spawn(move || {
                    while signal.load(SeqCst) != 2 {
                        std::thread::yield_now();
                    }
                    signal.store(reply, SeqCst);
                });
                assert_eq!(gate.drain_managed().is_ok(), reply == 1);
            });
        }
        assert!(gate.drain_managed().is_err());
    }

    #[test]
    fn lock_layout_and_checkpoint_recovery() {
        driver::verify_abi();
        let (gate, _fd) = Gate::create().unwrap();
        let exercise = |steps: &[(Action, i32)], success: bool, held: bool| {
            gate.hold(false);
            let mut script = steps.iter();
            let result = freeze_mode(&gate, false, |action| {
                let (expected, rc) = *script.next().unwrap();
                assert_eq!(action, expected);
                assert_eq!(gate.word(0).load(SeqCst), 1);
                ensure!(rc >= 0, "simulated failure");
                Ok(rc)
            });
            assert_eq!(result.is_ok(), success);
            assert!(script.next().is_none());
            assert_eq!(gate.word(0).load(SeqCst), u32::from(held));
        };
        let run = (Action::GetState, RUNNING);
        let lock = (Action::Lock, 0);
        let locked = (Action::GetState, LOCKED);
        let parked = (Action::GetState, PARKED);
        let failed = (Action::Checkpoint, -1);
        exercise(
            &[run, lock, locked, (Action::Checkpoint, 0), parked],
            true,
            true,
        );
        exercise(&[run, (Action::Lock, -1), run], false, false);
        exercise(&[run, (Action::Lock, -1), locked], false, true);
        exercise(
            &[run, lock, locked, failed, locked, (Action::Unlock, 0), run],
            false,
            false,
        );
        exercise(&[run, lock, locked, failed, parked], false, true);
        // A failed custom save may leave CUDA in CHECKPOINTING. Never unlock it.
        exercise(
            &[run, lock, locked, failed, (Action::GetState, 4)],
            false,
            true,
        );
        exercise(
            &[run, lock, locked, failed, locked, (Action::Unlock, -1)],
            false,
            true,
        );
        exercise(
            &[run, lock, locked, (Action::Checkpoint, 0), run],
            false,
            true,
        );
    }
}
