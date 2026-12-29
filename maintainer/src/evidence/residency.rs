//! Replay measured outcomes independently of what the launch tool reported.
//! Keep failed probes visible without letting them qualify a build.
use super::*;
mod burst;
mod linux_pressure;
mod pressure;
mod recall;

fn load(os: &str, name: &str) -> Result<V> {
    let v = read(&Path::new("evidence/residency").join(format!("{os}-{name}.json")))?;
    ensure!(v["os"] == os);
    Ok(v)
}

fn hashes(report: &V, key: &str) -> Result<Vec<V>> {
    series(&report[key])?
        .iter()
        .map(|r| {
            ensure!(hash(&r["sha256"]));
            Ok(r["sha256"].clone())
        })
        .collect()
}

pub(super) fn matching(rows: &[V], reference: &V, modes: &[&str]) -> Result<()> {
    ensure!(rows.len() == modes.len());
    let r = &reference["measurement"];
    let expected = hashes(r, "replies")?;
    for (trial, mode) in rows.iter().zip(modes) {
        for key in [
            "manifest",
            "revision",
            "context",
            "second_context",
            "input_sha256",
            "workload",
            "inputs",
        ] {
            ensure!(trial[key] == reference[key], "Inconsistent {key}");
        }
        let m = &trial["measurement"];
        ensure!(
            trial["mode"] == *mode
                && m["frames"] == r["frames"]
                && hashes(m, "replies")? == expected
        );
        ensure!(trial["matched"] == (hashes(trial, "warmup")? == expected));
        ensure!(number(&m["total_us"])? > 0);
    }
    Ok(())
}

fn replays(os: &str) -> Result<V> {
    let pair = load(os, "pair")?;
    let solo = load(os, "solo")?;
    let win = os == "windows";
    ensure!(pair["inputs"] == solo["inputs"]);
    let control = &pair["launches"][0];
    ensure!(
        control["context"] == if win { "81920" } else { "8192" }
            && control["second_context"] == if win { "8192" } else { "512" }
            && control["workload"] == "pair"
            && solo["launches"][0]["workload"] == "solo"
            && solo["launches"][0]["context"] == "8192"
            && control["manifest"] == solo["launches"][0]["manifest"]
    );
    let fixed = series(&pair["fixed_controls"])?;
    matching(fixed, control, &["current"; 3])?;
    let mut times = Vec::new();
    for f in fixed {
        let steps = series(&f["steps"])?;
        ensure!(steps.len() == 2 && f["matched"] == true);
        for s in steps {
            ensure!(
                series(s)?.len() == 2
                    && series(s)?
                        .iter()
                        .all(|app| app["admission"]["policy"] == "fixed")
            );
        }
        ensure!(number(&steps[1][0]["turns"])? > number(&steps[0][0]["turns"])?);
        times.push(number(&f["measurement"]["total_us"])?);
    }
    times.sort();
    let mut result = json!({"fixed_median_us":times[1]});
    for (key, trial) in [("pair", &pair), ("solo", &solo)] {
        let stats = crate::paired::summarize(trial)?;
        ensure!(stats["pairs"] == 10 && stats["warm_gate"] == true);
        result[key] = stats;
    }
    let video = load(os, "render")?;
    let render = series(&video["trials"])?;
    matching(render, &render[0], &["native", "current", "adaptive"])?;
    ensure!(
        video["inputs"]["gguf"] == pair["inputs"]["gguf"]
            && video["inputs"]["launcher"] == pair["inputs"]["launcher"]
    );
    ensure!(render[0]["manifest"] == control["manifest"] && render[0]["workload"] == "render");
    let frames = series(&render[0]["measurement"]["frames"])?;
    ensure!(frames.len() == 9 && frames.iter().all(hash));
    for r in render {
        let m = &r["measurement"];
        ensure!(
            series(&m["replies"])?.len() == 4 && number(&m["sent_us"])? < number(&m["total_us"])?
        );
    }
    // Native Windows, and both managed probes on each machine, diverged
    // from their own warm-up. Measured requests agreed across launch arms.
    ensure!(
        render[0]["matched"] == !win
            && render[1]["matched"] == false
            && render[2]["matched"] == false
    );
    result["render"] = json!({"qualified":false,"times_us":render.iter().map(|v|&v["measurement"]["total_us"]).collect::<Vec<_>>()});
    if win {
        let probes = &video["diagnostics"];
        let digest = hashes(&render[0]["measurement"], "replies")?;
        // A separate build replays the original four-client workload.
        // Matching measured replies cannot override either warmup failure.
        let four = load(os, "four-elastic")?;
        let arms = series(&four["trials"])?;
        matching(arms, &arms[0], &["native", "elastic"])?;
        for arm in arms {
            ensure!(
                arm["matched"] == false
                    && arm["slots"] == "4"
                    && arm["interactive_priority"] == false
                    && arm["static_vram"] == false
                    && arm["measurement"]["replied_during_render"] == true
            );
            ensure!(
                arm["inputs"] == video["inputs"]
                    && arm["context"] == render[0]["context"]
                    && arm["input_sha256"] == render[0]["input_sha256"]
                    && arm["measurement"]["frames"] == render[0]["measurement"]["frames"]
                    && hashes(&arm["measurement"], "replies")? == digest
            );
        }
        result["four_client_replay"] = json!({"qualified":false,
            "times_us":arms.iter().map(|v| &v["measurement"]["total_us"]).collect::<Vec<_>>()});
        for name in ["trace", "cover", "pool", "bounded"] {
            let r = &probes[name];
            ensure!(
                r["inputs"] == video["inputs"]
                    && r["context"] == "8192"
                    && r["measurement"]["frames"] == render[0]["measurement"]["frames"]
                    && hashes(&r["measurement"], "replies")? == digest
                    && hashes(r, "warmup")? != digest
                    && r["matched"] == false
            );
        }
        let steps = series(&probes["bounded"]["steps"])?;
        ensure!(steps.len() == 2 && probes["bounded"]["mode"] == "pool");
        let requests = |step: &V| number(&step[1]["admission"]["pool_requests"]);
        let extra = requests(&steps[1])?
            .checked_sub(requests(&steps[0])?)
            .context("Regressing counter")?;
        ensure!(extra > 0);
        result["render"]["pool_probe"] = json!({"requests":extra,"total_us":number(&probes["bounded"]["measurement"]["total_us"])?});
    } else {
        let large = &video["larger_context"];
        ensure!(
            large[0]["status"] == "render_failed"
                && large[1]["context"] == "32768"
                && large[1]["matched"] == false
                && large[1]["measurement"]["frames"] == render[0]["measurement"]["frames"]
        );
        let boundary = load(os, "boundary")?;
        let trials = series(&boundary["trials"])?;
        matching(trials, &trials[0], &["native", "current", "adaptive"])?;
        ensure!(
            trials[0]["context"] == "10240"
                && trials[0]["second_context"] == "512"
                && trials.iter().all(|r| r["matched"] == true)
        );
        ensure!(
            trials[2]["steps"][0][1]["admission"]["conflicts"] == 1
                && trials[2]["steps"][0][0]["state"] == "parked"
        );
    }
    // A separately packaged binary only gets a smoke receipt. Its
    // measurements must never extend a development timing series.
    let stage = load(os, "staged")?;
    let gpu = &stage["check"]["result"];
    ensure!(
        gpu["workers"] == 3
            && gpu["status"] == "passed"
            && gpu["completed"] == 5
            && gpu["switches"] == 11
            && gpu["bytes"] == 75497472
    );
    let trials = series(&stage["trials"])?;
    matching(trials, &trials[0], &["native", "adaptive"])?;
    let direct = &trials[0];
    ensure!(
        direct["inputs"] == pair["inputs"]
            && direct["revision"] == gpu["revision"]
            && direct["manifest"] == gpu["manifest_sha256"]
            && direct["manifest"] != control["manifest"]
            && direct["context"] == control["context"]
            && direct["second_context"] == control["second_context"]
            && direct["input_sha256"] == control["input_sha256"]
            && trials.iter().all(|v| v["matched"] == true)
            && hashes(&direct["measurement"], "replies")?
                == hashes(&control["measurement"], "replies")?
    );
    let states = series(&trials[1]["steps"])?;
    ensure!(states.len() == 2 && series(&states[0])?.len() == 2 && series(&states[1])?.len() == 2);
    for i in 0..2 {
        ensure!(states[0][i]["turns"] == states[1][i]["turns"]);
        for step in states {
            ensure!(
                step[i]["state"] == "active"
                    && step[i]["admission"]["policy"] == "adaptive"
                    && step[i]["admission"]["reserved_bytes"]
                        .as_u64()
                        .is_some_and(|v| v > 0)
            );
        }
    }
    if win {
        let probe = &stage["pool"];
        ensure!(
            probe["mode"] == "pool"
                && probe["manifest"] == direct["manifest"]
                && probe["inputs"] == video["inputs"]
                && probe["matched"] == false
                && probe["measurement"]["frames"] == render[0]["measurement"]["frames"]
                && hashes(&probe["measurement"], "replies")?
                    == hashes(&render[0]["measurement"], "replies")?
                && hashes(probe, "warmup")? != hashes(&probe["measurement"], "replies")?
        );
        ensure!(
            number(&probe["steps"][1][1]["admission"]["pool_requests"])?
                > number(&probe["steps"][0][1]["admission"]["pool_requests"])?
        );
        result["render"]["package_pool_us"] = probe["measurement"]["total_us"].clone();
    }
    Ok(result)
}

fn kernels() -> Result<V> {
    let mut results = json!({});
    let mut controls = Vec::new();
    for os in ["linux", "windows"] {
        let blocks = load(os, "blocks")?;
        let rows = series(&blocks["trials"])?;
        ensure!(rows.len() == 2);
        let mut medians = Vec::new();
        for (i, (r, n)) in rows.iter().zip([1, 8]).enumerate() {
            ensure!(
                r["matrices"] == n
                    && r["platform"] == os
                    && r["products"] == 128
                    && r["scalar_blocks"] == 778240 * n
                    && r["names"] == json!(["lanes8_1", "striped_1", "digits_1"])
            );
            ensure!(
                r["ptx"] == crate::blocks::PTX
                    && r["model"] == crate::blocks::MODEL
                    && hash(&r["result"])
            );
            if os == "linux" {
                controls.push(r["result"].clone())
            } else {
                ensure!(controls[i] == r["result"])
            }
            let variants = series(&r["us"])?;
            ensure!(variants.len() == 3);
            let mut med = Vec::new();
            for samples in variants {
                let mut values = series(samples)?
                    .iter()
                    .map(|s| {
                        s.as_f64()
                            .filter(|v| *v > 0.)
                            .context("Bad kernel duration")
                    })
                    .collect::<Result<Vec<_>>>()?;
                ensure!(values.len() == 12);
                values.sort_by(f64::total_cmp);
                med.push((values[5] + values[6]) / 2.);
            }
            medians.push(med);
        }
        results[os] = json!(medians);
    }
    Ok(results)
}
// Unlike the four-client probe, each interactive trial has one complete
// answer and an uninterrupted video as controls, both in the same launch.
fn interactive(v: &V) -> Result<V> {
    ensure!(v["step"] == 6 && v["steps"] == 24 && v["frames"] == 9 && v["reply_tokens"] == 128);
    ensure!(v["models"]["glimmer"]["context"] == 131072 && v["models"]["qwen"]["context"] == 8192);
    ensure!(
        v["workers"]["direct"] == "native"
            && hash(&v["workers"]["fixed"])
            && hash(&v["workers"]["elastic"])
            && v["workers"]["fixed"] != v["workers"]["elastic"]
    );
    ensure!(hash(&v["rgb_sha256"]) && hash(&v["manifest_sha256"]));
    let mut summary = json!({});
    for group in series(&v["groups"])? {
        let model = group["model"].as_str().context("Missing model")?;
        let allocator = group["allocator"].as_str().context("Missing allocator")?;
        let mode = group["mode"].as_str().context("Missing policy")?;
        ensure!(matches!(model, "glimmer" | "qwen") && matches!(allocator, "standard" | "static"));
        ensure!(matches!(mode, "direct" | "fixed" | "elastic"));
        let reference = &v["models"][model]["reply_sha256"];
        ensure!(hash(reference) && summary[model][allocator][mode].is_null());
        let rows = series(&group["trials"])?;
        let launches = match (mode, allocator, model) {
            ("elastic", "static", _) | ("fixed", "standard", "qwen") => 1,
            ("fixed", "static", "qwen") => 2,
            _ => 3,
        };
        ensure!(rows.len() == launches);
        let mut ids = BTreeSet::new();
        for row in rows {
            ensure!(ids.insert(number(&row["launch"])?));
            let first = number(&row["first_us"])?;
            let reply = number(&row["reply_us"])?;
            let ask = number(&row["ask_us"])?;
            let done = number(&row["total_us"])?;
            ensure!(number(&row["control_us"])? > 0 && ask > 0 && first > 0 && first <= reply);
            ensure!(row["during"] == true && ask + reply < done);
            ensure!(row["control_rgb"] == v["rgb_sha256"] && row["rgb"] == v["rgb_sha256"]);
            ensure!(row["warmup"] == *reference && row["reply"] == *reference);
            if mode == "direct" {
                ensure!(row["before"] == json!([]) && row["after"] == json!([]));
            } else {
                let before = series(&row["before"])?;
                let after = series(&row["after"])?;
                ensure!(before.len() == 2 && after.len() == 2);
                for i in 0..2 {
                    ensure!(number(&before[i])? > 0 && number(&before[i])? <= number(&after[i])?);
                }
                if mode == "elastic" {
                    ensure!((number(&row["pool_requests"])? > 0) == (allocator == "standard"));
                    if before == after {
                        let seats = series(&row["reservations_bytes"])?;
                        ensure!(
                            seats.len() == 2
                                && seats.iter().all(|n| n.as_u64().is_some_and(|v| v > 0))
                        );
                    }
                }
            }
        }
        let mut stats = json!({"n": rows.len()});
        for key in ["control_us", "first_us", "reply_us", "total_us"] {
            let mut values = rows
                .iter()
                .map(|r| number(&r[key]))
                .collect::<Result<Vec<_>>>()?;
            values.sort_unstable();
            let n = values.len();
            stats[key] = json!((values[(n - 1) / 2] + values[n / 2]) / 2);
        }
        summary[model][allocator][mode] = stats;
    }
    ensure!(!summary["qwen"]["standard"]["fixed"].is_null());
    for model in ["glimmer", "qwen"] {
        ensure!(!summary[model]["static"]["fixed"].is_null());
        for allocator in ["standard", "static"] {
            for mode in ["direct", "elastic"] {
                ensure!(!summary[model][allocator][mode].is_null());
            }
        }
    }
    Ok(summary)
}

#[test]
fn interactive_checks_real_overlap_and_both_output_controls() {
    let original: V = serde_json::from_str(include_str!(
        "../../../evidence/residency/windows-elastic.json"
    ))
    .unwrap();
    interactive(&original).unwrap();
    for (key, bad) in [
        ("during", json!(false)),
        ("reply", json!("bad")),
        ("rgb", json!("bad")),
        ("total_us", json!(1)),
    ] {
        let mut report = original.clone();
        report["groups"][0]["trials"][0][key] = bad;
        assert!(interactive(&report).is_err());
    }
}

fn phase_controls(report: &V) -> Result<V> {
    let solo = series(&report["solo"])?;
    let mut modes = BTreeSet::new();
    let expected = &solo[0]["warmup"];
    ensure!(hash(expected));
    for row in solo {
        let mode = row["mode"].as_str().context("Missing arm")?;
        let first = number(&row["first_us"])?;
        let reply = number(&row["reply_us"])?;
        ensure!(row["waits"] == 0 && modes.insert(mode));
        ensure!(row["answer"] == *expected && row["warmup"] == *expected);
        ensure!(first > 0 && first <= reply && reply <= number(&row["total_us"])?);
    }
    ensure!(modes == BTreeSet::from(["native", "driver", "managed", "observe", "once"]));
    let mut medians = json!({});
    for row in series(&report["transfer"])? {
        let block = number(&row["block"])?;
        let mode = row["mode"].as_str().context("Missing arm")?;
        ensure!(matches!(block, 1 | 2) && modes.contains(mode) && mode != "managed");
        let offsets = series(&row["upload_offsets"])?;
        ensure!(offsets.len() == 2 && row["checked_matrices"] == 20);
        let counts = [number(&offsets[0])?, number(&offsets[1])?];
        ensure!(counts.iter().any(|&n| n > 0) == matches!(mode, "once" | "driver"));
        let mut times = series(&row["total_us"])?
            .iter()
            .map(number)
            .collect::<Result<Vec<_>>>()?;
        let skew = series(&row["launch_skew_us"])?;
        ensure!(times.len() == 5 && skew.len() == times.len());
        for (duration, gap) in times.iter().zip(skew) {
            ensure!(number(gap)? < *duration);
        }
        times.sort_unstable();
        let key = block.to_string();
        ensure!(medians[&key][mode].is_null());
        medians[&key][mode] = json!(times[2]);
    }
    for key in ["1", "2"] {
        ensure!(medians[key].as_object().is_some_and(|m| m.len() == 4));
    }
    Ok(medians)
}

// Separate sequential render trials of the same size. Each reply finished
// while Wan was still active, so total_us is the observed render completion.
// For overlapping renders use elapsed batch time instead of summing durations.
fn service_objectives(pairs: &[(&V, &V)]) -> Result<V> {
    score_at(pairs, "total_us")
}

fn score_at(pairs: &[(&V, &V)], completion: &str) -> Result<V> {
    ensure!(!pairs.is_empty());
    let mut render = [0u64; 2];
    let (mut starts, mut finishes, mut both) = (0usize, 0usize, 0usize);
    for &(direct, paced) in pairs {
        for (i, row) in [direct, paced].iter().enumerate() {
            ensure!(row["during"] == true);
            let elapsed = number(&row[completion])?;
            render[i] = render[i]
                .checked_add(elapsed)
                .context("Render time overflow")?;
        }
        let start = number(&paced["first_us"])? < number(&direct["first_us"])?;
        let finish = number(&paced["reply_us"])? < number(&direct["reply_us"])?;
        starts += usize::from(start);
        finishes += usize::from(finish);
        both += usize::from(start && finish);
    }
    Ok(json!({
        "pairs":pairs.len(),"earlier_first_token":starts,"earlier_complete_reply":finishes,
        "both_earlier":both,"direct_render_sum_us":render[0],"paced_render_sum_us":render[1],
        "background_faster":render[1]<render[0],
        "background_no_slower":render[1]<=render[0],
        "all_objectives_improved":both==pairs.len() && render[1]<render[0]
    }))
}

// Replay intervention and output evidence independently of the report.
// Block zero contains calibration and follow-up runs, never pooled with
// the three comparisons at matching sampler steps.
fn phases(report: &V) -> Result<V> {
    ensure!(report["steps"] == 24 && report["frames"] == 9 && report["reply_tokens"] == 128);
    ensure!(
        report["models"]["glimmer"]["context"] == 131072
            && report["models"]["qwen"]["context"] == 8192
    );
    for key in [
        "launcher_sha256",
        "main_sha256",
        "source_graph_sha256",
        "manifest_sha256",
        "packaged_worker",
        "worker_id",
        "rgb_sha256",
    ] {
        ensure!(hash(&report[key]));
    }
    let mut blocks = std::collections::BTreeMap::new();
    let modes = ["native", "priority", "driver"];
    for row in series(&report["trials"])? {
        let model = row["model"].as_str().context("Missing model")?;
        let mode = row["mode"].as_str().context("Missing arm")?;
        ensure!(matches!(model, "glimmer" | "qwen"));
        let reference = &report["models"][model]["reply_sha256"];
        ensure!(hash(reference) && row["reply"] == *reference && row["warmup"] == *reference);
        ensure!(
            row["events"] == 128
                && row["rgb"] == report["rgb_sha256"]
                && row["control_rgb"] == row["rgb"]
        );
        let first = number(&row["first_us"])?;
        let reply = number(&row["reply_us"])?;
        let ask = number(&row["ask_us"])?;
        ensure!(first > 0 && first <= reply && ask > 0 && number(&row["control_us"])? > 0);
        ensure!(
            number(&row["gap_us"])? <= reply
                && row["during"] == true
                && ask.checked_add(reply).context("Elapsed time overflow")?
                    < number(&row["total_us"])?
        );
        let block = number(&row["block"])?;
        let step = number(&row["step"])?;
        ensure!(block <= 5 && step == [6, 6, 12, 3, 6, 6][block as usize]);
        // The two repeat blocks compare a fresh packaged worker to direct launches.
        if block > 3 {
            ensure!(
                mode == "native"
                    || (mode == "driver" && row["library"] == report["packaged_worker"])
            );
        }
        if block != 0 {
            let prompt = number(&row["prompt_eval_us"])?;
            ensure!(prompt > 0 && prompt <= first);
            ensure!(modes.contains(&mode) && blocks.insert((model, mode, block), row).is_none());
        }
        let lib = row["library"].as_str().context("Missing library")?;
        let counters = row["counters"].as_array().context("Missing counters")?;
        if matches!(mode, "native" | "priority") {
            ensure!(lib == "native" && counters.is_empty());
            ensure!(
                row["foreground"]
                    == if mode == "priority" {
                        "above_normal"
                    } else {
                        "normal"
                    }
            );
            continue;
        }
        ensure!(
            hash(&row["library"]) && hash(&report["workers"][lib]) && row["foreground"] == "high"
        );
        if block >= 2 || row["library"] == report["packaged_worker"] {
            ensure!(report["workers"][lib] == report["worker_id"]);
        }
        if mode == "elastic" {
            ensure!(row["counters"] == json!([[], []]));
            continue;
        }
        let code = match mode {
            "observe" => 1,
            "once" => 2,
            "driver" => 3,
            "managed" => 4,
            _ => bail!("Unknown phase mode"),
        };
        ensure!(counters.len() == 2);
        for (index, c) in counters.iter().enumerate() {
            let values = series(c)?;
            ensure!(values.len() == 9 && values.iter().all(V::is_u64) && c[0] == code);
            let waits = number(&c[2])?;
            let delay = number(&c[3])?;
            ensure!(number(&c[7])? <= waits && waits <= number(&c[8])?);
            ensure!((delay > 0) == (waits > 0));
            if index == 0 || mode == "observe" {
                ensure!(waits == 0);
            }
            if index == 1 && block != 0 {
                ensure!(waits > 0);
            }
            if mode != "managed" {
                ensure!(c[5] == 0 && c[6] == 0);
            }
        }
    }
    let mut summary = json!({"transfer_median_us":phase_controls(report)?});
    let mut all_pairs = Vec::new();
    for model in ["glimmer", "qwen"] {
        for mode in modes {
            let rows = (1..=if mode == "priority" { 3 } else { 5 })
                .map(|b| {
                    blocks
                        .get(&(model, mode, b))
                        .context("Unpaired phase comparison")
                })
                .collect::<Result<Vec<_>>>()?;
            for metric in [
                "control_us",
                "prompt_eval_us",
                "first_us",
                "gap_us",
                "reply_us",
                "total_us",
            ] {
                let values = rows
                    .iter()
                    .map(|r| number(&r[metric]))
                    .collect::<Result<Vec<_>>>()?;
                let mut main = [values[0], values[1], values[2]];
                main.sort_unstable();
                summary[model][mode][metric] = json!(main[1]);
                if values.len() == 5 {
                    summary["repeats"][model][mode][metric] = json!(&values[3..]);
                    let mut all = values;
                    all.sort_unstable();
                    summary["all_five"][model][mode][metric] = json!(all[2]);
                }
            }
        }
        // All five arrivals were validated above. Pair by model and block,
        // never by independent medians of first token and completion.
        let pairs: Vec<_> = (1..=5)
            .map(|b| (blocks[&(model, "native", b)], blocks[&(model, "driver", b)]))
            .collect();
        summary["service_objectives"][model] = service_objectives(&pairs)?;
        all_pairs.extend(pairs);
    }
    summary["service_objectives"]["overall"] = service_objectives(&all_pairs)?;
    Ok(summary)
}

#[test]
fn aggregate_background_time_but_pair_interactive_endpoints() {
    let row = |first, reply, total| json!({"first_us":first,"reply_us":reply,"total_us":total,"during":true});
    let direct = row(10, 50, 100);
    let later_render = row(7, 45, 110);
    let earlier_render = row(8, 41, 85);
    let score =
        |second: &V| service_objectives(&[(&direct, &later_render), (&direct, second)]).unwrap();
    assert_eq!(score(&earlier_render)["all_objectives_improved"], true);
    assert_eq!(score(&row(7, 45, 90))["background_no_slower"], true);
    assert_eq!(score(&row(7, 45, 91))["background_no_slower"], false);
    assert_eq!(score(&row(11, 40, 85))["both_earlier"], 1);
    assert_eq!(score(&row(7, 51, 85))["both_earlier"], 1);
    assert_eq!(score(&row(7, 50, 85))["all_objectives_improved"], false);
}

#[test]
fn phase_replay_requires_matched_arrivals_outputs_and_intervention() {
    let raw: V = serde_json::from_str(include_str!(
        "../../../evidence/residency/windows-phases.json"
    ))
    .unwrap();
    let score = &phases(&raw).unwrap()["service_objectives"]["overall"];
    assert_eq!(score["both_earlier"], 4);
    assert_eq!(score["direct_render_sum_us"], 175736190);
    assert_eq!(score["paced_render_sum_us"], 178469270);
    let mut incomplete = raw.clone();
    incomplete["trials"]
        .as_array_mut()
        .unwrap()
        .retain(|r| r["block"] != 5);
    assert!(phases(&incomplete).is_err());
    for (key, bad) in [
        ("step", json!(3)),
        ("during", json!(false)),
        ("foreground", json!("normal")),
        ("rgb", json!("wrong")),
        ("events", json!(127)),
        ("block", json!(0)),
        ("prompt_eval_us", json!(0)),
        ("ask_us", json!(u64::MAX)),
        ("reply_us", json!(1)),
    ] {
        let mut report = raw.clone();
        report["trials"][0][key] = bad;
        assert!(phases(&report).is_err());
    }
    let mut report = raw;
    report["solo"][0]["waits"] = json!(1);
    assert!(phases(&report).is_err());
    report["solo"][0]["waits"] = json!(0);
    report["transfer"][0]["checked_matrices"] = json!(19);
    assert!(phases(&report).is_err());
    report["transfer"][0]["checked_matrices"] = json!(20);
    report["trials"][1]["counters"][1][2] = json!(0);
    assert!(phases(&report).is_err());
}

pub(super) fn verify() -> Result<V> {
    let reference = load("windows", "phases")?;
    let burst = load("windows", "burst")?;
    Ok(
        json!({"linux":replays("linux")?,"windows":replays("windows")?,
            "linux_pressure":linux_pressure::replay(&load("linux","pressure")?)?,
            "linux_recall":recall::replay(&load("linux","recall")?)?,
            "windows_interactive":interactive(&load("windows","elastic")?)?,
            "windows_phases":phases(&reference)?,
            "windows_burst":burst::replay(&burst, &reference)?,
            "windows_pressure":pressure::replay(&load("windows","pressure")?, &burst)?,
            "kernel_medians_us":kernels()?}),
    )
}
