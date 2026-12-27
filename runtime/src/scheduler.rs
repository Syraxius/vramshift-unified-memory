//! A disposable Rust scheduling process. Its only authority is to propose
//! an index in a single, ordered demand sample. Worker custodians, epochs,
//! CUDA mappings and the final Lean lease check stay in the guardian.
use super::{ensure, json, recovery, selection, Context, Duration, Instant, Result, V};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
mod wire;
use wire::Planner;

// Only this worker may wait on, replace, or reap the proposer. The guardian
// publishes inventory into one overwrite slot. Device actors have private
// reply channels, so a late proposal cannot satisfy a later request.
const RESPONSE: Duration = Duration::from_millis(250);
#[derive(Default, Copy, Clone)]
struct Report {
    pid: Option<u32>,
    generation: u64,
    restarts: u64,
}
#[derive(Default)]
struct Mailbox {
    next: Option<V>,
    report: Option<Report>,
}
struct Decision {
    sample: V,
    count: usize,
    expires: Instant,
    reply: mpsc::SyncSender<Result<usize>>,
}
enum Message {
    Refresh,
    Decide(Decision),
}
struct Client {
    inbox: mpsc::SyncSender<Message>,
    mailbox: Arc<Mutex<Mailbox>>,
    refreshed: Option<Instant>,
    handle: thread::JoinHandle<()>,
}
static CLIENT: Mutex<Option<Client>> = Mutex::new(None);

fn serve(inbox: mpsc::Receiver<Message>, mailbox: Arc<Mutex<Mailbox>>) {
    let mut planner = Planner::default();
    while let Ok(message) = inbox.recv() {
        let Ok(mut slot) = mailbox.lock() else { break };
        let inventory = slot.next.take();
        drop(slot);
        if let Some(view) = inventory {
            planner.sync(view);
        }
        if let Message::Decide(request) = message {
            if request.expires > Instant::now() {
                let choice = planner.request(&request.sample, request.count);
                if request.expires > Instant::now() {
                    let _ = request.reply.try_send(choice);
                }
            }
        }
        let Ok(mut slot) = mailbox.lock() else { break };
        slot.report = Some(planner.status());
    }
}

pub fn start() -> Result<()> {
    let (inbox, rx) = mpsc::sync_channel(32);
    let mailbox = Arc::new(Mutex::new(Mailbox::default()));
    let worker = mailbox.clone();
    let handle = thread::Builder::new()
        .name("proposal transport".into())
        .spawn(move || serve(rx, worker))?;
    *CLIENT.lock().unwrap() = Some(Client {
        inbox,
        mailbox,
        refreshed: None,
        handle,
    });
    Ok(())
}
pub fn shutdown() {
    let client = CLIENT.lock().unwrap().take();
    if let Some(Client { inbox, handle, .. }) = client {
        drop(inbox);
        let _ = handle.join();
    }
}

fn inventory(state: &V) -> V {
    let rows = state["instances"]
        .as_object()
        .into_iter()
        .flat_map(|m| m.values())
        .map(|v| {
            json!([
                v["row"],
                v["pid"],
                v["worker_created"],
                v["gpu"],
                v["gpu_uuids"],
                v["resume_pending"]
            ])
        })
        .collect::<Vec<_>>();
    json!({"rows":rows,"owners":state["owners"]})
}

impl Client {
    fn update(&mut self, state: &V, changed: bool) -> Option<Report> {
        if self.handle.is_finished() {
            return Some(Report::default());
        }
        let mut slot = self.mailbox.lock().ok()?;
        if changed
            || self
                .refreshed
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(1))
        {
            // A full inbox is already a wakeup. The next queued message
            // consumes the newest inventory before attempting a selection.
            if slot.next.replace(inventory(state)).is_none() {
                let _ = self.inbox.try_send(Message::Refresh);
            }
            self.refreshed = Some(Instant::now());
        }
        slot.report.take()
    }
}

pub fn monitor(state: &mut V, changed: bool) -> bool {
    let Ok(mut guard) = CLIENT.lock() else {
        return false;
    };
    let Some(report) = guard.as_mut().and_then(|c| c.update(state, changed)) else {
        return false;
    };
    drop(guard);
    let seq = state["recovery"]["sequence"].as_u64();
    let Report {
        pid,
        generation,
        restarts,
    } = report;
    if pid.is_none() {
        recovery::event(state, "scheduler", "scheduler_offline", "recovering");
    } else if state["scheduler"]["restarts"].as_u64().unwrap_or(0) < restarts {
        recovery::event(state, "scheduler", "scheduler_restarted", "recovered");
    }
    let view = json!({"pid":pid,"generation":generation,"restarts":restarts,"ready":pid.is_some()});
    let updated = state["scheduler"] != view || seq != state["recovery"]["sequence"].as_u64();
    state["scheduler"] = view;
    updated
}

fn propose(
    tx: &mpsc::SyncSender<Message>,
    sample: V,
    count: usize,
    budget: Duration,
) -> Result<Option<usize>> {
    let expires = Instant::now() + budget;
    let (reply, rx) = mpsc::sync_channel(1);
    tx.try_send(Message::Decide(Decision {
        sample,
        count,
        expires,
        reply,
    }))
    .map_err(|_| anyhow::anyhow!("Scheduler busy."))?;
    let answer = rx
        .recv_timeout(expires.saturating_duration_since(Instant::now()))
        .context("No current decision.")??;
    ensure!(Instant::now() < expires, "Expired decision.");
    Ok(answer.checked_sub(1))
}

// Only tools running outside the guardian may use their own Lean process.
pub fn select(sample: &selection::Sample) -> Option<Result<Option<usize>>> {
    let Ok(guard) = CLIENT.lock() else {
        return Some(Ok(None));
    };
    let tx = guard.as_ref()?.inbox.clone();
    drop(guard);
    Some(propose(&tx, json!(sample), sample.len(), RESPONSE))
}

#[test]
fn late_decisions_are_discarded_and_a_full_mailbox_never_grants() {
    let (tx, rx) = mpsc::sync_channel(1);
    assert!(propose(&tx, json!({}), 1, Duration::ZERO).is_err());
    assert!(propose(&tx, json!({}), 1, RESPONSE).is_err());
    let Message::Decide(old) = rx.recv().unwrap() else {
        panic!()
    };
    assert!(old.reply.try_send(Ok(1)).is_err());
    let worker = thread::spawn(move || {
        let Message::Decide(new) = rx.recv().unwrap() else {
            panic!()
        };
        new.reply.send(Ok(0)).unwrap();
    });
    assert_eq!(
        propose(&tx, json!({}), 1, Duration::from_secs(5)).unwrap(),
        None
    );
    worker.join().unwrap();
}
#[test]
fn unresponsive_proposer_does_not_block_or_accumulate_snapshots() {
    let (inbox, rx) = mpsc::sync_channel(1);
    let (stop, wait) = mpsc::channel();
    let mut c = Client {
        inbox,
        mailbox: Default::default(),
        refreshed: None,
        handle: thread::spawn(move || wait.recv().unwrap()),
    };
    for id in 0..1000 {
        assert!(c.update(&json!({"owners":id}), true).is_none());
    }
    assert_eq!(rx.try_iter().count(), 1);
    assert_eq!(
        c.mailbox.lock().unwrap().next.as_ref().unwrap()["owners"],
        999
    );
    stop.send(()).unwrap();
    c.handle.join().unwrap();
}
