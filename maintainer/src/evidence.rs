//! Replay the release measurements alongside the historical studies.
//! Archive hashes establish the integrity of the checked-in bytes.
mod alpha2;
mod live;
mod optimization;
mod residency;
use super::*;
use std::collections::BTreeSet;
fn number(v: &V) -> Result<u64> {
    v.as_u64()
        .filter(|v| *v < 1_000_000_000)
        .context("Bad counter")
}
fn series(v: &V) -> Result<&Vec<V>> {
    v.as_array()
        .filter(|a| !a.is_empty())
        .context("No observations")
}
fn hash(v: &V) -> bool {
    v.as_str()
        .is_some_and(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()))
}
fn trial(s: &V, paused: bool) -> Result<V> {
    for k in [
        "passed",
        "matches_warmup",
        "same_instances",
        "cleanup_complete",
    ] {
        ensure!(s[k] == true, "Incomplete {k}");
    }
    let steps = series(&s["steps"])?;
    let replies = series(&s["reply_sha256"])?;
    let requests = series(&s["requests"])?;
    ensure!(
        s["preview"] == false
            && s["schema"] == 1
            && s["mode"] == if paused { "interrupt" } else { "sequential" }
    );
    ensure!(hash(&s["graph_sha256"]) && series(&s["frame_sha256"])?.iter().all(hash));
    ensure!(steps.len() == requests.len() && steps.len() == replies.len() && steps.len() <= 64);
    ensure!(s["round_trips"] == if paused { steps.len() } else { 0 });
    let render = number(&s["render_ms"])?;
    let mut total = render;
    let mut last = 0;
    let mut latency = vec![];
    for ((r, step), reply) in requests.iter().zip(steps).zip(replies) {
        ensure!(
            hash(reply)
                && *reply == s["warmup_sha256"]
                && r["step"] == *step
                && number(step)? > last
        );
        last = number(step)?;
        let sent = number(&r["sent_ms"])?;
        let completion = number(&r["completion_ms"])?;
        let first = number(&r["first_token_ms"])?;
        ensure!(
            first > 0 && first <= completion && r["before_finish"] == (sent + completion < render)
        );
        if paused {
            ensure!(sent + completion < render);
        }
        total = total.max(sent + completion);
        latency.push(first);
    }
    Ok(json!({"render_ms":render,"total_ms":total,"first_token_ms":latency}))
}
fn compare(a: &V, b: &V) -> Result<V> {
    for k in [
        "revision",
        "hardware",
        "steps",
        "graph_sha256",
        "node",
        "frame_sha256",
        "reply_sha256",
        "cache_prompt",
    ] {
        ensure!(a[k] == b[k] && !a[k].is_null(), "Mismatch {k}");
    }
    ensure!(b["matches_control"] == true);
    Ok(json!({"control":trial(a,false)?,"interrupt":trial(b,true)?}))
}
fn first_run(summary: &V) -> Result<()> {
    let rows = series(summary)?;
    ensure!(rows.len() == 3);
    let mut receipts = BTreeSet::new();
    for item in rows {
        let gpu = &item["gpu"];
        ensure!(receipts.insert(gpu["checked_at"].as_u64().context("Missing timestamp")?));
        ensure!(
            gpu["status"] == "passed"
                && gpu["workers"] == 3
                && gpu["completed"] == 5
                && gpu["switches"] == 11
                && gpu["bytes"] == 75497472
                && item["catalog_changed"] == false
                && item["apps_before"] == 0
                && item["apps_after"] == 0
        );
        let e = &item["inspect"]["uniform_experts"];
        let plan = &item["plan"];
        let layers = number(&e["layers"])?;
        let unit = e["storage_bytes"]
            .as_u64()
            .context("Storage")?
            .checked_div(layers << 20)
            .context("Layers")?;
        let room = number(&plan["total_mib"])?
            .saturating_sub(1024)
            .min(number(&plan["free_mib"])?.saturating_sub(512))
            .saturating_sub(number(&plan["peer_mib"])?)
            .min(20480);
        let fixed = number(&plan["fixed_mib"])?;
        let placed = room
            .saturating_sub(fixed)
            .checked_div(unit)
            .context("Unit size")?
            .min(layers);
        ensure!(
            plan["capacity_mib"] == room
                && plan["unit_mib"] == unit
                && plan["resident"] == placed
                && plan["host"] == layers - placed
                && plan["planned_mib"] == fixed + unit * placed
                && placed == 3
        );
    }
    Ok(())
}
fn snapshot() -> Result<usize> {
    let list = include_str!("../../tests/fixtures/historical.sha256");
    let mut names = BTreeSet::new();
    for line in list.lines() {
        let (expected, name) = line.split_once("  ").context("Invalid ledger")?;
        ensure!(
            names.insert(name)
                && name.split('/').all(|n| !matches!(n, "." | ".." | ""))
                && !name.contains('\\')
        );
        let p = Path::new(name);
        ensure!(
            p.is_file() && !p.is_symlink() && hash_file(p)? == expected,
            "Historical artifact changed: {name}"
        );
    }
    ensure!(names.len() > 300);
    Ok(names.len())
}
pub fn verify() -> Result<()> {
    let count = snapshot()?;
    let load = |file: &str| read(&Path::new("evidence").join(file));
    first_run(&load("first-run-windows.json")?)?;
    let runs = load("windows-scheduler-recovery-4090.json")?;
    let rounds = series(&runs["rounds"])?;
    for (index, r) in rounds.iter().enumerate() {
        ensure!(
            r["verified_readbacks"] == 3
                && r["original_instances"] == 3
                && r["restarts"] == index + 1
                && r["generation"] == index + 2
        );
    }
    let paired = compare(
        &load("agent-4090/sequential.json")?,
        &load("agent-4090/interrupt.json")?,
    )?;
    println!(
        "{}",
        json!({"alpha2":alpha2::verify()?,"archive_replay":optimization::replay()?,"residency":residency::verify()?,"v1":live::verify()?,"historical_files":count,"restart_rounds":rounds.len(),"agent":paired})
    );
    Ok(())
}
#[test]
fn reject_bad_handoff() -> Result<()> {
    let a: V = serde_json::from_str(include_str!("../../evidence/agent-4090/sequential.json"))?;
    let b: V = serde_json::from_str(include_str!("../../evidence/agent-4090/interrupt.json"))?;
    compare(&a, &b)?;
    for (pointer, bad) in [
        ("/frame_sha256/0", json!("0".repeat(64))),
        ("/requests/0/completion_ms", json!(100000)),
        ("/same_instances", json!(false)),
        ("/round_trips", json!(0)),
        ("/steps/0", json!(0)),
    ] {
        let mut edit = b.clone();
        *edit.pointer_mut(pointer).unwrap() = bad;
        assert!(compare(&a, &edit).is_err());
    }
    Ok(())
}
