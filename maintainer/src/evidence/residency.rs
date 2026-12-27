//! Replay measured outcomes independently of what the launch tool reported.
//! Keep failed probes visible without letting them qualify a build.
use super::*;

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

fn matching(rows: &[V], reference: &V, modes: &[&str]) -> Result<()> {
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
pub(super) fn verify() -> Result<V> {
    Ok(
        json!({"linux":replays("linux")?,"windows":replays("windows")?,"kernel_medians_us":kernels()?}),
    )
}
