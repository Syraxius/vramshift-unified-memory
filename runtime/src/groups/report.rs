//! Platform code can report its own processes and completed effects.
//! Only the supervisor assigns public cursors and publishes the session.
use super::*;
pub fn info(a: &App, pid: u32) -> Result<V> {
    let direct = a["Standalone"] == "true";
    Ok(
        json!({"row":a["Id"],"binding":catalog::binding(a)?,"pid":pid,"worker_created":host::started(pid),"token":uid(),"rank":a["Rank"].parse::<u8>()?,"adapter":if direct{"standalone"}else{&a["Adapter"]},"gpu":if direct{"Standalone"}else{"Starting"},"url":a["Url"],"copy":a["CopyUrl"]=="true"}),
    )
}

#[derive(Debug, Clone, PartialEq)]
pub enum Notice {
    Transfer(V),
    Recovery {
        scope: String,
        code: &'static str,
        phase: Option<&'static str>,
    },
}

#[derive(Default, Clone, PartialEq)]
pub struct WorkerReport {
    pub rows: BTreeMap<String, V>,
    pub events: Vec<Notice>,
    pub warning: Option<String>,
    #[cfg(windows)]
    pub controller: Option<u32>,
    #[cfg(windows)]
    pub telemetry: V,
}
impl WorkerReport {
    pub fn transfer(&mut self, event: V) {
        self.events.push(Notice::Transfer(event));
    }
    fn notice(&mut self, key: &str, code: &'static str, phase: Option<&'static str>) {
        if let Some(id) = self.rows.get(key).and_then(|v| v["row"].as_str()) {
            self.events.push(Notice::Recovery {
                scope: format!("app:{id}"),
                code,
                phase,
            });
        }
    }
    pub fn worker(&mut self, key: &str, code: &'static str, phase: &'static str) {
        self.notice(key, code, Some(phase))
    }
    pub fn cleared(&mut self, key: &str, code: &'static str) {
        self.notice(key, code, None)
    }
}

#[derive(Default, Clone, PartialEq)]
pub struct RoutingReport {
    pub workers: WorkerReport,
    pub owners: Vec<String>,
    pub adaptive: V,
    pub pending: Vec<Pending>,
}

#[derive(Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Operation {
    Authorize,
    Interest,
    SafePoint,
    Park,
    Schedule,
    Start,
    Stop,
}

#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Pending {
    pub slot: u64,
    pub operation: Operation,
    pub serial: u64,
    pub elapsed_ms: u64,
}
