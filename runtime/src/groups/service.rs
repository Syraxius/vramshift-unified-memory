//! The router coordinates overlapping sets. The guardian polls this
//! channel alongside its own mailbox and never waits on a device reply.
use super::*;
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};

pub enum Change {
    Start(App, Option<Box<concurrent::Study>>),
    Stop(String),
}
type Receipt = (String, Result<V>);
pub struct Update {
    pub report: RoutingReport,
    pub receipt: Option<Receipt>,
}
pub(super) struct Output {
    tx: SyncSender<Update>,
    last: RoutingReport,
}

impl Router {
    pub(super) fn emit(
        &mut self,
        report: &mut RoutingReport,
        receipt: Option<Receipt>,
    ) -> Result<()> {
        let Some(output) = &mut self.output else {
            return Ok(());
        };
        report.owners = self
            .engines
            .values()
            .filter_map(|s| s.owner.clone())
            .collect();
        report.pending = self
            .engines
            .iter()
            .filter_map(|(id, s)| s.status(*id))
            .collect();
        if receipt.is_none() && *report == output.last {
            return Ok(());
        }
        output
            .tx
            .send(Update {
                report: report.clone(),
                receipt,
            })
            .map_err(|_| anyhow::anyhow!("Supervisor stopped."))?;
        report.workers.events.clear();
        report.workers.warning = None;
        output.last = report.clone();
        Ok(())
    }

    fn run(mut self, requests: Receiver<(String, Change)>) -> Result<()> {
        let mut report = RoutingReport::default();
        loop {
            use mpsc::RecvTimeoutError::*;
            let receipt = match requests.recv_timeout(Duration::from_millis(15)) {
                Err(Disconnected) => return Ok(()),
                Err(Timeout) => {
                    if self.engines.is_empty() {
                        continue;
                    }
                    if let Err(e) = self.tick(&mut report) {
                        report.workers.warning = Some(e.to_string());
                    }
                    None
                }
                Ok((ticket, op)) => {
                    let result = match op {
                        Change::Start(a, study) => {
                            self.start(&a, &mut report, study.as_deref()).and_then(|v| {
                                let key = catalog::binding(&a)?;
                                report.workers.rows.insert(key, v.clone());
                                Ok(v)
                            })
                        }
                        Change::Stop(key) => self.stop(&key, &mut report).map(|_| json!(true)),
                    };
                    Some((ticket, result))
                }
            };
            self.emit(&mut report, receipt)?;
        }
    }
}

pub struct Service {
    requests: SyncSender<(String, Change)>,
    updates: Receiver<Update>,
}
impl Service {
    pub fn launch() -> Result<Self> {
        let (requests, rx) = mpsc::sync_channel(1);
        let (tx, updates) = mpsc::sync_channel(4);
        std::thread::Builder::new()
            .name("GPU routing".into())
            .spawn(move || {
                let router = Router {
                    output: Some(Output {
                        tx,
                        last: Default::default(),
                    }),
                    ..Default::default()
                };
                let _ = router.run(rx);
            })?;
        Ok(Self { requests, updates })
    }
    pub fn submit(&self, ticket: &str, change: Change) -> Result<()> {
        self.requests
            .try_send((ticket.into(), change))
            .map_err(|_| anyhow::anyhow!("Router unavailable. Check recovery status."))
    }
    pub fn poll(&self) -> Result<Option<Update>> {
        match self.updates.try_recv() {
            Ok(update) => Ok(Some(update)),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => {
                bail!("Router lost. Confirm worker exits before restarting.")
            }
        }
    }
}
