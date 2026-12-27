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
fn pair(report: &V) -> Result<()> {
    let rows = series(&report["observations"])?;
    ensure!(report["schema"] == 1 && hash(&report["reply_sha256"]) && rows.len() == 7);
    let mut turns = vec![];
    for (i, r) in rows.iter().enumerate() {
        let worker = i.saturating_sub(1) % 2;
        ensure!(
            r["managed"] == (i > 0)
                && r["worker"] == worker
                && r["tokens"] == 16
                && number(&r["ms"])? > 0
        );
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
pub(super) fn verify() -> Result<V> {
    let base = Path::new("evidence/v1");
    let check = read(&base.join("linux-check.json"))?;
    let rounds = read(&base.join("linux-rounds.json"))?;
    let revision = &rounds["result"]["revision"];
    let r = &check["result"];
    ensure!(
        check["protocol"] == PROTOCOL
            && rounds["protocol"] == PROTOCOL
            && &r["revision"] == revision
            && revision.as_str().is_some_and(|s| s.len() == 40)
    );
    ensure!(
        hash(&r["manifest_sha256"]) && r["manifest_sha256"] == rounds["result"]["manifest_sha256"]
    );
    ensure!(
        r["status"] == "passed"
            && r["workers"] == 3
            && r["completed"] == 5
            && number(&r["switches"])? >= 9
            && r["bytes"] == 75497472
    );
    let detail = &rounds["result"]["result"];
    ensure!(
        rounds["result"]["passed"] == true
            && detail["bytes"] == r["bytes"]
            && detail["checkpoints"] == 9
            && detail["grants"] == 12
            && detail["switches"] == 11
    );
    pair(&read(&base.join("linux-pair.json"))?)?;
    let stock = read(&base.join("linux-wan.json"))?;
    let extension = read(&base.join("linux-wan-extension.json"))?;
    let mut result = graph(&stock, revision)?;
    result["external_adapter"] = graph(&extension, revision)?;
    ensure!(
        stock["control"]["frames"] == extension["control"]["frames"]
            && stock["reply_sha256"] == extension["reply_sha256"]
    );
    Ok(result)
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
