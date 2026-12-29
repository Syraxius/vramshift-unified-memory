//! The unit is one image and its independent answer. Either can finish last.
use super::*;
use crate::compare::overlap::{GRAPH, MODELS, TASKS};

fn elapsed(row: &V, concurrent: bool) -> Result<u64> {
    let image = number(&row["image_us"])?;
    let sent = number(&row["sent_us"])?;
    let reply = number(&row["reply"]["done_us"])?;
    let trace = &row["progress_us"];
    ensure!(series(trace)?.len() == 8);
    let first = check_steps(trace, 8, 1, image)?;
    ensure!(row["overlap"] == concurrent && reply > 0 && sent > 0);
    ensure!(if concurrent {
        sent < first
    } else {
        sent >= image
    });
    Ok(image.max(sent + reply))
}

pub(super) fn replay(data: &V) -> Result<V> {
    let mut out = json!({});
    let inputs = &data["direct"]["inputs"];
    ensure!(
        inputs["graph"] == digest(GRAPH.as_bytes())
            && inputs["models"] == digest(MODELS.as_bytes())
    );
    for key in ["main", "gguf", "launcher"] {
        ensure!(hash(&inputs[key]));
    }
    for (arm, mode) in [
        ("direct", "native"),
        ("paced", "pressure"),
        ("managed", "managed"),
        ("equal", "pressure"),
    ] {
        let launch = &data[arm];
        ensure!(launch["manifest"] == WINDOWS && launch["revision"] == REV);
        ensure!(launch["mode"] == mode && &launch["inputs"] == inputs);
        let steps = series(&launch["steps"])?;
        ensure!(steps.len() == 2);
        match arm {
            "direct" => ensure!(steps.iter().all(|s| s == &json!([]))),
            "managed" => {
                for step in steps {
                    let apps = series(step)?;
                    ensure!(apps.len() == 2);
                    for app in apps {
                        ensure!(
                            app["scheduling"]["mode"] == "managed"
                                && app["admission"]["policy"] == "elastic"
                                && number(&app["turns"])? > 0
                        );
                    }
                }
            }
            "equal" => {
                ensure!(launch["schedule"] == "pressure-equal");
                ensure!(pressure_waits(steps)? == (0, 0));
            }
            "paced" => {
                let (before, after) = pressure_waits(steps)?;
                ensure!(after > before);
            }
            _ => bail!("Unknown schedule"),
        }
        let runs = series(&launch["runs"])?;
        ensure!(runs.len() == 16);
        let mut times = [[0; 2]; 8];
        let mut totals = [0; 2];
        let mut during = 0;
        let mut replies = Vec::new();
        for (i, row) in runs.iter().enumerate() {
            // Serial then concurrent for suite one, reverse for suite two.
            let j = i / 8 * 4 + i % 4;
            let concurrent = (4..12).contains(&i);
            let reference = &data["direct"]["runs"][if j < 4 { j } else { j + 8 }];
            ensure!(row["seed"] == 710 + (j / 4) * 10 + j % 4);
            ensure!(row["prompt_sha256"] == digest(TASKS[j].as_bytes()));
            ensure!(row["reply"]["tokens"] == 64);
            for key in ["/pixels_sha256", "/reply/text_sha256", "/reply/ids_sha256"] {
                let observed = row.pointer(key).context("Missing output")?;
                ensure!(
                    hash(observed) && Some(observed) == reference.pointer(key),
                    "Output difference in {arm} at index {i} ({key})"
                );
            }
            let us = elapsed(row, concurrent)?;
            if concurrent {
                let sent = number(&row["sent_us"])?;
                let duration = number(&row["reply"]["done_us"])?;
                replies.push(duration);
                if series(&row["progress_us"])?.iter().any(|p| {
                    p[1].as_u64()
                        .is_some_and(|at| sent < at && at < sent + duration)
                }) {
                    during += 1;
                }
            }
            times[j][concurrent as usize] = us;
            totals[concurrent as usize] += us;
        }
        out[arm] = json!({"serial_us":totals[0],"overlap_us":totals[1],
            "faster_pairs":times.iter().filter(|p| p[1]<p[0]).count(),
            "median_serial_us":median(times.iter().map(|p| p[0]).collect()),
            "median_overlap_us":median(times.iter().map(|p| p[1]).collect()),
            "median_reply_during_overlap_us":median(replies),
            "pairs_with_sampling_progress_during_reply":during,
            "percent_saved":100. * (1. - totals[1] as f64 / totals[0] as f64)});
    }
    Ok(out)
}
