//! A local receipt shared by the tray and CLI. Never persist worker data or
//! error strings. A different kit, GPU or driver needs a fresh check.
use super::*;
use serde::{Deserialize, Serialize};

pub(crate) const BYTES: u64 = 3 * 3 * 8 * 1024 * 1024;
#[derive(Deserialize, Serialize)]
pub(crate) struct Receipt {
    pub(crate) fingerprint: String,
    pub(crate) pid: u32,
    pub(crate) started: u64,
    pub(crate) completed: u8,
    pub(crate) failed: bool,
    pub(crate) seconds: u64,
    pub(crate) switches: u64,
    pub(crate) bytes: u64,
}
impl Receipt {
    pub(crate) fn summary(&self, alive: bool) -> V {
        let status = if self.failed {
            "failed"
        } else if self.completed == 5 && self.bytes == BYTES && self.switches >= 9 {
            "passed"
        } else if alive && self.completed < 5 {
            "running"
        } else {
            "interrupted"
        };
        json!({"status":status, "completed":self.completed.min(5), "workers":3,
            "switches":self.switches, "bytes":self.bytes, "checked_at":self.seconds})
    }
    pub(crate) fn save(&self) -> Result<()> {
        catalog::atomic(&data()?.join("gpu-check.json"), &serde_json::to_vec(self)?)
    }
}
pub(crate) fn fingerprint(device: &V) -> Result<String> {
    let manifest = sha(&read_limited(&root()?.join("manifest.json"))?);
    Ok(sha(&serde_json::to_vec(&json!([
        manifest,
        device["device"],
        device["driver"],
        device["total"],
        device["cards"]
            .as_array()
            .map(|c| c.iter().map(|d| &d["uuid"]).collect::<Vec<_>>())
    ]))?))
}
pub fn recent(device: &V) -> Option<V> {
    let path = data().ok()?.join("gpu-check.json");
    if !path.is_file() {
        return None;
    }
    let record: Receipt = serde_json::from_value(read_json(&path).ok()?).ok()?;
    if record.fingerprint != fingerprint(device).ok()? {
        return None;
    }
    Some(record.summary(record.completed < 5 && host::started(record.pid) == Some(record.started)))
}

pub fn require_pass() -> Result<()> {
    let device = host::hardware().context("Check the NVIDIA driver and nvidia-smi.")?;
    verify_pass(recent(&device))
}
pub(crate) fn verify_pass(receipt: Option<V>) -> Result<()> {
    ensure!(
        receipt.is_some_and(|r| r["status"] == "passed"),
        "Run Diagnostics or vramshiftctl check-gpu successfully before enabling sharing."
    );
    Ok(())
}
