//! Diagnostics serialization. Host discovery never reads scheduling state.
use crate::{automatic, certification, data, fs, groups, host, json, private_file, uid, Result, V};
pub fn export(state: &V) -> Result<V> {
    let dir = data()?.join("diagnostics");
    fs::create_dir_all(&dir)?;
    let path = dir.join(format!("report-{}.json", uid()));
    let mut counters = json!({});
    for k in ["epoch", "retries", "restored", "restarts", "max_wait_ms"] {
        if state["telemetry"][k].is_u64() {
            counters[k] = state["telemetry"][k].clone()
        }
    }
    let mut cap = host::device().unwrap_or_default();
    let check = certification::recent(&cap);
    if let Some(m) = cap.as_object_mut() {
        m.retain(|_, v| v.is_u64());
    }
    if let Some(items) = state["pending_operations"].as_array() {
        // Decode only the fixed operation vocabulary and numeric counters.
        let pending: Vec<_> = items
            .iter()
            .take(64)
            .filter_map(|item| serde_json::from_value::<groups::Pending>(item.clone()).ok())
            .collect();
        if !pending.is_empty() {
            counters["pending_operations"] = json!(pending);
        }
    }
    let workers = automatic::status()
        .map(|s| automatic::sanitized(&s["apps"]))
        .unwrap_or_default();
    private_file(
        &path,
        &json!({"schema":1,"os":host::OS,"capacity_mib":cap,"session":counters,"gpu_check":check,
            "automatic":workers}),
    )?;
    Ok(json!(path))
}
