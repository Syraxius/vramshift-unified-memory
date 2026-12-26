//! A disposable Rust scheduling process. Its only authority is to propose
//! an index in a single, ordered demand sample. Worker custodians, epochs,
//! CUDA mappings and the final Lean lease check stay in the guardian.
use super::*;
use std::sync::Mutex;
use transport::Pipe;

#[derive(Default)]
struct Planner {
    pipe: Option<Pipe>,
    generation: u64,
    serial: u64,
    restarts: u64,
    heartbeat: Option<Instant>,
    retry: Option<Instant>,
    inventory: V,
}
// All device workers share this one ordered stream of disposable proposals.
// A busy or poisoned scheduler must never fall back to an unjournaled grant.
static PLANNER: Mutex<Option<Planner>> = Mutex::new(None);

fn validate(reply: &V, generation: u64, serial: u64, count: usize) -> Result<usize> {
    ensure!(
        reply["generation"] == generation && reply["serial"] == serial,
        "Stale scheduling decision."
    );
    let choice = reply["choice"].as_u64().context("Invalid selection.")?;
    ensure!(choice <= count as u64, "Invalid policy selection.");
    Ok(choice as usize)
}
impl Planner {
    fn send(&mut self, q: &V, n: usize) -> Result<usize> {
        self.serial = self.serial.checked_add(1).context("Sequence exhausted.")?;
        let wire = json!({"generation":self.generation,"serial":self.serial,"request":q});
        let reply = self
            .pipe
            .as_mut()
            .context("No scheduler.")?
            .send(&wire.to_string())?;
        validate(
            &serde_json::from_str(&reply)?,
            self.generation,
            self.serial,
            n,
        )
    }
    fn connect(&mut self) -> Result<()> {
        self.pipe.take();
        self.generation = self
            .generation
            .checked_add(1)
            .context("Generation exhausted.")?;
        self.pipe = Some(Pipe::launch(
            Command::new(env::current_exe()?).arg("--scheduler"),
            1024,
        )?);
        let res = self.send(&json!({"sync":self.inventory}), 0);
        if res.is_err() {
            self.pipe.take();
        }
        res?;
        if self.generation > 1 {
            self.restarts += 1;
        }
        self.retry = None;
        self.heartbeat = Some(Instant::now());
        Ok(())
    }
    fn request(&mut self, q: &V, n: usize) -> Result<usize> {
        if self.retry.is_some_and(|t| t > Instant::now()) {
            bail!("Scheduler reconnect pending.")
        }
        if self.pipe.is_some() {
            if let Ok(i) = self.send(q, n) {
                return Ok(i);
            }
        }
        // One replacement, on new exclusive pipes. The old scheduler has
        // no access to worker IPC. Only repeat the pure selection request.
        if let Ok(i) = self.connect().and_then(|_| self.send(q, n)) {
            return Ok(i);
        }
        self.pipe.take();
        self.retry = Some(Instant::now() + Duration::from_secs(2));
        bail!("Scheduler unavailable. Existing leases preserved.")
    }
}

pub fn start() {
    *PLANNER.lock().unwrap() = Some(Planner::default());
}
pub fn shutdown() {
    PLANNER.lock().unwrap().take();
}

pub fn monitor(state: &mut V, changed: bool) -> bool {
    let Ok(mut slot) = PLANNER.try_lock() else {
        return false;
    };
    let Some(s) = slot.as_mut() else { return false };
    let previous = state["scheduler"]["restarts"].as_u64().unwrap_or(0);
    let due = s
        .heartbeat
        .is_none_or(|t| t.elapsed() >= Duration::from_secs(1));
    if changed || s.inventory.is_null() || due {
        let rows = state["instances"]
            .as_object()
            .unwrap()
            .values()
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
        s.inventory = json!({"rows":rows,"owners":state["owners"]});
        let q = json!({"sync":s.inventory});
        let _ = s.request(&q, 0);
        s.heartbeat = Some(Instant::now());
    }
    let seq = state["recovery"]["sequence"].as_u64();
    let pid = s.pipe.as_ref().map(|p| p.child.id());
    if pid.is_none() {
        recovery::event(state, "scheduler", "scheduler_offline", "recovering");
    } else if previous < s.restarts {
        recovery::event(state, "scheduler", "scheduler_restarted", "recovered");
    }
    let view =
        json!({"pid":pid,"generation":s.generation,"restarts":s.restarts,"ready":pid.is_some()});
    let updated = state["scheduler"] != view || seq != state["recovery"]["sequence"].as_u64();
    state["scheduler"] = view;
    updated
}

// Tests and tools running outside the guardian use their own Lean process.
pub fn select(sample: &selection::Sample) -> Option<Result<Option<usize>>> {
    let Ok(mut slot) = PLANNER.lock() else {
        return Some(Ok(None));
    };
    let s = slot.as_mut()?;
    Some(
        s.request(&json!(sample), sample.len())
            .map(|i| i.checked_sub(1)),
    )
}

#[test]
fn selection_is_bound_to_generation_request_and_queue() {
    let r = json!({"generation":4,"serial":8,"choice":2});
    assert!(validate(&r, 4, 8, 2).is_ok());
    for (g, s, n) in [(5, 8, 2), (4, 9, 2), (4, 8, 1)] {
        assert!(validate(&r, g, s, n).is_err());
    }
}
