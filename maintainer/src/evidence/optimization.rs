//! Recheck the *archived* single-engine studies. The loader has already
//! verified the historical SHA ledger. Validate comparable work separately.
use super::*;

fn series_file(stem: &str) -> Result<Vec<V>> {
    fs::read_to_string(format!("evidence/{stem}-4090.jsonl"))?
        .lines()
        .map(|l| Ok(serde_json::from_str(l)?))
        .collect()
}

fn prompts(rows: &[V], size: usize) -> Result<Vec<f64>> {
    let reference = series(&rows[0]["samples"])?;
    ensure!(reference.len() == size);
    rows.iter()
        .map(|row| {
            let replies = series(&row["samples"])?;
            ensure!(replies.len() == size && row["suite"] == rows[0]["suite"]);
            let mut total = 0.;
            for (a, b) in reference.iter().zip(replies) {
                for key in ["count", "prompt", "prompt_tokens", "digest"] {
                    ensure!(a[key] == b[key], "Non-equivalent {key}")
                }
                ensure!(hash(&b["prompt"]) && hash(&b["digest"]) && number(&b["count"])? > 0);
                total += b["total_ms"]
                    .as_f64()
                    .filter(|n| *n > 0.)
                    .context("Invalid time")?;
            }
            if !row["registration"].is_null() {
                let r = &row["registration"];
                ensure!(
                    r["bytes"] == 28852861568u64
                        && r["extent"] == 28852862976u64
                        && r["released"] == true
                );
            }
            Ok(total)
        })
        .collect()
}

fn placement() -> Result<Vec<[f64; 2]>> {
    let data = read(Path::new("evidence/inference-placement-4090.json"))?;
    let runs = &data["runs"];
    let mut sets = Vec::new();
    for (k, j) in [
        ("first7", "repeat-spread7"),
        ("fresh-first7", "repeat-fresh-spread7"),
    ] {
        let pair = [&runs[k], &runs[j]];
        ensure!(pair[0]["config"] == pair[1]["config"] && pair[0]["fresh"] == pair[1]["fresh"]);
        ensure!(
            pair[0]["cpu_affinity"] == json!([16, 17, 18, 19, 20, 21, 22, 23])
                && pair[1]["cpu_affinity"] == json!([16, 17, 20, 21, 24, 25, 28, 29])
        );
        let mut durations = [0.; 2];
        for (i, run) in pair.iter().enumerate() {
            let trials = series(&run["rows"])?;
            ensure!(
                run["workers"] == 7
                    && run["slots"] == "4096"
                    && trials.len() == 13
                    && trials[0]["case"] == "warm"
            );
            for (n, r) in trials.iter().enumerate().skip(1) {
                for key in ["case", "sha256", "prompt", "generated"] {
                    ensure!(r[key] == pair[0]["rows"][n][key])
                }
                ensure!(hash(&r["sha256"]));
                durations[i] += r["total_ms"]
                    .as_f64()
                    .filter(|x| *x > 0.)
                    .context("Bad time")?;
            }
        }
        sets.push(durations);
    }
    Ok(sets)
}

pub(super) fn replay() -> Result<V> {
    let fixed = series_file("auto-fixed")?;
    ensure!(fixed.len() == 6);
    for (i, r) in fixed.iter().enumerate() {
        ensure!(
            r["registration"].is_object() == matches!(i, 2 | 3)
                && (r["library"] == "native") == matches!(i, 0 | 5)
        );
    }
    let pressure = series_file("pressure")?;
    ensure!(pressure.len() == 10);
    for (a, b) in [(0, 2), (5, 6)] {
        ensure!(
            pressure[a]["cache_mib"] == pressure[b]["cache_mib"]
                && pressure[b]["library"] == "native"
        );
    }
    for (i, row) in pressure.iter().enumerate() {
        ensure!(row["background_mib"] == if i < 8 { 1024 } else { 0 });
    }
    let transfer = series_file("auto-routes")?;
    ensure!(transfer.len() == 8);
    for (r, mode) in transfer.iter().zip([
        "rank", "direct", "gather", "direct", "gather", "rank", "boundary", "direct",
    ]) {
        let c = &r["counters"];
        ensure!(r["mode"] == mode && r["registration"].is_object());
        if mode == "direct" {
            ensure!(c["device_bytes"] == 0 && c["fill_ms"] == 0)
        } else {
            ensure!(
                c["device_bytes"].as_u64().is_some_and(|n| n > 0)
                    && c["host_bytes"].as_u64().is_some_and(|n| n > 0)
                    && number(&c["fill_ms"])? > 0
            )
        }
    }
    let totals = prompts(&transfer[3..], 18)?;
    Ok(
        json!({"fixed_ms":prompts(&fixed,12)?, "placement_ms":placement()?,
        "pressure_ms":[prompts(&pressure[..4],6)?,prompts(&pressure[4..8],6)?,prompts(&pressure[8..],6)?],
        "route_ms":[prompts(&transfer[..3],6)?,totals],
        "boundary_fill_ms":transfer[6]["counters"]["fill_ms"]}),
    )
}

#[test]
fn changed_reply_or_unreleased_region_fails() {
    let mut rows = vec![
        json!({"samples":[{"prompt":"0".repeat(64),"digest":"1".repeat(64),"total_ms":1,"count":1,"prompt_tokens":16}]});
        2
    ];
    assert!(prompts(&rows, 1).is_ok());
    rows[1]["samples"][0]["count"] = json!(2);
    assert!(prompts(&rows, 1).is_err());
    rows[1] = rows[0].clone();
    rows[1]["registration"] =
        json!({"bytes":28852861568u64,"extent":28852862976u64,"released":false});
    assert!(prompts(&rows, 1).is_err());
}
