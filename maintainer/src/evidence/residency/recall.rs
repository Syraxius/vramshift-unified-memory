//! Replay lab receipts for the same reservation with and without a hint.
//! A before/after counter delta separates a real intervention from warmup.
use super::*;

fn check_workers(row: &V, hint: bool) -> Result<()> {
    let steps = series(&row["steps"])?;
    ensure!(steps.len() == 2);
    for (index, snapshot) in steps.iter().enumerate() {
        let [llm, renderer] = series(snapshot)?.as_slice() else {
            bail!("Expected two driver workers")
        };
        for app in [llm, renderer] {
            ensure!(app["memory_owner"] == "driver" && app["turns"] == 0);
            ensure!(app["state"] == "active" && app["scheduling"]["mode"] == "pressure");
        }
        let active = &llm["scheduling"];
        let other = &renderer["scheduling"];
        ensure!(number(&active["managed_allocations"])? > 0 && other["managed_allocations"] == 0);
        ensure!(other.get("recall").is_none());
        if hint {
            let recall = &active["recall"];
            ensure!(recall["requests"] == index && recall["skipped"] == 0);
            ensure!(recall["requested_bytes"] == index as u64 * 2_491_323_904);
        } else {
            ensure!(active.get("recall").is_none());
        }
        if index == 1 {
            ensure!(number(&other["yields"])? > 0);
        }
    }
    Ok(())
}

// The trigger, decoded frames, prompt size and reply digest must agree.
// A valid sample can still lose on any or all of the three time metrics.
fn sample(row: &V, reference: &V, step: u64, mode: &str, hint: bool) -> Result<[u64; 3]> {
    for key in [
        "manifest",
        "revision",
        "inputs",
        "input_sha256",
        "code_review",
    ] {
        ensure!(row[key] == reference[key], "Changed {key}");
    }
    ensure!(row["mode"] == mode && row["interactive_priority"] == (mode != "native"));
    ensure!(row["context"] == "32768" && row["slots"] == "1" && row["workload"] == "render");
    ensure!(row["llm_uvm_requested"] == (mode != "current") && row["recall_requested"] == hint);
    ensure!(row["matched"] == true && row["static_vram"] == false);
    match mode {
        "pressure" => check_workers(row, hint)?,
        "native" => ensure!(row["steps"] == json!([[], []])),
        "current" => {
            let snapshots = series(&row["steps"])?;
            ensure!(snapshots.len() == 2);
            for (i, snapshot) in snapshots.iter().enumerate() {
                let apps = series(snapshot)?;
                ensure!(apps.len() == 2 && apps.iter().all(|a| a["turns"] == i + 1));
            }
        }
        _ => bail!("Unexpected comparison mode"),
    }
    let m = &row["measurement"];
    ensure!(m["frames"] == reference["measurement"]["frames"]);
    ensure!(m["replied_during_render"] == true && m["trigger_step"] == step);
    let [reply] = series(&m["replies"])?.as_slice() else {
        bail!("Expected one reply")
    };
    let [warm] = series(&row["warmup"])?.as_slice() else {
        bail!("Expected one warmup")
    };
    for r in [reply, warm] {
        ensure!(r["sha256"] == reference["warmup"][0]["sha256"]);
        ensure!(r["prompt_tokens"] == reference["warmup"][0]["prompt_tokens"]);
    }
    let sent = number(&m["sent_us"])?;
    let progress = series(&m["progress_us"])?;
    let arrived = progress
        .iter()
        .find(|p| p[0] == step)
        .context("Missing trigger")?;
    ensure!(number(&arrived[1])? <= sent && number(&m["control_us"])? > 0);
    let start = number(&reply["first_us"])?;
    let end = number(&reply["done_us"])?;
    let total = number(&m["total_us"])?;
    ensure!(start > 0 && start <= end && sent + end < total && total <= number(&m["history_us"])?);
    Ok([start, end, total])
}

pub(super) fn replay(report: &V) -> Result<V> {
    let first = &report["regular"][0][0];
    ensure!(hash(&report["worker_id"]) && hash(&first["manifest"]));
    for key in ["launcher", "gguf", "main", "graph"] {
        ensure!(hash(&first["inputs"][key]));
    }
    let frames = series(&first["measurement"]["frames"])?;
    ensure!(frames.len() == 9 && frames.iter().all(hash));
    let mut result = json!({});
    for (key, long, tokens) in [("regular", false, 96), ("review", true, 7577)] {
        let pairs = series(&report[key])?;
        ensure!(pairs.len() == 3);
        let reference = &pairs[0][0];
        ensure!(
            reference["inputs"] == first["inputs"] && reference["manifest"] == first["manifest"]
        );
        ensure!(reference["measurement"]["frames"] == first["measurement"]["frames"]);
        ensure!(hash(&reference["input_sha256"]) && hash(&reference["warmup"][0]["sha256"]));
        ensure!(
            reference["code_review"] == long && reference["warmup"][0]["prompt_tokens"] == tokens
        );
        let mut values = [[[0; 3]; 3]; 2];
        let mut wins = [0; 3];
        for (i, (pair, step)) in pairs.iter().zip([3, 6, 12]).enumerate() {
            let [base, recall] = series(pair)?.as_slice() else {
                bail!("Unpaired run")
            };
            let before = sample(base, reference, step, "pressure", false)?;
            let after = sample(recall, reference, step, "pressure", true)?;
            for j in 0..3 {
                values[0][j][i] = before[j];
                values[1][j][i] = after[j];
                wins[j] += usize::from(after[j] < before[j]);
            }
        }
        let medians = values.map(|arm| {
            arm.map(|mut metric| {
                metric.sort_unstable();
                metric[1]
            })
        });
        result[key] = json!({"metrics":["first_us","reply_us","total_us"],"pairs":pairs.len(),
            "paced_medians":medians[0],"recall_medians":medians[1],"earlier":wins});
    }
    let [short, long, checkpoint] = series(&report["controls"])?.as_slice() else {
        bail!("Missing step 6 controls")
    };
    let review = &report["review"][0][0];
    result["step6_controls"] = json!({
        "native_short":sample(short, first, 6, "native", false)?,
        "native_review":sample(long, review, 6, "native", false)?,
        "checkpoint_review":sample(checkpoint, review, 6, "current", false)?
    });
    Ok(result)
}

#[test]
fn recall_requires_matching_work_and_an_observed_hint() {
    let data: V = serde_json::from_str(include_str!(
        "../../../../evidence/residency/linux-recall.json"
    ))
    .unwrap();
    replay(&data).unwrap();
    for path in [
        "/controls/1/llm_uvm_requested",
        "/controls/2/steps/1/0/turns",
        "/regular/0/1/steps/0/0/scheduling/recall/requests",
        "/regular/0/1/steps/1/0/scheduling/recall/requested_bytes",
        "/regular/1/1/measurement/frames/2",
        "/review/0/0/measurement/replies/0/prompt_tokens",
        "/review/0/0/measurement/replies/0/sha256",
        "/review/1/0/measurement/trigger_step",
        "/review/2/0/steps/1/1/turns",
        "/review/1/1/measurement/sent_us",
    ] {
        let mut bad = data.clone();
        *bad.pointer_mut(path).unwrap() = json!(1);
        assert!(replay(&bad).is_err(), "{path}");
    }
}
