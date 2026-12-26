//! Bounded request/reply transport shared by the journal and proposer.
use super::*;
use std::{
    io::{BufRead, BufReader},
    process::Child,
    sync::mpsc,
};
pub struct Pipe {
    pub child: Child,
    reply: mpsc::Receiver<String>,
    write: Option<mpsc::SyncSender<String>>,
}
impl Drop for Pipe {
    fn drop(&mut self) {
        // Closing the channel closes stdin. Let a responsive scheduler
        // reap its own Lean child before the supervisor exits. A stalled
        // child cannot hold up recovery indefinitely.
        self.write.take();
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(400) {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Pipe {
    pub fn launch(cmd: &mut Command, limit: u64) -> Result<Self> {
        let mut child = silent(cmd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let mut stream = BufReader::new(child.stdout.take().context("Missing scheduler pipe.")?);
        let (send, reply) = mpsc::sync_channel(1);
        let mut stdin = child.stdin.take().context("Missing scheduler input.")?;
        let (write, requests) = mpsc::sync_channel::<String>(1);
        let pipe = Self {
            child,
            reply,
            write: Some(write),
        };
        std::thread::Builder::new()
            .name("policy replies".into())
            .spawn(move || {
                while let Ok(line) = requests.recv() {
                    if writeln!(stdin, "{line}").is_err() {
                        break;
                    }
                    let mut s = String::new();
                    if stream.by_ref().take(limit).read_line(&mut s).is_err()
                        || !s.ends_with('\n')
                        || send.send(s.trim_end().to_string()).is_err()
                    {
                        break;
                    }
                }
            })?;
        Ok(pipe)
    }
    pub fn send(&mut self, line: &str) -> Result<String> {
        // Bound both halves of the exchange, including a full pipe if a
        // suspended scheduler never reads a large inventory.
        self.write
            .as_ref()
            .context("Scheduler stopped.")?
            .try_send(line.to_owned())
            .map_err(|_| anyhow::anyhow!("Scheduler stopped."))?;
        self.reply
            .recv_timeout(Duration::from_secs(5))
            .context("Decision timed out or disconnected.")
    }
}
