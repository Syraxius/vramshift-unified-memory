//! Check the downloaded kits separately from the earlier source experiments.
//! Reject missing controls or unequal workloads before calculating a median.
use super::*;
mod overlap;
mod servers;
#[cfg(test)]
mod tests;

const REV: &str = "154cbd1a5e7ac91eb01d0042126b63c1f0c1ed3a";
const LINUX: &str = "75714b02b3bd05d67da164000493af08b706d223eba645e02ab08799ee227449";
const WINDOWS: &str = "6de5e970a5f8b5aba05ba853f3306794aac5b33915af5acea5982ce22e619a91";

fn load(name: &str) -> Result<V> {
    read(&Path::new("evidence/alpha2").join(format!("{name}.json")))
}

fn check_steps(trace: &V, last: u64, trigger: u64, end: u64) -> Result<u64> {
    // ComfyUI can coalesce progress notifications. Require the actual trigger
    // in the measured stream and the final step in both streams.
    let mut previous = (0, 0);
    let mut arrival = None;
    for item in series(trace)? {
        ensure!(series(item)?.len() == 2);
        let step = number(&item[0])?;
        let at = number(&item[1])?;
        ensure!(step > previous.0 && at > previous.1 && at < end);
        if step == trigger {
            arrival = Some(at);
        }
        previous = (step, at);
    }
    ensure!(previous.0 == last);
    if trigger == 0 {
        return Ok(0);
    }
    arrival.context("Missing question trigger")
}

fn timing(m: &V, step: u64, full: bool) -> Result<(u64, u64)> {
    let end = number(&m["total_us"])?;
    let sent = number(&m["sent_us"])?;
    let last = if full { 20 } else { 24 };
    ensure!(m["trigger_step"] == step && sent < end);
    ensure!(number(&m["history_us"])? >= end);
    check_steps(
        &m["control_progress_us"],
        last,
        0,
        number(&m["control_us"])?,
    )?;
    ensure!(check_steps(&m["progress_us"], last, step, end)? <= sent);
    let frames = series(&m["frames"])?;
    ensure!(frames.len() == if full { 33 } else { 9 } && frames.iter().all(hash));
    let mut first = 0;
    let mut done = 0;
    for r in series(&m["replies"])? {
        let start = number(&r["first_us"])?;
        let finish = number(&r["done_us"])?;
        ensure!(start > 0 && start <= finish);
        first = first.max(start);
        done = done.max(finish);
    }
    ensure!(m["replied_during_render"] == (sent + done < end));
    Ok((first, done))
}

fn pressure_waits(steps: &[V]) -> Result<(u64, u64)> {
    ensure!(steps.len() == 2);
    for step in steps {
        ensure!(series(step)?.len() == 2);
        for app in series(step)? {
            ensure!(
                app["turns"] == 0
                    && app["memory_owner"] == "driver"
                    && app["scheduling"]["mode"] == "pressure"
            );
        }
    }
    let waits = |i: usize| number(&steps[i][1]["scheduling"]["pressure"]["waits"]);
    Ok((waits(0)?, waits(1)?))
}

fn check_mode(row: &V, arm: &str, uvm: bool) -> Result<()> {
    let steps = series(&row["steps"])?;
    ensure!(steps.len() == 2 && row["llm_uvm_requested"] == uvm);
    ensure!(row["recall_requested"] == (arm == "prefetch"));
    let enabled = arm != "direct";
    ensure!(row["interactive_priority"] == (enabled && row["slots"] == "1"));
    if !enabled {
        ensure!(row["mode"] == "native" && steps.iter().all(|s| s == &json!([])));
        return Ok(());
    }
    if arm == "automatic" {
        for step in steps {
            ensure!(series(step)?.len() == 2);
        }
        ensure!(row["mode"] == "current");
        for app in 0..2 {
            ensure!(number(&steps[1][app]["turns"])? > number(&steps[0][app]["turns"])?);
        }
        return Ok(());
    }
    ensure!(matches!(arm, "paced" | "prefetch") && row["mode"] == "pressure");
    let (before, after) = pressure_waits(steps)?;
    ensure!(after > before, "No pacing during measured run");
    if uvm {
        ensure!(number(&steps[1][0]["scheduling"]["managed_allocations"])? > 0);
    }
    if arm == "prefetch" {
        let hints = |i: usize| number(&steps[i][0]["scheduling"]["recall"]["requests"]);
        ensure!(hints(1)? > hints(0)?);
    }
    Ok(())
}

// Aborted trials have no measured completion time. Preserve these log
// summaries separately from the client JSON used for paired comparisons.
fn review(v: &V) -> Result<V> {
    ensure!(v["schema"] == 1 && v["revision"] == REV && v["manifest_sha256"] == WINDOWS);
    ensure!(v["diagnostic_only"] == true && v["input_sha256"] == crate::compare::wan::INPUT);
    let logs = series(&v["log_summaries"])?;
    ensure!(logs.len() == 4 && logs.iter().all(|r| r.get("total_us").is_none()));
    ensure!(logs[0]["mode"] == "pressure" && logs[0]["result"] == "read_timeout");
    ensure!(logs[1]["mode"] == "current" && logs[1]["result"] == "decoded_frames_changed");
    for (row, mode) in logs[2..].iter().zip(["native", "current"]) {
        let step = number(&row["last_step"])?;
        ensure!(row["mode"] == mode && row["result"] == "render_timeout" && row["limit_s"] == 600);
        ensure!(
            number(&row["control_us"])? > 0 && step < 20 && row["question_sent"] == (step >= 6)
        );
    }
    let mut summary = json!({"diagnostic_only":true,"comparison_available":false,"incomplete_or_changed":logs.len()});
    let run = &v["reserve_test"];
    ensure!(run["revision"] == REV && run["manifest"] == WINDOWS && run["context"] == "131072");
    ensure!(
        run["input_sha256"] == crate::compare::wan::INPUT
            && run["static_vram"] == true
            && run["slots"] == "1"
    );
    check_mode(run, "automatic", false)?;
    let m = &run["measurement"];
    timing(m, 6, true)?;
    ensure!(m["reserve_gib"] == "8.5" && hash(&m["probe_sha256"]));
    let frames = series(&m["frames"])?;
    let control = series(&m["control_frames"])?;
    ensure!(
        control.len() == 33 && control.iter().all(hash) && m["frames_match"] == (frames == control)
    );
    let warm = &run["warmup"][0];
    let reply = &m["replies"][0];
    let mut matched = frames == control;
    for key in ["sha256", "tokens_sha256"] {
        ensure!(hash(&reply[key]) && hash(&warm[key]));
        matched &= reply[key] == warm[key];
    }
    ensure!(
        run["matched"] == matched
            && warm["prompt_tokens"] == 7223
            && reply["prompt_tokens"] == 7223
    );
    let matching_frames = frames.iter().zip(control).filter(|(a, b)| a == b).count();
    ensure!(matching_frames == 0 && !matched && m["replied_during_render"] == true);
    ensure!(warm["sha256"] == reply["sha256"] && warm["tokens_sha256"] == reply["tokens_sha256"]);
    summary["reserve_test"] = json!({"matching_frames":matching_frames,"matched":matched});
    Ok(summary)
}

fn median(mut values: Vec<u64>) -> f64 {
    values.sort_unstable();
    let n = values.len();
    (values[(n - 1) / 2] + values[n / 2]) as f64 / 2.
}

struct Study<'a> {
    name: &'a str,
    manifest: &'a str,
    context: &'a str,
    prompt: u64,
    steps: &'a [u64],
    arms: &'a [&'a str],
}

impl Study<'_> {
    fn replay(&self, samples: &V) -> Result<V> {
        let reference = &samples[self.arms[0]][0];
        let mut summary = json!({});
        ensure!(samples
            .as_object()
            .is_some_and(|m| m.len() == self.arms.len()));
        for &arm in self.arms {
            let rows = series(&samples[arm])?;
            let uvm = self.manifest == LINUX && self.context == "32768" && arm != "automatic";
            let mode = match arm {
                "direct" => "native",
                "automatic" => "current",
                _ => "pressure",
            };
            let steps = if arm == "automatic" {
                &[6][..]
            } else {
                self.steps
            };
            ensure!(rows.len() == steps.len());
            residency::matching(rows, reference, &vec![mode; steps.len()])?;
            let mut late_steps = vec![];
            let mut earlier_answers = 0;
            let mut earlier_videos = 0;
            let (mut starts, mut replies, mut total, mut history) = (vec![], vec![], 0, 0);
            for (i, (row, &step)) in rows.iter().zip(steps).enumerate() {
                ensure!(row["revision"] == REV && row["manifest"] == self.manifest);
                ensure!(
                    row["schema"] == 1
                        && row["workload"] == "render"
                        && row["context"] == self.context
                        && row["slots"] == "1"
                );
                ensure!(row["static_vram"] == false && row["code_review"] == (self.prompt > 1000));
                ensure!(row["matched"] == true && hash(&row["input_sha256"]));
                for name in ["main", "gguf", "launcher", "graph"] {
                    ensure!(hash(&row["inputs"][name]));
                }
                check_mode(row, arm, uvm)?;
                let m = &row["measurement"];
                let (first, done) = timing(m, step, false)?;
                ensure!(series(&m["replies"])?.len() == 1);
                let reply = &m["replies"][0];
                if matches!(arm, "paced" | "prefetch") {
                    let direct = &samples["direct"][i]["measurement"];
                    ensure!(m["trigger_step"] == direct["trigger_step"]);
                    earlier_answers +=
                        usize::from(done < number(&direct["replies"][0]["done_us"])?);
                    earlier_videos +=
                        usize::from(number(&m["total_us"])? < number(&direct["total_us"])?);
                }
                ensure!(
                    row["warmup"][0]["prompt_tokens"] == self.prompt
                        && reply["prompt_tokens"] == self.prompt
                );
                if m["replied_during_render"] == false {
                    late_steps.push(step);
                }
                starts.push(first);
                replies.push(done);
                total += number(&m["total_us"])?;
                history += number(&m["history_us"])?;
            }
            let expected_late = if self.name == "linux-32k-review" && arm == "direct" {
                &[12u64][..]
            } else {
                &[]
            };
            ensure!(late_steps == expected_late);
            summary[arm] = json!({
               "runs":rows.len(), "replied_during_render":rows.len()-late_steps.len(),
               "median_first_us":median(starts), "median_reply_us":median(replies),
               "video_sum_us":total, "history_sum_us":history
            });
            if matches!(arm, "paced" | "prefetch") {
                summary[arm]["earlier_replies_vs_direct"] = json!(earlier_answers);
                summary[arm]["earlier_videos_vs_direct"] = json!(earlier_videos);
            }
        }
        Ok(summary)
    }
}

pub(super) fn verify() -> Result<V> {
    let mut out = json!({});
    for (name, manifest, context) in [
        ("linux-pair", LINUX, 24576),
        ("windows-pair", WINDOWS, 98304),
    ] {
        let kit = json!({"revision":REV,"manifest_sha256":manifest});
        live::pair(&load(name)?, &kit, context)?;
        out[name] = json!({"verified_replies":6});
    }
    out["linux-capacity"] = servers::capacity(&load("linux-capacity")?)?;
    out["linux-resident"] = servers::warm_batch(
        &load("linux-resident")?,
        LINUX,
        "8192",
        Some("512"),
        &["native", "managed", "managed", "native"],
    )?;
    out["windows-solo"] = servers::warm_batch(
        &load("windows-solo")?,
        WINDOWS,
        "8192",
        None,
        &["native", "current", "current", "native"],
    )?;
    out["windows-batch"] = servers::warm_batch(
        &load("windows-batch")?,
        WINDOWS,
        "81920",
        Some("8192"),
        &[
            "native", "current", "managed", "managed", "current", "native", "managed", "native",
            "native", "managed",
        ],
    )?;
    out["windows-overlap"] = overlap::replay(&load("windows-overlap")?)?;
    out["windows-480p"] = review(&load("windows-480p")?)?;
    out["linux-four-clients"] = servers::four_clients(&load("linux-four-clients")?)?;
    let modes = &["direct", "paced", "automatic"];
    for s in [
        Study {
            name: "linux-short",
            manifest: LINUX,
            context: "2048",
            prompt: 96,
            steps: &[6; 4],
            arms: modes,
        },
        Study {
            name: "linux-32k-regular",
            manifest: LINUX,
            context: "32768",
            prompt: 96,
            steps: &[3, 6, 12],
            arms: &["direct", "paced", "prefetch"],
        },
        Study {
            name: "linux-32k-review",
            manifest: LINUX,
            context: "32768",
            prompt: 7577,
            steps: &[3, 6, 12],
            arms: &["direct", "paced", "prefetch", "automatic"],
        },
        Study {
            name: "windows-glimmer",
            manifest: WINDOWS,
            context: "131072",
            prompt: 97,
            steps: &[3, 6, 9, 12],
            arms: modes,
        },
        Study {
            name: "windows-qwen",
            manifest: WINDOWS,
            context: "8192",
            prompt: 96,
            steps: &[6, 12],
            arms: &["direct", "paced"],
        },
    ] {
        out[s.name] = s
            .replay(&load(s.name)?)
            .with_context(|| format!("Invalid {} benchmark", s.name))?;
    }
    Ok(out)
}
