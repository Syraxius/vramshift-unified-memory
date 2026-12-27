//! One checkpoint transaction. Effects are fenced until driver state and policy agree.
use super::*;
fn record(state: &mut WorkerReport, key: &str, action: &str, epoch: u64, t: Instant) {
    let id = state.rows[key]["row"].clone();
    let managed = state.rows[key]["managed_memory"] == true;
    let mut event =
        json!({"row":id,"action":action,"epoch":epoch,"ms":t.elapsed().as_millis() as u64});
    if managed {
        event["managed_memory"] = json!(true);
    }
    state.transfer(event);
}
pub(super) fn freeze_mode(
    gate: &Gate,
    managed: bool,
    mut call: impl FnMut(Action) -> Result<i32>,
) -> Result<()> {
    gate.hold(true);
    ensure!(
        call(Action::GetState)? == RUNNING,
        "Unexpected CUDA checkpoint state."
    );
    if let Err(e) = call(Action::Lock) {
        // A timeout is retryable only if the driver confirms the worker
        // is still running. Never wake a gate in an ambiguous state.
        ensure!(
            call(Action::GetState)? == RUNNING,
            "Unexpected CUDA checkpoint state."
        );
        gate.hold(false);
        return Err(e);
    }
    ensure!(
        call(Action::GetState)? == LOCKED,
        "Unexpected CUDA checkpoint state."
    );
    if managed {
        return Ok(());
    }
    if let Err(e) = call(Action::Checkpoint) {
        ensure!(
            call(Action::GetState)? == LOCKED,
            "Unexpected CUDA checkpoint state."
        );
        call(Action::Unlock)?;
        ensure!(
            call(Action::GetState)? == RUNNING,
            "Unexpected CUDA checkpoint state."
        );
        gate.hold(false);
        return Err(e);
    }
    ensure!(
        call(Action::GetState)? == PARKED,
        "Unexpected CUDA checkpoint state."
    );
    Ok(())
}

impl Engine {
    pub(super) fn park(&mut self, state: &mut WorkerReport, request: Option<u8>) -> Result<()> {
        let Some(key) = self.owner.clone() else {
            return Ok(());
        };
        let w = self.workers.get_mut(&key).unwrap();
        let (d, p) = self.runtime.as_mut().unwrap();
        let hw = host::hardware()?;
        let cards = w.plan.cards(&hw)?;
        let required = cards
            .iter()
            .map(|c| c["total"].as_u64().unwrap())
            .sum::<u64>();
        let ram = host::ram()?;
        // Keep the board-sized guard by default. Only a measured, native
        // single-card row may take the narrower path. Check again after
        // CUDA Lock, when the process can no longer grow its working set.
        let check_locked = ram <= required + 2048;
        let fits = |p: &mut policy::Policy, sample: &V, available: u64| -> Result<bool> {
            let Some(peak) = w.native_peak else {
                return Ok(false);
            };
            if sample["cards"].as_array().map(Vec::len) != Some(1)
                || sample["total"] != required
                || w.plan.cards(sample)?.len() != 1
            {
                return Ok(false);
            }
            let free = sample["free"].as_u64().context("Missing free memory.")?;
            Ok(p.call(&format!("park-budget {required} {free} {peak} {available}"))? == "ok")
        };
        if check_locked && !fits(p, &hw, ram)? {
            state.worker(&key, "memory_pressure", "waiting");
            bail!("Insufficient available RAM for checkpoint.");
        }
        p.permit("pause", w.rank)?;
        let before_probe = w.gate.count();
        let busy = !w.server.idle()?;
        if busy {
            let Some(rank) = request else {
                state.worker(&key, "safe_point", "waiting");
                bail!("Waiting for an idle server before switching.");
            };
            if p.call(&format!(
                "interrupt {} {} {} {}",
                class(w.rank),
                p.epoch,
                class(rank),
                u8::from(w.preempt)
            ))? != "ok"
            {
                state.worker(&key, "safe_point", "waiting");
                bail!("Waiting for an idle server before switching.");
            }
        }
        w.baseline = w.gate.count();
        let t = Instant::now();
        if w.managed {
            ensure!(!busy, "Managed handoff requires idle.");
            w.gate.hold(true);
            // Any later arrivals remain pending across the handoff.
            w.baseline = w.gate.count();
            // Synchronize submitted work on the allocation context. Lock then
            // prevents further CUDA submissions. Never pass UVM to Checkpoint.
            let prepared = w.gate.drain_managed().and_then(|_| {
                let command = format!(
                    "uvm-lock {} {} {} {} {} {} {}",
                    class(w.rank),
                    p.epoch,
                    u8::from(!busy),
                    w.gate.word(0).load(SeqCst),
                    w.gate.word(3).load(SeqCst),
                    before_probe,
                    w.baseline
                );
                ensure!(p.call(&command)? == "ok", "Managed handoff refused.");
                Ok(())
            });
            if let Err(e) = prepared {
                // Still the only owner. A failed fence grants no other lease.
                d.expect(w, RUNNING)?;
                w.gate.hold(false);
                return Err(e);
            }
        }
        let mut pressure = false;
        if let Err(e) = freeze_mode(&w.gate, w.managed, |name| {
            if check_locked && name == Action::Checkpoint {
                pressure = true;
                ensure!(
                    fits(p, &host::hardware()?, host::ram()?)?,
                    "Insufficient available RAM after CUDA lock."
                );
                pressure = false;
            }
            d.call(w, name)
        }) {
            if w.storage.as_ref().is_some_and(|s| s.borrow().incomplete())
                || d.expect(w, RUNNING).is_err()
            {
                state.worker(&key, "checkpoint_unconfirmed", "intervention");
                self.uncertain = Some(Unconfirmed {
                    key: key.clone(),
                    effect: PendingEffect::Save,
                });
            } else if pressure {
                state.worker(&key, "memory_pressure", "waiting");
            } else {
                state.worker(&key, "safe_point", "waiting");
            }
            return Err(e);
        }
        state.cleared(&key, "parked");
        w.resume = busy;
        state.rows.get_mut(&key).expect("live worker row")["resume_pending"] = json!(busy);
        for op in ["pause", "drained", "copied", "parked"] {
            p.ack(op, w.rank)?
        }
        state.rows.get_mut(&key).expect("live worker row")["gpu"] = json!("Parked");
        self.owner = None;
        record(state, &key, "Saved", p.epoch, t);
        Ok(())
    }
    pub(super) fn grant(
        &mut self,
        key: &str,
        app: Option<(&App, &groups::Placement)>,
        state: &mut WorkerReport,
    ) -> Result<()> {
        ensure!(self.owner.is_none(), "Lease still held.");
        let t = Instant::now();
        let (d, p) = self.runtime.as_mut().unwrap();
        let rank = if let Some((a, _)) = app {
            a["Rank"].parse()?
        } else {
            self.workers[key].rank
        };
        p.claim(rank)?;
        p.permit("restore", rank)?;
        let prepared = (|| -> Result<()> {
            if let Some((a, plan)) = app {
                let w = Worker::spawn(a, plan)?;
                d.expect(&w, RUNNING)?;
                state.rows.insert(key.into(), groups::info(a, w.pid)?);
                state.rows.get_mut(key).expect("live worker row")["guardian_pid"] =
                    json!(w.child.id());
                state.rows.get_mut(key).expect("live worker row")["engine_pid"] = json!(w.engine);
                state.rows.get_mut(key).expect("live worker row")["engine_created"] =
                    json!(w.created);
                if w.managed {
                    state.rows.get_mut(key).expect("live worker row")["managed_memory"] =
                        json!(true);
                }
                self.workers.insert(key.into(), w);
            } else {
                let w = &self.workers[key];
                w.plan.cards(&host::hardware()?)?;
                if !w.managed {
                    d.expect(w, PARKED)?;
                    self.uncertain = Some(Unconfirmed {
                        key: key.into(),
                        effect: PendingEffect::Restore,
                    });
                    d.call(w, Action::Restore)?;
                }
                d.expect(w, LOCKED)?;
            }
            Ok(())
        })();
        if let Err(e) = prepared {
            // Roll the grant back only when another lease is safe to issue.
            if app.is_none() {
                state.worker(key, "restore_deferred", "waiting");
                ensure!(
                    !self.workers[key]
                        .storage
                        .as_ref()
                        .is_some_and(|s| s.borrow().incomplete()),
                    "Incomplete checkpoint restore."
                );
                d.expect(
                    &self.workers[key],
                    if self.workers[key].managed {
                        LOCKED
                    } else {
                        PARKED
                    },
                )?;
            }
            p.ack("rollback", rank)?;
            self.uncertain = None;

            return Err(e);
        }
        self.uncertain = Some(Unconfirmed {
            key: key.into(),
            effect: PendingEffect::Admit,
        });

        let w = self.workers.get_mut(key).unwrap();
        p.ack("restored", rank)?;
        p.permit("open", rank)?;
        if app.is_none() {
            d.call(w, Action::Unlock)?;
            d.expect(w, RUNNING)?;
        }
        let observed = w.gate.word(2).load(SeqCst) != 0;
        ensure!(
            p.call(&format!(
                "admit {} {} 1 {}",
                class(rank),
                p.epoch,
                u8::from(observed)
            ))? == "ok",
            "Worker admission refused."
        );
        p.opened(rank)?;
        if app.is_none() {
            if w.storage.as_mut().is_some_and(|s| s.get_mut().confirmed()) {
                state.worker(key, "verification_repaired", "recovered");
            } else {
                state.cleared(key, "resumed");
            }
        }
        w.pending = None;
        w.resume = false;
        state.rows.get_mut(key).expect("live worker row")["resume_pending"] = json!(false);
        self.uncertain = None;
        self.owner = Some(key.into());
        self.since = Some(Instant::now());
        state.rows.get_mut(key).expect("live worker row")["gpu"] = json!("Running");
        state.warning = Some("".into());
        record(
            state,
            key,
            if app.is_some() { "Started" } else { "Restored" },
            p.epoch,
            t,
        );
        w.gate.hold(false);
        Ok(())
    }
}
