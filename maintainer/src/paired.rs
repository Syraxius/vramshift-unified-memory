//! Fixed-size, order-balanced pairs. Exact one-sided sign bound on the
//! population median of paired wall time ratios, conditional on independent
//! launches. No latency trimming or automatic reruns.
use super::*;

fn median(v: &mut [f64]) -> f64 {
    v.sort_by(f64::total_cmp);
    (v[(v.len() - 1) / 2] + v[v.len() / 2]) / 2.0
}

// P(median > X_(k)) <= sum_{j=k..n} choose(n,j)/2^n.
// Choose the smallest order statistic whose tail is at most 5%.
fn rank(n: usize) -> Result<usize> {
    ensure!(matches!(n, 10 | 20 | 30), "Use 10, 20 or 30 complete pairs");
    let (mut choose, mut tail) = (1u64, 0u64);
    for k in (0..=n).rev() {
        tail += choose;
        if 20 * tail > (1 << n) {
            return Ok(k);
        }
        choose = choose * k as u64 / (n - k + 1) as u64;
    }
    unreachable!()
}
fn duration(v: &V) -> Result<f64> {
    Ok(v.as_u64()
        .filter(|n| *n > 0 && *n <= 3_600_000_000)
        .context("Invalid duration")? as f64)
}
fn sha(v: &V) -> bool {
    v.as_str()
        .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
}

struct Sample {
    total: f64,
    first: Vec<f64>,
    resident: bool,
}
fn sample(v: &V, reference: &V, mode: &str) -> Result<Sample> {
    ensure!(
        v["schema"] == 1 && v["matched"] == true && v["mode"] == mode,
        "Wrong launch arm or output mismatch"
    );
    for key in [
        "manifest",
        "revision",
        "context",
        "second_context",
        "input_sha256",
        "workload",
        "inputs",
    ] {
        ensure!(v[key] == reference[key], "Changed {key}");
    }
    let expected = match v["workload"].as_str() {
        Some("pair") => 2,
        Some("solo") => 1,
        Some("render") => 4,
        _ => bail!("Unknown workload"),
    };
    let context = |c: &V| {
        c.as_str()
            .and_then(|s| s.parse::<u32>().ok())
            .is_some_and(|n| n >= 512)
    };
    ensure!(
        context(&v["context"])
            && if expected == 2 {
                context(&v["second_context"])
            } else {
                v["second_context"].is_null()
            },
        "Missing or unexpected context"
    );
    let m = &v["measurement"];
    let total = duration(&m["total_us"])?;
    let sent = if expected == 4 {
        ensure!(
            m["frames"]
                .as_array()
                .is_some_and(|a| a.len() == 9 && a.iter().all(sha))
                && m["frames"] == reference["measurement"]["frames"],
            "Frame mismatch"
        );
        duration(&m["sent_us"])?
    } else {
        0.
    };
    let replies = m["replies"].as_array().context("Missing replies")?;
    ensure!(
        replies.len() == expected && v["warmup"].as_array().is_some_and(|a| a.len() == expected)
    );
    let mut first = Vec::new();
    for (i, r) in replies.iter().enumerate() {
        let start = duration(&r["first_us"])?;
        let done = duration(&r["done_us"])?;
        ensure!(start <= done && sent + done <= total, "Invalid timing");
        let hash = &r["sha256"];
        ensure!(
            sha(hash)
                && hash == &reference["measurement"]["replies"][i]["sha256"]
                && hash == &v["warmup"][i]["sha256"],
            "Reply mismatch"
        );
        first.push(start);
    }
    let steps = v["steps"]
        .as_array()
        .context("Missing worker observations")?;
    ensure!(steps.len() == 2);
    let workers = if mode == "native" { 0 } else { expected.min(2) };
    for step in steps {
        let apps = step.as_array().context("Invalid inventory")?;
        ensure!(apps.len() == workers);
        for app in apps {
            ensure!(
                app["turns"].as_u64().is_some_and(|t| t > 0)
                    && matches!(app["state"].as_str(), Some("active" | "parked"))
            );
            ensure!(
                app["admission"]["policy"]
                    == if matches!(mode, "adaptive" | "pool") {
                        "adaptive"
                    } else {
                        "fixed"
                    },
                "Unconfirmed policy"
            );
        }
    }
    let routed = steps.iter().flat_map(|s| s.as_array().unwrap()).any(|app| {
        app["admission"]["pool_requests"]
            .as_u64()
            .is_some_and(|v| v > 0)
    });
    ensure!(
        (mode == "pool") == routed,
        "Mismatched pool routing evidence"
    );
    let resident = workers == 2
        && (0..workers).all(|i| {
            steps[0][i]["turns"] == steps[1][i]["turns"]
                && steps.iter().all(|s| {
                    s[i]["state"] == "active"
                        && s[i]["admission"]["reserved_bytes"]
                            .as_u64()
                            .is_some_and(|b| b > 0)
                })
        });
    Ok(Sample {
        total,
        first,
        resident,
    })
}

pub(crate) fn summarize(input: &V) -> Result<V> {
    let rows = input["launches"]
        .as_array()
        .context("Expected launches in original order")?;
    ensure!(rows.len() % 2 == 0);
    let n = rows.len() / 2;
    let k = rank(n)?;
    let reference = &rows[0];
    ensure!(sha(&reference["manifest"]) && sha(&reference["input_sha256"]));
    ensure!(
        reference["revision"]
            .as_str()
            .is_some_and(|s| !s.is_empty()),
        "Missing revision"
    );
    // Early development arms bound inputs once in the series envelope.
    let inputs = if reference["inputs"].is_null() {
        &input["inputs"]
    } else {
        &reference["inputs"]
    };
    ensure!(
        sha(&inputs["gguf"]) && sha(&inputs["launcher"]),
        "Missing input digests"
    );
    if reference["workload"] == "render" {
        ensure!(
            sha(&inputs["graph"]) && sha(&inputs["main"]),
            "Missing render input digests"
        );
    }
    let candidate = rows[1]["mode"].as_str().context("No candidate")?;
    ensure!(
        matches!(candidate, "adaptive" | "pool"),
        "Unknown candidate policy"
    );
    let mut direct = vec![];
    let mut managed = vec![];
    let mut ratio = vec![];
    let mut latency = vec![];
    let mut native_first = vec![];
    let mut adaptive_first = vec![];
    let mut starts = vec![];
    let mut resident = 0;
    for (i, pair) in rows.as_chunks::<2>().0.iter().enumerate() {
        let a = sample(&pair[i % 2], reference, "native")?;
        let b = sample(&pair[1 - i % 2], reference, candidate)?;
        direct.push(a.total / 1e6);
        managed.push(b.total / 1e6);
        resident += usize::from(b.resident);
        ratio.push(b.total / a.total);
        native_first.push(a.first.iter().copied().fold(0., f64::max) / 1000.);
        adaptive_first.push(b.first.iter().copied().fold(0., f64::max) / 1000.);
        // Score the slowest relative response in each launch. Avoid pooling
        // correlated tokens or comparing only the first server to answer.
        latency.push(
            a.first
                .iter()
                .zip(&b.first)
                .map(|(x, y)| y / (1.05 * x).max(x + 50000.))
                .fold(0., f64::max),
        );
        if pair.iter().any(|v| !v["process_ms"].is_null()) {
            starts.push(
                duration(&pair[1 - i % 2]["process_ms"])? / duration(&pair[i % 2]["process_ms"])?,
            );
        }
    }
    ensure!(starts.is_empty() || starts.len() == n);
    let ratio_median = median(&mut ratio);
    let latency_median = median(&mut latency);
    let fits = reference["workload"] != "pair" || resident == n;
    Ok(
        json!({"candidate":candidate,"pairs":n,"native_s":median(&mut direct),"adaptive_s":median(&mut managed),
      "resident_pairs":resident,"median_ratio":ratio_median,"upper95_ratio":ratio[k],"order_statistic":k+1,
      "native_last_first_ms":median(&mut native_first),"adaptive_last_first_ms":median(&mut adaptive_first),
      "median_first_guard":latency_median,"upper95_first_guard":latency[k],
      "whole_process_ratio":(!starts.is_empty()).then(||median(&mut starts)),
      "warm_gate":fits && ratio[k]<=1.03 && latency[k]<=1.0}),
    )
}

#[test]
fn exact_tail_and_order() {
    assert_eq!([10, 20, 30].map(|n| rank(n).unwrap() + 1), [9, 15, 20]);
    assert!(rank(9).is_err());
    let digest = "0".repeat(64);
    let mut launches = vec![];
    for i in 0..10 {
        for j in 0..2 {
            let native = j == i % 2;
            let step = if native {
                json!([])
            } else {
                json!([{"state":"active","turns":1,"admission":{"policy":"adaptive"}}])
            };
            let r = json!({"first_us":10000,"done_us":90000,"sha256":digest});
            launches.push(json!({"matched":true,"workload":"solo","context":"8192","revision":"a","inputs":{"gguf":digest,"launcher":digest},"manifest":digest,"input_sha256":digest,"schema":1,
                "mode":if native{"native"}else{"adaptive"},"steps":[step,step],"warmup":[r],"measurement":{"total_us":100000,"replies":[r]}}));
        }
    }
    let mut v = json!({"launches":launches});
    assert_eq!(summarize(&v).unwrap()["warm_gate"], true);
    let mut bad = v.clone();
    bad["launches"][0]["inputs"]["launcher"] = json!("x");
    assert!(summarize(&bad).is_err());
    for i in [1, 2] {
        v["launches"][i]["measurement"]["replies"][0]["first_us"] = json!(60001);
    }
    assert_eq!(summarize(&v).unwrap()["warm_gate"], false);
    v["launches"][1]["warmup"][0]["sha256"] = json!("a".repeat(64));
    assert!(summarize(&v).is_err());
    v["launches"][1]["warmup"][0]["sha256"] = json!(digest);
    v["launches"][2]["mode"] = json!("native");
    assert!(summarize(&v).is_err());
}

#[test]
fn pair_requires_continuous_reservations_and_verified_turns() {
    let series: V =
        serde_json::from_str(include_str!("../../evidence/residency/linux-pair.json")).unwrap();
    assert_eq!(summarize(&series).unwrap()["resident_pairs"], 10);
    for (key, value) in [
        ("turns", json!(999)),
        ("state", json!("parked")),
        ("admission", {
            let mut admission = series["launches"][1]["steps"][1][0]["admission"].clone();
            admission["reserved_bytes"] = json!(0);
            admission
        }),
    ] {
        let mut test = series.clone();
        test["launches"][1]["steps"][1][0][key] = value;
        let outcome = summarize(&test).unwrap();
        assert_eq!(outcome["resident_pairs"], 9);
        assert_eq!(outcome["warm_gate"], false);
    }
    let mut bad = series.clone();
    bad["launches"][1]["steps"][0][1]["admission"]["policy"] = json!("fixed");
    assert!(summarize(&bad).is_err());
    let mut bad = series;
    bad["launches"][1]["measurement"]["replies"][0]["first_us"] = json!(0);
    assert!(summarize(&bad).is_err());
}
