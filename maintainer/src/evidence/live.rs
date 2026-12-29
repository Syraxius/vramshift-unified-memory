//! Validate v1 hardware receipts separately from the frozen pre-v1 archive.
use super::*;
fn graph(report: &V, revision: &V) -> Result<V> {
    ensure!(&report["revision"] == revision && report["schema"] == 2 && report["passed"] == true);
    ensure!(hash(&report["reply_sha256"]) && report["steps"] == json!([5, 20, 35]));
    let frames = series(&report["control"]["frames"])?;
    ensure!(
        frames.len() == 9
            && frames.iter().all(hash)
            && report["control"]["frames"] == report["interrupted"]["frames"]
    );
    for (mode, turns) in [("control", 0), ("interrupted", 3)] {
        let row = &report[mode];
        let render = number(&row["render_ms"])?;
        let total = number(&row["total_ms"])?;
        let requests = series(&row["requests"])?;
        ensure!(
            render > 0 && total >= render && requests.len() == 3 && row["round_trips"] == turns
        );
        let mut previous = 0;
        for (i, q) in requests.iter().enumerate() {
            let from = number(&q["sent_ms"])?;
            let to = number(&q["finished_ms"])?;
            ensure!(
                q["step"] == report["steps"][i] && previous <= from && from < to && to <= total
            );
            ensure!(if turns == 0 {
                from >= render
            } else {
                to < render
            });
            previous = to;
        }
    }
    Ok(
        json!({"matching_frames":frames.len(),"handoffs":3,"control_ms":report["control"]["total_ms"],"interrupted_ms":report["interrupted"]["total_ms"]}),
    )
}
fn same_kit(report: &V, kit: &V) -> Result<()> {
    ensure!(
        report["revision"] == kit["revision"]
            && report["manifest_sha256"] == kit["manifest_sha256"]
    );
    Ok(())
}
fn completions<'a>(report: &'a V, kit: &V, context: u32) -> Result<&'a [V]> {
    same_kit(report, kit)?;
    ensure!(report["context"] == context && report["schema"] == 2 && hash(&report["reply_sha256"]));
    let rows = series(&report["observations"])?;
    for (i, r) in rows.iter().enumerate() {
        ensure!(
            r["managed"] == (i > 0)
                && r["worker"] == i.saturating_sub(1) % 2
                && r["tokens"] == 16
                && number(&r["ms"])? > 0
        );
    }
    ensure!(rows[0]["turns"] == json!([]));
    Ok(rows)
}
pub(super) fn pair(report: &V, kit: &V, context: u32) -> Result<()> {
    let rows = completions(report, kit, context)?;
    ensure!(rows.len() == 7 && report["mode"].is_null());
    let mut turns = vec![];
    for (i, r) in rows.iter().enumerate() {
        let worker = i.saturating_sub(1) % 2;
        if i > 0 {
            if turns.len() == worker {
                turns.push(0);
            }
            turns[worker] += 1;
        }
        ensure!(r["turns"] == json!(turns));
    }
    Ok(())
}
fn diagnostics(check: &V, rounds: &V, os: &str) -> Result<()> {
    let (kind, count, restore, grants) = match os {
        "Linux" => ("linux-arena", 9, "checkpoints", 12),
        "Windows" => ("windows-live", 6, "restores", 8),
        _ => bail!("Unknown test platform"),
    };
    let quick = &check["result"];
    let full = &rounds["result"];
    let detail = &full["result"];
    ensure!(
        check["protocol"] == PROTOCOL
            && rounds["protocol"] == PROTOCOL
            && quick["revision"] == full["revision"]
            && quick["revision"]
                .as_str()
                .is_some_and(|s| s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            && hash(&quick["manifest_sha256"])
            && quick["manifest_sha256"] == full["manifest_sha256"]
            && quick["test"] == kind
            && full["test"] == kind
            && full["os"] == os
    );
    ensure!(
        quick["status"] == "passed"
            && quick["workers"] == 3
            && quick["completed"] == 5
            && number(&quick["switches"])? >= 9
            && quick["bytes"] == 9 * (8 << 20)
    );
    ensure!(
        full["passed"] == true
            && detail["bytes"] == count * (8 << 20)
            && detail[restore] == count
            && detail["grants"] == grants
            && number(&detail["grants"])? == number(&detail["switches"])? + 1
    );
    Ok(())
}

fn hardware(base: &Path, os: &str, context: u32) -> Result<V> {
    let load = |test: &str| read(&base.join(format!("{}-{test}.json", os.to_ascii_lowercase())));
    let check = load("check")?;
    let rounds = load("rounds")?;
    diagnostics(&check, &rounds, os)?;
    pair(&load("pair")?, &check["result"], context)?;
    Ok(check["result"].clone())
}

pub(super) fn verify() -> Result<V> {
    let base = Path::new("evidence/v1");
    let linux = hardware(base, "Linux", 24576)?;
    let revision = &linux["revision"];
    let stock = read(&base.join("linux-wan.json"))?;
    let extension = read(&base.join("linux-wan-extension.json"))?;
    let mut result = graph(&stock, revision)?;
    result["external_adapter"] = graph(&extension, revision)?;
    ensure!(
        stock["control"]["frames"] == extension["control"]["frames"]
            && stock["reply_sha256"] == extension["reply_sha256"]
    );
    let windows = hardware(base, "Windows", 98304)?;
    ensure!(linux["revision"] == windows["revision"]);
    let installed = read(&base.join("windows-installed.json"))?;
    pair(&installed, &windows, 98304)?;
    let reference = read(&base.join("windows-pair.json"))?;
    ensure!(reference["reply_sha256"] == installed["reply_sha256"]);
    for i in 1..=3 {
        let report = read(&base.join(format!("windows-together-{i}.json")))?;
        ensure!(
            report["mode"] == "co-resident"
                && report["warmup_cycles"] == 3
                && report["reply_sha256"] == reference["reply_sha256"]
        );
        crate::pair::shared_window(completions(&report, &windows, 32768)?)?;
    }
    let n = pressure(&read(&base.join("windows-pressure.json"))?, &windows)?;
    vision(&read(&base.join("windows-vision.json"))?, &windows)?;
    Ok(
        json!({"linux":result,"windows":{"full_readback_bytes":n,"vision_jobs":3,"resident_pairs":3,"handoff_pairs":2}}),
    )
}
#[test]
fn missing_return_or_unmatched_work_is_rejected() -> Result<()> {
    let source: V = serde_json::from_str(include_str!("../../../evidence/v1/linux-wan.json"))?;
    for (path, value) in [
        ("/control/frames/1", json!("a".repeat(64))),
        ("/interrupted/round_trips", json!(2)),
        ("/control/requests/0/sent_ms", json!(0)),
        ("/interrupted/requests/1/finished_ms", json!(99000)),
    ] {
        let mut bad = source.clone();
        *bad.pointer_mut(path).unwrap() = value;
        assert!(graph(&bad, &source["revision"]).is_err());
    }
    Ok(())
}

#[test]
fn reject_mismatched_hardware_or_substituted_replies() -> Result<()> {
    let check: V = serde_json::from_str(include_str!("../../../evidence/v1/linux-check.json"))?;
    let rounds: V = serde_json::from_str(include_str!("../../../evidence/v1/linux-rounds.json"))?;
    let rows: V = serde_json::from_str(include_str!("../../../evidence/v1/linux-pair.json"))?;
    diagnostics(&check, &rounds, "Linux")?;
    assert!(diagnostics(&check, &rounds, "Windows").is_err());
    for path in [
        "/result/manifest_sha256",
        "/result/test",
        "/result/result/bytes",
        "/result/result/grants",
        "/result/result/checkpoints",
    ] {
        let mut bad = rounds.clone();
        *bad.pointer_mut(path).unwrap() = V::Null;
        assert!(diagnostics(&check, &bad, "Linux").is_err());
    }
    pair(&rows, &check["result"], 24576)?;
    for path in [
        "/manifest_sha256",
        "/revision",
        "/context",
        "/observations/3/turns/0",
        "/observations/4/worker",
    ] {
        let mut bad = rows.clone();
        *bad.pointer_mut(path).unwrap() = V::Null;
        assert!(pair(&bad, &check["result"], 24576).is_err());
    }
    Ok(())
}

fn pressure(report: &V, kit: &V) -> Result<u64> {
    same_kit(report, kit)?;
    ensure!(report["schema"] == 1 && report["parked"] == true);
    let cap = report["large"][0]["total_bytes"]
        .as_u64()
        .filter(|&n| n > 0)
        .context("Invalid capacity")?;
    let size = cap.checked_add((64 << 20) + 13).context("Overflow")?;
    for (name, bytes) in [("large", size), ("peer", 16 << 20)] {
        let rows = series(&report[name])?;
        ensure!(rows.len() == 2);
        for (i, r) in rows.iter().enumerate() {
            ensure!(
                r["phase"] == i
                    && r["logical_bytes"] == bytes
                    && r["total_bytes"] == cap
                    && r["free_bytes"].as_u64().is_some_and(|n| n <= cap)
            );
        }
        ensure!(number(&rows[1]["elapsed_ms"])? >= number(&rows[0]["elapsed_ms"])?);
    }
    Ok(size)
}

fn vision(report: &V, kit: &V) -> Result<()> {
    same_kit(report, kit)?;
    ensure!(
        report["schema"] == 1
            && report["context"] == 131072
            && report["reserve_mib"] == 1536
            && report["verify_window"] == 16
            && report["same_processes"] == true
            && report["matched_workers"] == 2
            && report["during_job"] == 2
    );
    let samples = series(&report["latents"])?;
    ensure!(
        samples.len() == 3
            && samples.iter().all(|s| hash(&s["sha256"])
                && s["shape"] == json!([1, 64, 96, 56])
                && s["seconds"].as_f64().is_some_and(|t| t > 0.))
    );
    ensure!(
        samples[0]["sha256"] == samples[2]["sha256"]
            && samples[0]["sha256"] != samples[1]["sha256"]
    );
    let views = series(&report["vision"])?;
    ensure!(views.len() == 5 && report["turns"] == json!([[1, 2], [3, 4], [4, 5]]));
    for (i, color) in ["green", "red", "blue", "green", "blue"]
        .into_iter()
        .enumerate()
    {
        ensure!(
            views[i]["turn"] == i + 1
                && views[i]["color"] == color
                && views[i]["seconds"].as_f64().is_some_and(|n| n > 0.)
        );
    }
    let times = series(&report["answers"])?;
    ensure!(times.len() == 4 && times.iter().all(|t| t.as_f64().is_some_and(|n| n > 0.)));
    Ok(())
}

#[test]
fn reject_incomplete_windows_readback_and_wrong_vision_control() -> Result<()> {
    let quick: V = serde_json::from_str(include_str!("../../../evidence/v1/windows-check.json"))?;
    let mut readback: V =
        serde_json::from_str(include_str!("../../../evidence/v1/windows-pressure.json"))?;
    let mut images: V =
        serde_json::from_str(include_str!("../../../evidence/v1/windows-vision.json"))?;
    let kit = &quick["result"];
    pressure(&readback, kit)?;
    vision(&images, kit)?;
    readback["large"][1]["logical_bytes"] = readback["large"][0]["total_bytes"].clone();
    assert!(pressure(&readback, kit).is_err());
    images["latents"][1]["sha256"] = images["latents"][0]["sha256"].clone();
    assert!(vision(&images, kit).is_err());
    Ok(())
}
