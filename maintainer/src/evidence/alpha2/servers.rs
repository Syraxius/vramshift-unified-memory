//! Alternating model servers, warm concurrent batches and failed controls.
use super::*;

pub(super) fn capacity(v: &V) -> Result<V> {
    let launches = series(&v["launches"])?;
    let auto_fit = series(&v["direct_auto_fit"])?;
    ensure!(v["revision"] == REV && v["manifest_sha256"] == LINUX);
    ensure!(v["model_bytes"] == json!([34384265959_u64, 2497280256_u64]));
    ensure!(launches.len() == 3 && auto_fit.len() == 7);
    let mut returns = vec![];
    let names = ["basalt", "llama-server"];
    for launch in launches {
        let direct = &launch["direct"];
        let rows = series(&launch["automatic"])?;
        ensure!(rows.len() == 7 && launch["stable_workers"] == 2);
        ensure!(
            direct["llama_server"]
                == json!({"operation":"cudaMalloc","failure":"out of memory","bytes":2491323904_u64})
        );
        ensure!(direct["basalt"]["reply_sha256"] == rows[0]["reply_sha256"]);
        for (i, r) in rows.iter().enumerate() {
            let active = i % 2;
            for response in [r, &auto_fit[i]] {
                ensure!(response["model"] == names[active] && response["tokens"] == [3, 6][active]);
                ensure!(
                    hash(&response["reply_sha256"])
                        && response["reply_sha256"] == auto_fit[active]["reply_sha256"]
                );
                ensure!(number(&response["time_us"])? > 0);
            }
            if i > 0 && active == 0 {
                returns.push(number(&r["time_us"])?);
            }
            let apps = series(&r["apps"])?;
            ensure!(apps.len() == if i == 0 { 1 } else { 2 });
            for (j, a) in apps.iter().enumerate() {
                ensure!(a["name"] == names[j] && a["priority"] == ["normal", "high"][j]);
                ensure!(a["state"] == if j == active { "active" } else { "parked" });
                ensure!(a["turns"] == (i + 2 - j) / 2);
            }
        }
    }
    Ok(
        json!({"returns":returns.len(), "median_return_us":median(returns), "model_bytes":36881546215_u64}),
    )
}

// This control failed exact equality. Keep it separate from the timings,
// even when the direct LLM produces the same variation on its own.
pub(super) fn four_clients(v: &V) -> Result<V> {
    let failures = series(&v["direct_render"])?;
    ensure!(
        failures.len() == 3
            && failures.iter().all(|f| f["stage"] == "control"
                && f["node"] == 5
                && f["exception"] == "RuntimeError")
    );
    ensure!(failures[2]["details"] == "VRAM grow failed: 2100297728 bytes");
    let batches = series(&v["direct_llm_only"])?;
    ensure!(
        batches.len() == 4
            && batches.iter().all(|b| b
                .as_array()
                .is_some_and(|a| a.len() == 4 && a.iter().all(hash)))
    );
    let runs = series(&v["automatic"])?;
    ensure!(runs.len() == 2);
    for row in runs {
        ensure!(
            row["revision"] == REV
                && row["manifest"] == LINUX
                && row["context"] == "32768"
                && row["slots"] == "4"
        );
        check_mode(row, "automatic", false)?;
        let m = &row["measurement"];
        timing(m, 6, false)?;
        ensure!(m["replied_during_render"] == true);
        ensure!(m["frames"] == runs[0]["measurement"]["frames"]);
        ensure!(
            row["matched"] == false
                && series(&row["warmup"])?.len() == 4
                && series(&m["replies"])?.len() == 4
        );
        for (a, b) in series(&m["replies"])?.iter().zip(series(&batches[0])?) {
            ensure!(a["sha256"] == *b);
        }
        ensure!((0..4).any(|i: usize| row["warmup"][i]["sha256"] != m["replies"][i]["sha256"]));
    }
    let count = batches.iter().filter(|b| **b == batches[0]).count();
    ensure!(count == 3);
    Ok(json!({"diagnostic_only":true,"exact_warmup_matches":0,"matching_direct_batches":count}))
}

// Check the warm request and preparation clocks independently. The first
// and last launches bracket the sharing modes with direct controls.
pub(super) fn warm_batch(
    v: &V,
    manifest: &str,
    context: &str,
    second: Option<&str>,
    order: &[&str],
) -> Result<V> {
    let rows = series(v)?;
    residency::matching(rows, &rows[0], order)?;
    let count = if second.is_some() { 2 } else { 1 };
    let mut batches = std::collections::BTreeMap::<&str, Vec<(u64, u64)>>::new();
    for (row, &mode) in rows.iter().zip(order) {
        ensure!(
            row["manifest"] == manifest
                && row["revision"] == REV
                && row["context"] == context
                && row["second_context"] == json!(second)
                && row["slots"] == "1"
                && row["matched"] == true
                && row["workload"] == if count == 2 { "pair" } else { "solo" }
        );
        ensure!(
            hash(&row["inputs"]["gguf"])
                && hash(&row["inputs"]["launcher"])
                && hash(&row["input_sha256"])
        );
        let m = &row["measurement"];
        let replies = series(&m["replies"])?;
        ensure!(replies.len() == count);
        let elapsed = number(&m["total_us"])?;
        for r in replies {
            let start = number(&r["first_us"])?;
            let end = number(&r["done_us"])?;
            ensure!(start > 0 && start <= end && end <= elapsed);
        }
        let steps = series(&row["steps"])?;
        ensure!(steps.len() == 2);
        for (phase, observation) in steps.iter().enumerate() {
            if mode == "native" {
                ensure!(*observation == json!([]));
                continue;
            }
            let workers = series(observation)?;
            ensure!(workers.len() == count);
            for (i, app) in workers.iter().enumerate() {
                ensure!(
                    number(&app["turns"])? > 0
                        && matches!(app["state"].as_str(), Some("active" | "parked"))
                );
                if mode == "managed" {
                    ensure!(
                        app["scheduling"]["mode"] == "managed"
                            && app["admission"]["policy"] == "elastic"
                    );
                } else {
                    ensure!(
                        mode == "current"
                            && app["scheduling"].is_null()
                            && app["admission"]["policy"] == "fixed"
                    );
                }
                if count == 1 {
                    ensure!(app["turns"] == 1 && app["state"] == "active");
                } else if manifest == LINUX {
                    ensure!(app["turns"] == 3 && app["state"] == "active");
                } else {
                    // On Windows the smaller server completed first. The
                    // larger server took one new turn to complete its reply.
                    let first = &replies[1];
                    ensure!(number(&first["done_us"])? < number(&replies[0]["first_us"])?);
                    ensure!(app["turns"] == if i == 0 { 3 + phase } else { 3 });
                    ensure!(app["state"] == if i == phase { "parked" } else { "active" });
                }
            }
        }
        let preparation = number(&row["setup_us"])?;
        ensure!(preparation > 0);
        batches
            .entry(mode)
            .or_default()
            .push((elapsed, preparation));
    }
    let mut result = json!({});
    for (mode, times) in batches {
        let (batch, setup) = times.into_iter().unzip::<_, _, Vec<u64>, Vec<u64>>();
        result[mode] = json!({
            "runs":batch.len(),
            "median_reply_batch_us":median(batch),
            "median_setup_us":median(setup),
        });
    }
    Ok(result)
}
