//! One observation and one selection. No transition on an empty or refused proposal.
use super::*;
impl Engine {
    pub(super) fn schedule(&mut self, state: &mut WorkerReport) -> Result<()> {
        let mut waiting = self
            .workers
            .iter()
            .filter_map(|(k, w)| {
                if self.owner.as_ref() == Some(k) || w.retry.is_some_and(|t| t > Instant::now()) {
                    return None;
                }
                w.pending.map(|since| (k.clone(), w.rank, since))
            })
            .collect::<Vec<_>>();
        if waiting.is_empty()
            && self
                .last
                .is_some_and(|t| t.elapsed() < Duration::from_secs(1))
        {
            return Ok(());
        }
        self.last = Some(Instant::now());
        if waiting.is_empty() {
            // A parked worker can still encounter pressure after a handoff.
            // Never confuse a failed host probe with a fault in the GPU owner.
            let keys = self
                .workers
                .iter()
                .filter(|(k, w)| {
                    w.backing
                        && w.retry.is_none()
                        && self.owner.as_ref() != Some(k)
                        && w.snapshot.is_some_and(|s| s.1 >= 2 << 20)
                })
                .map(|(k, _)| k.clone())
                .collect::<Vec<_>>();
            for key in keys {
                let w = self.workers.get_mut(&key).unwrap();
                match w.exchange("back", "backed", w.epoch, None) {
                    Ok((_, r)) if Some(r.layout) == w.snapshot => w.backed = r.disk,
                    _ => {
                        state.worker(&key, "transfer_failed", "intervention");
                        self.retire(&key, state)?;
                        state.warning = Some("Parked worker lost during memory check.".into());
                    }
                }
            }
        }
        let (rank, age) = if let Some(key) = &self.owner {
            let rank = self.workers[key].rank;
            let (kind, status) = self.command("status", "status", state)?;
            if kind == "blocked" {
                state.worker(self.owner.as_ref().unwrap(), "unsupported_path", "waiting");
                self.phase = "Unsupported CUDA path";
                return Ok(());
            }
            self.phase = "Resident";
            (rank, status.idle)
        } else {
            (0, 0)
        };
        waiting.sort_by_key(|row| row.2);
        let requests = waiting.iter().map(|v| (v.1, v.2)).collect::<Vec<_>>();
        let elapsed = self.since.map_or(0, |t| t.elapsed().as_millis());
        if let Some(i) = self.policy().pick(rank, elapsed, age, &requests)? {
            let cold = self.owner.is_none();
            if !cold && !self.park(state, Some(&waiting[i].0))? {
                return Ok(());
            }
            if cold || (self.workers.len() > 2 && self.workers.values().any(|w| w.kept > 0)) {
                self.trim(state)?;
            }
            if self.workers.contains_key(&waiting[i].0) {
                self.grant(&waiting[i].0, state)?;
            }
        }
        Ok(())
    }
}
