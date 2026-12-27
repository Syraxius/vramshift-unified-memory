//! Authorized save, overlap, reclaim and restore effects for one lease.
use super::*;
impl Engine {
    pub(super) fn command(
        &mut self,
        action: &str,
        expected: &str,
        state: &mut WorkerReport,
    ) -> Result<(String, Report)> {
        let key = self.owner.as_ref().context("Missing owner.")?;
        let w = self.workers.get_mut(key).context("Missing worker.")?;
        let policy = self.policy.as_mut().unwrap();
        policy.permit(action, w.rank)?;
        let epoch = policy.epoch;
        let start = w.spill_start.take().unwrap_or_else(Instant::now);
        // A policy refusal above has had no effects on the worker. Only
        // a dispatched transfer can leave the mapping indeterminate.
        if action == "pause" {
            self.effect = Effect::Saving;
        }
        let (kind, r) = w.exchange(action, expected, epoch, None)?;
        let kind = kind.as_str();
        if kind == "copied" {
            w.reused += r.layout.1 - r.moved - r.filled;
        }
        if matches!(kind, "copied" | "restored") && r.layout.1 > 0 {
            let ms = start.elapsed().as_millis().max(1);
            let id = state.rows[key]["row"].clone();
            let mut ev = json!({"row":id,"job":key,"epoch":epoch,"kind":kind,"ms":ms,
                "mib":r.moved>>20,"bytes":r.moved,"logical_bytes":r.layout.1,"fill_bytes":r.filled});
            if w.backing {
                ev["file_bytes"] = json!(r.disk);
                w.backed = r.disk;
            }
            if kind == "copied" {
                ev["compared_bytes"] = json!(r.compared);
                ev["unchanged_bytes"] = json!(r.unchanged);
                ev["zero_bytes"] = json!(r.zeros);
                ev["delta_bytes"] = json!(r.delta);
            } else {
                ensure!(r.early <= w.prefix, "Unconfirmed preload.");
                ev["preloaded_bytes"] = json!(r.early);
                ev["gpu_checked_bytes"] = json!(r.checked);
                ev["readback_bytes"] = json!(r.layout.1 - r.checked - r.remote);
                if r.remote != 0 {
                    ev["remote_bytes"] = json!(r.remote);
                }
            }
            state.transfer(ev);
        }
        Ok((kind.into(), r))
    }
    pub(super) fn ack(&mut self, event: &str) -> Result<()> {
        let rank = self.workers[self.owner.as_ref().unwrap()].rank;
        self.policy().ack(event, rank)
    }
    pub(super) fn park(&mut self, state: &mut WorkerReport, target: Option<&str>) -> Result<bool> {
        let (kind, drained) = self.command("pause", "drained", state)?;
        if kind != "drained" {
            self.effect = Effect::Stable;
            state.worker(self.owner.as_ref().unwrap(), "safe_point", "waiting");
            self.phase = "Waiting for safe point";
            return Ok(false);
        }
        self.ack("pause")?;
        self.ack("drained")?;
        let key = self.owner.clone().unwrap();
        let mut layout = drained.layout;
        self.workers.get_mut(&key).unwrap().adaptive = drained.room.is_some();
        // Only a peer on the very same physical card can spend retained or
        // preloaded bytes. A group release must free all optional backing.
        if let Some(target) = target.filter(|_| !self.multi && !self.partitioned) {
            if self.workers.len() == 2 && self.workers.values().all(|w| w.retry.is_none()) {
                // Charge the peer only for its missing allocation budget. A retained
                // span is acknowledged by both layouts and stays mapped until grant.
                let peer = &self.workers[target];
                let peak = peer.cap;
                let kept = peer.kept >> 20;
                let mut reserve = peak;
                if kept > 0 && (256..=20480).contains(&peak) && peer.snapshot.is_some() {
                    reserve = self
                        .policy()
                        .call(&format!("reserve {peak} {kept}"))?
                        .parse()?;
                    ensure!(
                        reserve <= peak && reserve + kept >= peak,
                        "Invalid resident credit."
                    );
                }
                if let Some((free, movable, need)) = protocol::retention_plan(drained, reserve) {
                    let limit = self
                        .policy()
                        .call(&format!("retain {free} {movable} {need}"))?
                        .parse::<u64>()?;
                    ensure!(
                        limit <= movable.min(free + movable - need),
                        "Invalid retention budget."
                    );
                    if limit > 0 {
                        let rank = self.workers[&key].rank;
                        self.policy().permit("keep", rank)?;
                        let w = self.workers.get_mut(&key).unwrap();
                        let (_, kept) = w.exchange("keep", "kept", w.epoch, Some(limit))?;
                        w.kept = protocol::retained_span(drained, kept, limit)?;
                        layout = kept.layout;
                    }
                }
            }
            // A partial spill releases physical space, never a lease. Bind
            // the upload budget to the exact parked peer and its old epoch.
            let peer_layout = self.workers[target].snapshot.unwrap_or_default();
            let mut preload = 0;
            if self.workers[&key].overlap
                && self.workers[target].overlap
                && !self.workers[target].backing
                && self.workers[target].retry.is_none()
                && (self.workers.len() == 2 || self.workers.values().all(|w| w.kept == 0))
                && layout.0 > 1
                && layout.2 >= 128 << 20
                && peer_layout.2 >= 64 << 20
            {
                let rank = self.workers[&key].rank;
                self.policy().permit("spill", rank)?;
                let rolling = self.workers[&key].stream
                    && self.workers[target].stream
                    && layout.2 >= 1024 << 20;
                let mut limit = if rolling { 512 << 20 } else { layout.2 / 2 };
                let mut prior = 0;
                let mut issued = 0;
                loop {
                    let released = self.workers.get_mut(&key).unwrap().spill(limit, rolling)?;
                    ensure!(
                        released >= prior && released <= layout.2,
                        "Invalid release credit."
                    );
                    prior = released;
                    let budget = self
                        .policy()
                        .call(&format!("preload {released} {}", peer_layout.2))?
                        .parse::<u64>()?;
                    ensure!(
                        budget <= released.min(peer_layout.2),
                        "Invalid preload budget."
                    );
                    let mib = budget >> 20;
                    if !rolling {
                        preload = mib;
                        break;
                    }
                    if mib > issued {
                        let peer = self.workers.get_mut(target).unwrap();
                        peer.windows.push_back(mib);
                        // The FIFO can hold the entire bounded sequence (at most 40 messages).
                        // A departing peer cannot invalidate an in-progress snapshot.
                        if writeln!(peer.process.send, "loadto {} {mib}", peer.epoch).is_err() {
                            break;
                        }
                        issued = mib;
                    }
                    if limit + (512 << 20) >= layout.2 || issued >= peer_layout.2 >> 20 {
                        break;
                    }
                    limit += 512 << 20;
                }
            }
            // The next worker prepares host buffers in parallel with our save.
            // Its reply precedes its restore reply on the same FIFO. A dead peer
            // must not terminate the current owner during a successful save.
            let peer = self.workers.get_mut(target).unwrap();
            if preload > 0 {
                peer.preload_limit = Some(preload << 20);
                let _ = writeln!(peer.process.send, "preload {} {preload}", peer.epoch);
            } else if !peer.backing
                && peer.windows.is_empty()
                && layout.1 > 0
                && peer.adaptive
                && peer.retry.is_none()
                && !peer.preparing
                && peer.snapshot.is_some_and(|s| s.1 >= 16 << 20)
            {
                peer.preparing = writeln!(peer.process.send, "prepare {}", peer.epoch).is_ok();
            }
        }
        ensure!(
            self.command("copy", "copied", state)?.1.layout == layout,
            "Layout changed during save."
        );
        self.ack("copied")?;
        ensure!(
            self.command("unmap", "parked", state)?.1.layout == layout,
            "Layout changed during unmap."
        );
        self.ack("parked")?;
        self.effect = Effect::Stable;
        let key = self.owner.take().unwrap();
        state.cleared(&key, "parked");
        self.workers.get_mut(&key).unwrap().snapshot = Some(layout);
        Ok(true)
    }
    // Reclaim only optional backing, with every application gate closed.
    // Never let a stale reply from a parked worker retire a healthy owner.
    pub(super) fn trim(&mut self, state: &mut WorkerReport) -> Result<()> {
        ensure!(self.owner.is_none(), "Cannot trim during an active lease.");
        let parked = self
            .workers
            .iter()
            .filter(|(_, w)| {
                w.kept > 0 || w.preload_limit.is_some() || !w.windows.is_empty() || w.prefix > 0
            })
            .map(|(k, _)| k.clone())
            .collect::<Vec<_>>();
        for key in parked {
            let epoch = self.workers[&key].epoch;
            ensure!(
                self.policy().call(&format!("trim {epoch}"))? == "ok",
                "Trim refused."
            );
            let w = self.workers.get_mut(&key).unwrap();
            let result = (|| -> Result<()> {
                let old = w.report;
                if w.preload_limit.is_some() || !w.windows.is_empty() || w.prefix > 0 {
                    let (_, dropped) = w.exchange("discard", "discarded", epoch, None)?;
                    ensure!(
                        dropped.layout == old.layout,
                        "Layout changed on preload discard."
                    );
                    w.prefix = 0;
                }
                if w.kept == 0 {
                    return Ok(());
                }
                let (_, full) = w.exchange("trim", "trimmed", epoch, None)?;
                ensure!(
                    protocol::retained_span(full, old, w.cap)? == w.kept,
                    "Incomplete trim."
                );
                w.snapshot = Some(full.layout);
                w.kept = 0;
                Ok(())
            })();
            if let Err(e) = result {
                state.worker(&key, "worker_exited", "intervention");
                self.retire(&key, state)?;
                state.warning = Some(format!("{key} · {e}").into());
            }
        }
        Ok(())
    }
    pub(super) fn grant(&mut self, key: &str, state: &mut WorkerReport) -> Result<()> {
        let w = &self.workers[key];
        let rank = w.rank;
        let layout = w.snapshot.unwrap_or_default();
        self.policy().claim(rank)?;
        self.owner = Some(key.into());
        self.effect = Effect::Restoring;
        let (kind, r) = self.command("restore", "restored", state)?;
        self.workers.get_mut(key).unwrap().prefix = 0;
        // Any queued preparation acknowledgement carries the parked epoch.
        self.workers.get_mut(key).unwrap().epoch = self.policy.as_ref().unwrap().epoch;
        ensure!(r.layout == layout, "Layout changed during restore.");
        if matches!(kind.as_str(), "pressure" | "backing") {
            ensure!(layout.0 > 0, "Invalid pressure report.");
            self.ack("rollback")?;
            self.effect = Effect::Stable;
            self.workers.get_mut(key).unwrap().retry =
                Some(Instant::now() + Duration::from_secs(3));
            state.worker(
                key,
                if kind == "backing" {
                    "backing_unavailable"
                } else {
                    "memory_pressure"
                },
                "waiting",
            );
            self.retries += 1;
            self.owner = None;
            self.trim(state)?;
            return Ok(());
        }
        self.ack("restored")?;
        ensure!(
            self.command("open", "opened", state)?.1.layout == layout,
            "Layout changed before open."
        );
        self.policy().opened(rank)?;
        self.effect = Effect::Stable;
        if layout.0 > 0 {
            self.restores += 1;
            self.compared += layout.1
        }
        let w = self.workers.get_mut(key).unwrap();
        if let Some(ts) = w.pending.take() {
            self.max_wait = self.max_wait.max(ts.elapsed().as_millis());
        }
        if std::mem::take(&mut w.repaired) {
            state.worker(key, "verification_repaired", "recovered");
        } else {
            state.cleared(key, "resumed");
        }
        w.retry = None;
        w.last_kept = w.kept;
        w.kept = 0;
        self.since = Some(Instant::now());
        self.phase = "Resident";
        Ok(())
    }
}
