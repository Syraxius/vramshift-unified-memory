//! Compare all launches at the same arrival. The fixed-window pilot
//! is a separate arm. Never substitute its best run for a later trial.
use super::*;

fn validate(row: &V, report: &V, reference: &V, step: usize) -> Result<()> {
    let arm = row["arm"].as_str().context("Missing arm")?;
    let build = match arm {
        "native" | "driver" => {
            ensure!(row["mode"] == arm && row.get("pressure").is_none());
            if arm == "native" {
                ensure!(row.get("worker_id").is_none());
            }
            reference
        }
        "fixed" | "rolling" => {
            ensure!(row["mode"] == "pressure");
            let probes = series(&row["pressure"])?;
            ensure!(probes.len() == 2 && probes[0] == json!([0, 0, 0, 0]));
            let background = series(&probes[1])?
                .iter()
                .map(number)
                .collect::<Result<Vec<_>>>()?;
            let [drains, pending, waits, time] = background.as_slice() else {
                bail!("Missing stream probes")
            };
            ensure!(*drains > 0 && *waits > 0 && waits <= pending && *time > 0);
            &report[arm]
        }
        _ => bail!("Unknown pressure comparison"),
    };
    if arm != "native" {
        ensure!(hash(&build["worker_id"]) && row["worker_id"] == build["worker_id"]);
    }
    burst::check_sample(row, reference, &build["dll"], step)
}

fn compare(pairs: &[(&V, &V)]) -> Result<V> {
    let score = service_objectives(pairs)?;
    let mut control = [0u64; 2];
    let mut success = [0u64; 2];
    for &(a, b) in pairs {
        for (i, trial) in [a, b].iter().enumerate() {
            control[i] += number(&trial["control_us"])?;
            success[i] += number(&trial["success_us"])?;
        }
    }
    // The first arm can also be another scheduling policy.
    Ok(json!({
        "pairs":pairs.len(), "earlier_first_token":score["earlier_first_token"],
        "earlier_complete_reply":score["earlier_complete_reply"],
        "both_earlier":score["both_earlier"], "all_objectives_improved":score["all_objectives_improved"],
        "render_us":[score["direct_render_sum_us"],score["paced_render_sum_us"]],
        "success_us":success,"control_us":control
    }))
}

pub(super) fn replay(report: &V, reference: &V) -> Result<V> {
    ensure!(report["base"] == "6be6e86cc3661898cefe7514052f4d78c04d2fc4");
    for key in ["os", "build", "gpu", "driver"] {
        ensure!(report[key] == reference[key]);
    }
    ensure!(report["reference"] == "windows-burst.json" && report["windows_memory"] == "driver");
    ensure!(
        report["policy"]
            == json!({"activity_us":100000,"samples":7,"wait_us":2800,
        "tick_us":170,"turn_us":4000,"refill":109,"unit":125,"capacity_us":446464,"quiet_us":12000})
    );
    for k in ["dll", "worker_id"] {
        let mut ids = BTreeSet::new();
        for build in [reference, &report["fixed"], &report["rolling"]] {
            ensure!(hash(&build[k]) && ids.insert(build[k].as_str()));
        }
    }
    let mut runs = std::collections::BTreeMap::new();
    for trial in series(&report["trials"])? {
        let model = trial["model"].as_str().context("Missing model")?;
        let arm = trial["arm"].as_str().context("Missing arm")?;
        let step = number(&trial["step"])? as usize;
        ensure!(trial["monitored"] == (model == "glimmer" && step == 12));
        validate(trial, report, reference, step)?;
        ensure!(
            runs.insert((model, step, arm), trial).is_none(),
            "Duplicate measurement"
        );
    }
    ensure!(runs.len() == 21);
    let mut results = json!({});
    for (model, steps) in [("glimmer", &[6, 3, 12, 9][..]), ("qwen", &[6, 12][..])] {
        for arm in ["native", "driver", "fixed"] {
            if model == "qwen" && arm == "fixed" {
                continue;
            }
            let mut pairs = Vec::new();
            for &step in steps {
                if arm == "fixed" && step == 9 {
                    continue;
                }
                let get = |mode| {
                    runs.get(&(model, step, mode))
                        .copied()
                        .context("Incomplete comparison")
                };
                pairs.push((get(arm)?, get("rolling")?));
            }
            results[model][arm] = compare(&pairs)?;
        }
    }
    Ok(results)
}

#[test]
fn pressure_replay_requires_controls_and_verified_throttling() {
    let recorded: V = serde_json::from_str(include_str!(
        "../../../../evidence/residency/windows-pressure.json"
    ))
    .unwrap();
    let reference: V = serde_json::from_str(include_str!(
        "../../../../evidence/residency/windows-burst.json"
    ))
    .unwrap();
    let score = replay(&recorded, &reference).unwrap();
    assert_eq!(
        score["glimmer"]["native"]["render_us"],
        json!([97295690, 84714830])
    );
    assert_eq!(score["glimmer"]["driver"]["both_earlier"], 4);
    assert_eq!(score["glimmer"]["fixed"]["pairs"], 3);
    assert_eq!(score["qwen"]["native"]["pairs"], 2);
    let mut incomplete = recorded.clone();
    incomplete["trials"].as_array_mut().unwrap().pop();
    assert!(replay(&incomplete, &reference).is_err());
    let mut duplicate = recorded.clone();
    duplicate["trials"][1] = recorded["trials"][0].clone();
    assert!(replay(&duplicate, &reference).is_err());
    for (arm, key, bad) in [
        ("native", "worker_id", reference["worker_id"].clone()),
        ("driver", "step", json!(0)),
        ("driver", "warmup", json!("other")),
        ("fixed", "arm", json!("rolling")),
        ("fixed", "mode", json!("driver")),
        ("rolling", "worker_id", reference["worker_id"].clone()),
        ("rolling", "control_rgb", json!("other")),
        (
            "rolling",
            "pressure",
            json!([[1, 1, 1, 100], [1, 2, 2, 100]]),
        ),
        ("rolling", "pressure", json!([[0, 0, 0, 0], [1, 1, 2, 100]])),
        ("rolling", "pressure", json!([[0, 0, 0, 0], [1, 1, 0, 0]])),
    ] {
        let mut bad_report = recorded.clone();
        let row = bad_report["trials"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|r| r["arm"] == arm)
            .unwrap();
        row[key] = bad;
        assert!(replay(&bad_report, &reference).is_err(), "{arm} {key}");
    }
}
