use super::{json, Report, V};
use crate::{bail, ensure, env, transport, Command, Context, Duration, Instant, Result};
use vramshift_contracts::Proposal;

use transport::Pipe;

#[derive(Default)]
pub(super) struct Planner {
    pipe: Option<Pipe>,
    generation: u64,
    serial: u64,
    restarts: u64,

    retry: Option<Instant>,
    inventory: V,
}
fn validate(reply: &V, generation: u64, serial: u64, count: usize) -> Result<usize> {
    let expected = Proposal { generation, serial };
    let receipt = Proposal {
        generation: reply["generation"]
            .as_u64()
            .context("Missing generation.")?,
        serial: reply["serial"].as_u64().context("Missing serial.")?,
    };
    let choice = reply["choice"].as_u64().context("Invalid selection.")?;
    ensure!(
        expected.accepts(receipt, choice, count),
        "Stale or invalid proposal."
    );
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

        Ok(())
    }
    pub(super) fn request(&mut self, q: &V, n: usize) -> Result<usize> {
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

#[test]
fn selection_is_bound_to_generation_request_and_queue() {
    let r = json!({"generation":4,"serial":8,"choice":2});
    assert!(validate(&r, 4, 8, 2).is_ok());
    for (g, s, n) in [(5, 8, 2), (4, 9, 2), (4, 8, 1)] {
        assert!(validate(&r, g, s, n).is_err());
    }
}

impl Planner {
    pub(super) fn sync(&mut self, inventory: V) {
        self.inventory = inventory;
        let _ = self.request(&json!({"sync": self.inventory}), 0);
    }
    pub(super) fn status(&self) -> Report {
        Report {
            pid: self.pipe.as_ref().map(|p| p.child.id()),
            generation: self.generation,
            restarts: self.restarts,
        }
    }
}
