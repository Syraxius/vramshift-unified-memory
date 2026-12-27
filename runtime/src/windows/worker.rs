//! Worker events, command/response validation and bounds. No scheduling.
use super::*;
impl Worker {
    pub(super) fn notice(&mut self, line: &str) -> Result<()> {
        match line {
            "ready" if !self.ready => self.ready = true,
            "need" if self.ready => {
                self.pending.get_or_insert_with(Instant::now);
            }
            _ if line.starts_with("loaded ") => {
                let limit = self.windows.pop_front().context("Unsolicited preload.")?;
                self.prefix = protocol::window_reply(line, "loaded", self.epoch, limit)?;
            }
            _ if self.preload_limit.is_some() && line.starts_with("preloaded ") => {
                self.prefix = protocol::prefix_reply(
                    line,
                    "preloaded",
                    self.epoch,
                    self.preload_limit.take().unwrap(),
                )?;
            }
            _ if self.preparing && line.starts_with("prepared ") => {
                let fields = line.split_ascii_whitespace().collect::<Vec<_>>();
                ensure!(
                    fields.len() == 3 && fields[1].parse::<u64>()? == self.epoch,
                    "Stale preparation."
                );
                let bytes = fields[2].parse::<u64>()?;
                ensure!(
                    bytes <= (16 << 20) && bytes <= self.snapshot.unwrap_or_default().1,
                    "Invalid staging size."
                );
                self.staged += bytes;
                self.preparing = false;
            }
            _ => bail!("Invalid event or CUDA worker fault."),
        }
        Ok(())
    }
    pub(super) fn spill(&mut self, limit: u64, window: bool) -> Result<u64> {
        let start = *self.spill_start.get_or_insert_with(Instant::now);
        if window {
            writeln!(self.process.send, "window {} {}", self.epoch, limit >> 20)?;
        } else {
            writeln!(self.process.send, "spill {}", self.epoch)?;
        }
        loop {
            let timeout = Duration::from_secs(180)
                .checked_sub(start.elapsed())
                .context("Spill timeout.")?;
            let line = self
                .process
                .events
                .recv_timeout(timeout)
                .context("Spill disconnected.")?;
            if window && line.starts_with("windowed ") {
                return protocol::window_reply(&line, "windowed", self.epoch, limit >> 20);
            }
            if !window && line.starts_with("spilled ") {
                return protocol::prefix_reply(&line, "spilled", self.epoch, limit);
            }
            self.notice(&line)?;
        }
    }
    pub(super) fn exchange(
        &mut self,
        action: &str,
        expected: &str,
        epoch: u64,
        keep: Option<u64>,
    ) -> Result<(String, Report)> {
        let start = Instant::now();
        if let Some(mib) = keep {
            writeln!(self.process.send, "{action} {epoch} {mib}")?;
        } else {
            writeln!(self.process.send, "{action} {epoch}")?;
        }
        loop {
            let timeout = Duration::from_secs(180)
                .checked_sub(start.elapsed())
                .context("Gate timed out.")?;
            let line = self
                .process
                .events
                .recv_timeout(timeout)
                .context("Gate timed out or disconnected.")?;
            let kind = line.split_ascii_whitespace().next().unwrap_or("");
            if action == "restore" && kind == "repaired" {
                ensure!(
                    !self.repaired && line.trim_end() == format!("repaired {epoch}"),
                    "Stale repair notice."
                );
                self.repaired = true;
                continue;
            }
            if kind == expected
                || matches!(
                    (action, kind),
                    ("restore", "pressure" | "backing")
                        | ("pause", "busy" | "blocked")
                        | ("status", "blocked")
                )
            {
                ensure!(
                    !self.preparing && self.preload_limit.is_none() && self.windows.is_empty(),
                    "Missing preparation acknowledgement."
                );
                let r = Report::parse(&line, kind, epoch, self.cap << 20)?;
                ensure!(
                    r.host <= self.host_limit << 20,
                    "Host extension exceeded its budget."
                );
                if matches!(kind, "drained" | "status") {
                    self.host_used = r.host;
                }
                self.report = r;
                return Ok((kind.into(), r));
            }
            self.notice(&line)?;
        }
    }
    pub(super) fn poll(&mut self) -> Result<()> {
        ensure!(self.process.alive(), "App exited.");
        for _ in 0..128 {
            match self.process.events.try_recv() {
                Ok(line) => self.notice(&line)?,
                Err(TryRecvError::Empty) => break,
                Err(_) => bail!("CUDA gate disconnected."),
            }
        }
        Ok(())
    }
}
