//! Replay experiment 60 using only the first three process pairs to
//! choose depths. Verify repeat coverage even when a policy regresses.
use anyhow::{ensure, Result};
use serde_json::{json, Value};

const DATA: &str = include_str!("../../evidence/residency/windows-ready-window.json");
const WIDTHS: [usize; 8] = [0, 1, 2, 4, 8, 16, 32, 64];
const CASES: [(&str, &str, u64); 14] = [
    ("streams", "fifo", 24),
    ("streams", "independent", 24),
    ("streams", "priority", 24),
    ("calibration", "process", 24),
    ("calibration", "process", 24),
    ("calibration", "process", 24),
    ("holdout", "process", 11),
    ("holdout", "process", 43),
    ("timed", "process", 0),
    ("timed", "process", 0),
    ("timed", "process", 0),
    ("defer", "process", 0),
    ("defer", "process", 0),
    ("defer", "process", 0),
];

type Cell = [[u64; 4]; 8];
type Run = [Cell; 8];

fn measurements(data: &Value) -> Result<Vec<Run>> {
    ensure!(data["jobs"] == 64 && data["probe"] == 512 && data["windows"] == json!(WIDTHS));
    ensure!(data["columns"] == json!(["arrival_ns", "response_ns", "total_ns", "hold_ns"]));
    let mut runs = Vec::new();
    let series: Vec<Value> = serde_json::from_value(data["series"].clone())?;
    ensure!(series.len() == CASES.len() * 2);
    for (i, row) in series.iter().enumerate() {
        let (mode, lane, after) = CASES[i / 2];
        let n = [1024, 4096][i % 2];
        ensure!(row["condition"] == mode && row["lane"] == lane && row["after"] == after);
        ensure!(row["n"] == n && row["checked"] == 128);
        let run: Run = serde_json::from_value(row["samples"].clone())?;
        for (depth, cell) in run.iter().enumerate() {
            for (round, &[arrival, reply, total, hold]) in cell.iter().enumerate() {
                ensure!(arrival > 0 && arrival < total && reply > 0 && reply <= total - arrival);
                ensure!(hold <= total && (hold == 0 || (mode == "defer" && depth > 0)));
                if after == 0 {
                    let us =
                        [37, 59, 21, 67, 46, 29, 74, 52][round] * if n == 1024 { 29 } else { 1420 };
                    ensure!(arrival == us * 1000);
                }
            }
        }
        runs.push(run);
    }
    Ok(runs)
}

// Twice the median in ns. Cross-multiply in u128 to avoid rounding.
fn twice(cell: &Cell, k: usize) -> u128 {
    let mut values = cell.map(|sample| sample[k]);
    values.sort_unstable();
    u128::from(values[3]) + u128::from(values[4])
}

fn qualifies(r: &Run, index: usize) -> bool {
    twice(&r[index], 1) * 100 <= twice(&r[0], 1) * 90
        && twice(&r[index], 2) * 100 <= twice(&r[0], 2) * 102
}

// A background operation may start later. Count its wait in end-to-end
// elapsed time. Evaluate the original depth choices without retuning.
fn improves_without_extension(r: &Run, index: usize) -> bool {
    twice(&r[index], 1) < twice(&r[0], 1) && twice(&r[index], 2) <= twice(&r[0], 2)
}

#[test]
fn calibrate_then_check_new_pairs_and_independent_arrivals() -> Result<()> {
    let runs = measurements(&serde_json::from_str(DATA)?)?;
    for shape in 0..2 {
        let series: Vec<_> = runs.iter().skip(shape).step_by(2).collect();
        let index = (1..WIDTHS.len())
            .find(|&i| series[3..6].iter().all(|r| qualifies(r, i)))
            .unwrap_or(0);
        assert_eq!(WIDTHS[index], [2, 1][shape]);
        let passes = |rows: &[&Run]| rows.iter().filter(|r| qualifies(r, index)).count();
        assert_eq!(passes(&series[6..8]), 2);
        assert_eq!(passes(&series[8..11]), 1);
        assert_eq!(passes(&series[11..]), [2, 0][shape]);
        let independent = &series[11..];
        let strict = |i| {
            independent
                .iter()
                .filter(|r| improves_without_extension(r, i))
                .count()
        };
        assert_eq!(strict(index), [2, 0][shape]);
        // Even a retrospective search cannot qualify a depth on all three launches.
        assert!((1..WIDTHS.len()).all(|i| strict(i) < independent.len()));
        let holds = series[11..]
            .iter()
            .flat_map(|r| r[index])
            .filter(|t| t[3] > 0)
            .count();
        assert_eq!(holds, [24, 4][shape]);
        for (case, r) in CASES.iter().zip(series) {
            let us = |c: &Cell, k| twice(c, k) as f64 / 2000.0;
            println!(
                "{case:?} n={} window={} reply {:.2} -> {:.2} us, total {:.2} -> {:.2} us",
                [1024, 4096][shape],
                WIDTHS[index],
                us(&r[0], 1),
                us(&r[index], 1),
                us(&r[0], 2),
                us(&r[index], 2)
            );
        }
    }
    Ok(())
}

#[test]
fn delayed_background_start_is_allowed_but_later_finish_is_not() {
    let mut r = [[[0; 4]; 8]; 8];
    r[0] = [[100, 40, 300, 0]; 8];
    r[1] = [[100, 20, 300, 50]; 8];
    assert!(improves_without_extension(&r, 1));
    r[1] = [[100, 20, 301, 50]; 8];
    assert!(!improves_without_extension(&r, 1));
    r[1] = [[100, 41, 290, 50]; 8];
    assert!(!improves_without_extension(&r, 1));
}

#[test]
fn reject_missing_controls_misaligned_arrivals_and_false_holds() {
    let data: Value = serde_json::from_str(DATA).unwrap();
    for key in [
        "/series/0/checked",
        "/series/13/samples/0",
        "/series/16/samples/0/0/0",
        "/series/22/samples/0/0/3",
    ] {
        let mut bad = data.clone();
        *bad.pointer_mut(key).unwrap() = json!(1);
        assert!(measurements(&bad).is_err());
    }
}
