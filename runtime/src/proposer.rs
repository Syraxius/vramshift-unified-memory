//! Disposable selection service. It never sees worker handles.
use super::*;
use std::io::BufRead;
pub fn run() -> Result<V> {
    let mut policy = None;
    let mut generation = None;
    let mut last = 0;
    let mut stdin = std::io::stdin().lock();
    loop {
        let mut line = String::new();
        if stdin.by_ref().take(LIMIT as u64).read_line(&mut line)? == 0 {
            break;
        }
        ensure!(line.ends_with('\n'), "Incomplete scheduling request.");
        let input: V = serde_json::from_str(&line)?;
        let g = input["generation"]
            .as_u64()
            .context("Missing generation.")?;
        let serial = input["serial"].as_u64().context("Missing serial.")?;
        ensure!(
            serial > last && generation.is_none_or(|id| id == g),
            "Stale scheduling request."
        );
        last = serial;
        let q = &input["request"];
        let choice = if let Some(rows) = q["sync"]["rows"].as_array() {
            let mut ids = std::collections::HashSet::new();
            ensure!(
                rows.len() <= 256
                    && rows
                        .iter()
                        .all(|r| r[0].is_string() && r[1].is_u64() && ids.insert(&r[0])),
                "Invalid live inventory."
            );
            generation = Some(g);
            0
        } else {
            ensure!(generation == Some(g), "Scheduler needs reconciliation.");
            let sample: selection::Sample = serde_json::from_value(q.clone())?;
            if policy.is_none() {
                policy = Some(policy::Policy::new()?);
            }
            let oracle = policy.as_mut().unwrap();
            sample.propose(|cmd| oracle.call(cmd))?
        };
        writeln!(
            std::io::stdout(),
            "{}",
            json!({"generation":g,"serial":serial,"choice":choice})
        )?;
    }
    Ok(V::Null)
}
