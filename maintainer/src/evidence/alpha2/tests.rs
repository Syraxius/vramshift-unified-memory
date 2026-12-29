use super::servers::{capacity, four_clients};
use super::*;

#[test]
fn reject_unpaired_policy_changes_and_incomplete_runs() -> Result<()> {
    let data: V =
        serde_json::from_str(include_str!("../../../../evidence/alpha2/linux-short.json"))?;
    let s = Study {
        name: "linux-short",
        manifest: LINUX,
        context: "2048",
        prompt: 96,
        steps: &[6; 4],
        arms: &["direct", "paced", "automatic"],
    };
    s.replay(&data)?;
    for path in [
        "/direct/0/input_sha256",
        "/paced/0/measurement/trigger_step",
        "/paced/1/measurement/frames/1",
        "/paced/1/measurement/replies/0/sha256",
        "/paced/2/measurement/sent_us",
        "/automatic/0/steps/1/1/turns",
        "/direct/2/measurement/replied_during_render",
    ] {
        let mut damaged = data.clone();
        *damaged.pointer_mut(path).context("Missing test field")? = V::Null;
        assert!(s.replay(&damaged).is_err(), "{path}");
    }
    Ok(())
}

#[test]
fn overlap_replay_requires_both_outputs_and_a_real_sequential_control() -> Result<()> {
    let original: V = serde_json::from_str(include_str!(
        "../../../../evidence/alpha2/windows-overlap.json"
    ))?;
    let report = overlap::replay(&original)?;
    let result = &report["equal"];
    assert_eq!(result["faster_pairs"], 8);
    assert_eq!(result["pairs_with_sampling_progress_during_reply"], 8);
    let readme = include_str!("../../../../README.md");
    let seconds = |arm: &str, key: &str| report[arm][key].as_f64().unwrap() / 1e6;
    for arm in ["direct", "equal"] {
        for key in ["serial_us", "overlap_us"] {
            let duration = format!("{:.2} s", seconds(arm, key));
            assert!(
                readme.contains(&duration),
                "Stale image comparison, expected {duration}"
            );
        }
    }
    let saved = result["percent_saved"].as_f64().unwrap();
    assert!(readme.contains(&format!("{saved:.1}% less time")));
    for path in [
        "/direct/runs/0/sent_us",
        "/paced/runs/5/progress_us/4",
        "/paced/runs/8/reply/ids_sha256",
        "/direct/runs/10/pixels_sha256",
        "/direct/runs/1/prompt_sha256",
        "/paced/runs/9/reply/done_us",
        "/paced/runs/6/overlap",
        "/paced/runs/12/seed",
    ] {
        let mut altered = original.clone();
        *altered.pointer_mut(path).context("Missing field")? = V::Null;
        assert!(overlap::replay(&altered).is_err(), "{path}");
    }
    let mut early = original.clone();
    early["direct"]["runs"][0]["sent_us"] = json!(1);
    assert!(overlap::replay(&early).is_err());
    let mut late = original;
    late["direct"]["runs"][4]["reply"]["done_us"] = json!(100_000_000);
    assert!(
        overlap::replay(&late)?["direct"]["overlap_us"]
            .as_u64()
            .unwrap()
            > 100_000_000
    );
    Ok(())
}

#[test]
fn release_charts_match_the_recorded_pairs() -> Result<()> {
    for (name, manifest, context, prompt, steps, places) in [
        ("linux-short", LINUX, "2048", 96, [6, 6, 6, 6], 3),
        ("windows-glimmer", WINDOWS, "131072", 97, [3, 6, 9, 12], 2),
    ] {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../evidence/alpha2")
            .join(format!("{name}.json"));
        let study = Study {
            name,
            manifest,
            context,
            prompt,
            steps: &steps,
            arms: &["direct", "paced", "automatic"],
        };
        let results = study.replay(&read(&path)?)?;
        let seconds = |arm: &str, key: &str| results[arm][key].as_f64().unwrap() / 1e6;
        let direct = seconds("direct", "median_reply_us");
        let paced = seconds("paced", "median_reply_us");
        let pct = (1. - paced / direct) * 100.;
        assert_eq!(results["paced"]["earlier_replies_vs_direct"], 4);
        for svg in [
            include_str!("../../../../docs/media/alpha2-replies.svg"),
            include_str!("../../../../docs/media/alpha2-replies-compact.svg"),
        ] {
            for label in [
                format!("{direct:.places$} s"),
                format!("{paced:.places$} s"),
                format!("{pct:.0}% less time"),
                format!(
                    "{:.2} s  →  {:.2} s",
                    seconds("direct", "video_sum_us"),
                    seconds("paced", "video_sum_us")
                ),
            ] {
                assert!(
                    svg.contains(&label),
                    "Stale {name} figure, expected {label}"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn require_all_capacity_launches_and_distinguish_unmatched_batches() -> Result<()> {
    let mut v: V = serde_json::from_str(include_str!(
        "../../../../evidence/alpha2/linux-capacity.json"
    ))?;
    assert_eq!(capacity(&v)?["returns"], 9);
    v["launches"][2]["automatic"][6]["apps"][0]["turns"] = json!(3);
    assert!(capacity(&v).is_err());
    let mut fan: V = serde_json::from_str(include_str!(
        "../../../../evidence/alpha2/linux-four-clients.json"
    ))?;
    assert_eq!(four_clients(&fan)?["diagnostic_only"], true);
    fan["automatic"][0]["matched"] = json!(true);
    assert!(four_clients(&fan).is_err());
    Ok(())
}
