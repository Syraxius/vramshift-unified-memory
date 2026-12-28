//! Keep checkpointed, resident and CUDA-managed memory comparisons separate.
//! A shorter reply cannot substitute for a completed render or vice versa.
use super::*;

fn check_row(row: &V, report: &V, frames: &str) -> Result<()> {
    let build = &report["builds"][row["build"].as_str().context("Missing build")?];
    ensure!(hash(&build["manifest"]) && hash(&build["worker_id"]));
    ensure!(row["frames_sha256"] == frames && row["step"] == 6);
    ensure!(row["reply"] == report["reply"] && row["warmup"] == report["reply"]);
    let first = number(&row["first_us"])?;
    let reply = number(&row["reply_us"])?;
    let ask = number(&row["ask_us"])?;
    ensure!(number(&row["control_us"])? > 0 && ask > 0 && first > 0 && first <= reply);
    ensure!(row["during"] == true && ask + reply < number(&row["total_us"])?);
    match row["mode"].as_str() {
        Some("native") => ensure!(row["before"] == json!([]) && row["after"] == json!([])),
        Some("pressure") => {
            ensure!(row["before"] == json!([0, 0]) && row["after"] == row["before"]);
            let samples = series(&row["pressure"])?;
            ensure!(samples.len() == 2 && samples[0] == json!([0, 0, 0, 0, 0, 0]));
            let values = series(&samples[1])?
                .iter()
                .map(number)
                .collect::<Result<Vec<_>>>()?;
            let [_, pending, waits, delay, yields, held] = values[..] else {
                bail!("Missing pressure counters")
            };
            ensure!(0 < waits && waits <= pending && delay > 0 && yields > 0 && held > 0);
            if row["uvm"] == true {
                ensure!(number(&row["uvm_calls"][0])? > 0 && row["uvm_calls"][1] == 0);
            }
        }
        Some("managed" | "current") => {
            ensure!(row["uvm"] == false && row["before"] == json!([1, 1]));
            ensure!(row["after"] == json!([2, 2]), "Unexpected second handoff");
        }
        _ => bail!("Unknown scheduler"),
    }
    Ok(())
}

pub(super) fn replay(report: &V) -> Result<V> {
    ensure!(hash(&report["input_sha256"]) && hash(&report["reply"]));
    for key in ["launcher", "gguf", "main", "graph"] {
        ensure!(hash(&report["inputs"][key]));
    }
    let frames = series(&report["frames"])?;
    ensure!(frames.len() == 9 && frames.iter().all(hash));
    let key = digest(
        frames
            .iter()
            .filter_map(V::as_str)
            .collect::<String>()
            .as_bytes(),
    );
    let mut result = json!({});
    for (group, ctx, count) in [("resident", 2048, 4), ("uvm", 32768, 3)] {
        let mut pairs = vec![];
        for pair in series(&report[group])? {
            let rows = series(pair)?;
            ensure!(
                rows.len() == 2 && rows[0]["mode"] == "native" && rows[1]["mode"] == "pressure"
            );
            for row in rows {
                check_row(row, report, &key)?;
                ensure!(row["ctx"] == ctx && row["uvm"] == (group == "uvm"));
            }
            pairs.push((&rows[0], &rows[1]));
        }
        ensure!(pairs.len() == count);
        result[group] = service_objectives(&pairs)?;
    }
    // The first feasibility run used a shell flag. It predates successful
    // allocation counters and cannot enter either of the measured cohorts.
    let pilot = series(&report["uvm_pilot"])?;
    ensure!(pilot.len() == 2);
    for row in pilot {
        ensure!(row["uvm"] == "env" && row["ctx"] == 32768);
        check_row(row, report, &key)?;
    }
    let trials = series(&report["checkpoint"])?;
    ensure!(trials.len() == 8);
    for row in trials {
        ensure!(matches!(row["mode"].as_str(), Some("managed" | "current")));
        check_row(row, report, &key)?;
    }
    let servers = series(&report["servers"])?;
    ensure!(servers.len() == 4);
    for (row, mode) in servers
        .iter()
        .zip(["native", "current", "managed", "managed"])
    {
        ensure!(row["ctx"] == 8192 && row["mode"] == mode);
        if mode == "managed" {
            ensure!(row["before"] == row["after"] && series(&row["before"])?.len() == 2);
            let paid = series(&row["reserved_bytes"])?;
            ensure!(paid.len() == 2 && paid.iter().all(|n| n.as_u64().is_some_and(|x| x > 0)));
        }
        ensure!(series(&row["replies"])?.len() == 2);
        for (i, reply) in series(&row["replies"])?.iter().enumerate() {
            ensure!(hash(&reply["sha256"]) && reply["sha256"] == servers[0]["warmup"][i]);
            ensure!(reply["sha256"] == row["warmup"][i]);
            ensure!(number(&reply["done_us"])? <= number(&row["total_us"])?);
        }
    }
    Ok(result)
}

#[test]
fn distinguish_memory_owners_and_reject_drift() {
    let data: V = serde_json::from_str(include_str!(
        "../../../../evidence/residency/linux-pressure.json"
    ))
    .unwrap();
    replay(&data).unwrap();
    for path in [
        "/resident/0/1/after/1",
        "/uvm/0/1/uvm_calls/0",
        "/uvm/0/1/frames_sha256",
        "/checkpoint/0/after/1",
        "/servers/1/replies/1/sha256",
        "/servers/2/after/0",
    ] {
        let mut bad = data.clone();
        *bad.pointer_mut(path).unwrap() = if path.ends_with("uvm_calls/0") {
            json!(0)
        } else {
            json!(99)
        };
        assert!(replay(&bad).is_err(), "{path}");
    }
}
