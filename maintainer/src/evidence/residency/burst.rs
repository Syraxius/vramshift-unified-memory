//! Experiment 61. Score both observed completion boundaries. The client
//! can observe a successful render before its history query returns.
use super::*;

pub(super) fn check_sample(row: &V, report: &V, dll: &V, step: usize) -> Result<()> {
    let model = row["model"].as_str().context("Missing model")?;
    let expected = &report["models"][model]["reply_sha256"];
    ensure!(hash(expected) && row["reply"] == *expected && row["warmup"] == *expected);
    ensure!(
        row["events"] == 128
            && row["rgb"] == report["rgb_sha256"]
            && row["control_rgb"] == row["rgb"]
            && row["during"] == true
    );
    let ask = number(&row["ask_us"])?;
    let first = number(&row["first_us"])?;
    let reply = number(&row["reply_us"])?;
    let prompt = number(&row["prompt_eval_us"])?;
    let decode = number(&row["decode_us"])?;
    ensure!(prompt > 0 && prompt <= first && decode > 0 && prompt + decode <= reply);
    let success = number(&row["success_us"])?;
    let history = number(&row["total_us"])?;
    ensure!(number(&row["solo_us"])? > 0 && number(&row["control_us"])? > 0);
    ensure!(ask > 0 && first > 0 && first <= reply && number(&row["gap_us"])? <= reply);
    // The socket trace uses whole wall-clock milliseconds. Check alignment
    // against the monotonic request and history clocks before scoring.
    let ticks = series(&row["steps_ms"])?
        .iter()
        .map(number)
        .collect::<Result<Vec<_>>>()?;
    ensure!(
        (1..=24).contains(&step)
            && row["step"] == step
            && ticks.len() == 24
            && ticks.windows(2).all(|p| p[0] <= p[1])
    );
    ensure!(ask.abs_diff(ticks[step - 1] * 1000) <= 2000 && ticks[23] * 1000 <= success);
    ensure!(ask + reply < success && success <= history + 2000);

    if row["mode"] == "native" {
        ensure!(row["library"] == "native" && row["counters"] == json!([]));
    } else {
        let expected_mode = match row["mode"].as_str() {
            Some("driver") => 3,
            Some("pressure") => 5,
            _ => bail!("Unexpected worker mode"),
        };
        ensure!(row["library"] == *dll);
        let counters = series(&row["counters"])?;
        ensure!(counters.len() == 2);
        for (index, c) in counters.iter().enumerate() {
            let v = series(c)?.iter().map(number).collect::<Result<Vec<_>>>()?;
            ensure!(v.len() == 9 && v[0] == expected_mode && v[5..8] == [0, 0, 0]);
            ensure!(v[2] <= v[8] && (v[2] > 0) == (index == 1) && (v[3] > 0) == (index == 1));
        }
    }
    Ok(())
}

fn summarize(pairs: &[(&V, &V)]) -> Result<V> {
    let mut answer = [0u64; 2];
    let mut prefix = [0u64; 2];
    let mut tail = [0u64; 2];
    let mut prompt = [0u64; 2];
    let mut decode = [0u64; 2];
    let mut worst_start = [0u64; 2];
    for &(a, b) in pairs {
        for (i, trial) in [a, b].iter().enumerate() {
            let ask = number(&trial["ask_us"])?;
            let reply = number(&trial["reply_us"])?;
            prefix[i] += ask;
            answer[i] += reply;
            prompt[i] += number(&trial["prompt_eval_us"])?;
            decode[i] += number(&trial["decode_us"])?;
            worst_start[i] = worst_start[i].max(number(&trial["first_us"])?);
            tail[i] += number(&trial["total_us"])? - (ask + reply);
        }
    }
    Ok(json!({
        "history":service_objectives(pairs)?,
        "execution_success":score_at(pairs,"success_us")?,
        "before_request_us":prefix,"answer_us":answer,"remaining_render_us":tail,
        "prompt_eval_us":prompt,"decode_us":decode,"worst_first_us":worst_start,
    }))
}

pub(super) fn replay(report: &V, reference: &V) -> Result<V> {
    for k in [
        "gpu",
        "driver",
        "llama_cpp",
        "launcher_sha256",
        "main_sha256",
        "source_graph_sha256",
        "steps",
        "width",
        "height",
        "frames",
        "reply_tokens",
        "models",
        "rgb_sha256",
    ] {
        ensure!(report[k] == reference[k], "Workload changed: {k}");
    }
    ensure!(
        report["policy_us"]
            == json!({"period":4000000,"limit":3488000,"slice":4000,"activity":60000})
    );
    let followup = &report["completed_graphs"];
    ensure!(followup["observations"] == 2 && followup["within_us"] == 100000);
    ensure!(report["dll"] != followup["dll"] && report["worker_id"] != followup["worker_id"]);
    let mut result = score_blocks(report, report, &[6, 3, 12, 6])?;
    result["completed_graphs"] = score_blocks(report, followup, &[6, 9])?;
    Ok(result)
}

fn score_blocks(report: &V, variant: &V, arrivals: &[usize]) -> Result<V> {
    ensure!(hash(&variant["dll"]) && hash(&variant["worker_id"]));
    let runs = series(&variant["trials"])?;
    ensure!(runs.len() == arrivals.len() * 4);
    let mut pairs = Vec::new();
    for (index, (chunk, &step)) in runs.chunks_exact(4).zip(arrivals).enumerate() {
        // Each four-launch block reverses both models' arm order.
        for (model, i, j) in [("glimmer", 3, 0), ("qwen", 1, 2)] {
            let (direct, paced) = if index % 2 == 0 {
                (&chunk[i], &chunk[j])
            } else {
                (&chunk[j], &chunk[i])
            };
            ensure!(direct["mode"] == "native" && paced["mode"] == "driver");
            for row in [direct, paced] {
                ensure!(row["model"] == model);
                check_sample(row, report, &variant["dll"], step)?;
            }
            pairs.push((direct, paced));
        }
    }
    let mut result = json!({"overall":summarize(&pairs)?});
    for model in ["glimmer", "qwen"] {
        let group = pairs
            .iter()
            .copied()
            .filter(|(direct, _)| direct["model"] == model)
            .collect::<Vec<_>>();
        result[model] = summarize(&group)?;
    }
    Ok(result)
}

#[test]
fn replay_rejects_missed_arrivals_incomplete_work_and_imbalanced_controls() {
    let original: V = serde_json::from_str(include_str!(
        "../../../../evidence/residency/windows-burst.json"
    ))
    .unwrap();
    let reference: V = serde_json::from_str(include_str!(
        "../../../../evidence/residency/windows-phases.json"
    ))
    .unwrap();
    let result = replay(&original, &reference).unwrap();
    assert_eq!(result["overall"]["history"]["pairs"], 8);
    assert_eq!(result["completed_graphs"]["overall"]["history"]["pairs"], 4);
    assert_eq!(result["overall"]["history"]["earlier_complete_reply"], 8);
    assert_eq!(result["overall"]["history"]["both_earlier"], 4);
    assert_eq!(
        result["overall"]["history"]["all_objectives_improved"],
        false
    );
    assert_eq!(
        result["overall"]["history"]["direct_render_sum_us"],
        142833230
    );
    assert_eq!(
        result["overall"]["history"]["paced_render_sum_us"],
        134169210
    );
    assert_eq!(
        result["glimmer"]["worst_first_us"],
        json!([955590, 3930820])
    );
    for path in [
        "/completed_graphs/trials/0/library",
        "/completed_graphs/trials/7/step",
        "/completed_graphs/within_us",
        "/trials/0/success_us",
        "/trials/0/steps_ms/5",
        "/trials/0/counters/1/2",
        "/trials/1/library",
        "/trials/2/warmup",
        "/trials/3/control_rgb",
        "/trials/4/step",
        "/trials/6/reply_us",
        "/trials/9/during",
        "/trials/11/mode",
        "/trials/15/prompt_eval_us",
        "/trials/14/decode_us",
    ] {
        let mut bad = original.clone();
        *bad.pointer_mut(path).unwrap() = json!(0);
        assert!(replay(&bad, &reference).is_err(), "{path}");
    }
    let mut incomplete = original;
    incomplete["trials"].as_array_mut().unwrap().pop();
    assert!(replay(&incomplete, &reference).is_err());
}
