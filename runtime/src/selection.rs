//! Immutable input for one selection. Candidate order and ages stay fixed
//! across ranking, cooldown, scheduler reconnect and local fallback.
use anyhow::{bail, ensure, Result};
use std::time::Instant;

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Sample {
    rank: u8,
    elapsed: u64,
    idle: u64,
    rapid: u8,
    queue: Vec<(u8, u64)>,
}

pub fn class(rank: u8) -> &'static str {
    match rank {
        3 => "llm",
        2 => "image",
        1 => "video",
        _ => unreachable!(),
    }
}

impl Sample {
    pub fn capture(
        rank: u8,
        elapsed: u128,
        idle: u64,
        rapid: u8,
        waiting: &[(u8, Instant)],
    ) -> Self {
        let now = Instant::now();
        let queue = waiting
            .iter()
            .map(|&(rank, since)| {
                (
                    rank,
                    now.saturating_duration_since(since).as_millis() as u64,
                )
            })
            .collect();
        Self {
            rank,
            elapsed: elapsed.try_into().unwrap_or(u64::MAX),
            idle,
            rapid,
            queue,
        }
    }

    pub fn len(&self) -> usize {
        self.queue.len()
    }

    /// A proposal is one-based on the wire. Zero keeps the current owner.
    /// Only the caller has authority to attempt the proposed transition.
    pub fn propose(&self, mut ask: impl FnMut(&str) -> Result<String>) -> Result<usize> {
        ensure!(
            self.rank <= 3
                && self.len() <= 32
                && self.queue.iter().all(|(r, _)| (1..=3).contains(r)),
            "Invalid demand."
        );
        if self.queue.is_empty() {
            return Ok(0);
        }
        let ages = self
            .queue
            .iter()
            .map(|(r, t)| format!("{}/{t}", class(*r)))
            .collect::<Vec<_>>()
            .join(" ");
        let Self {
            rank,
            elapsed,
            idle,
            rapid,
            ..
        } = *self;
        let choice = ask(&format!("pick {rank} {elapsed} {idle} {ages}"))?.parse::<usize>()?;
        ensure!(choice <= self.len(), "Invalid policy selection.");
        if choice != 0 && rank > 0 && rapid >= 3 {
            let (requested, age) = self.queue[choice - 1];
            match ask(&format!("cool {rapid} {elapsed} {rank} {requested} {age}"))?.as_str() {
                "wait" => return Ok(0),
                "ok" => (),
                _ => bail!("Invalid cooldown decision."),
            }
        }
        Ok(choice)
    }
}

#[test]
fn cooldown_applies_to_the_same_candidate_and_observation() -> Result<()> {
    let sample = Sample {
        rank: 2,
        elapsed: 420,
        idle: 70,
        rapid: 3,
        queue: vec![(1, 18), (3, 82)],
    };
    for (veto, expected) in [("wait", 0), ("ok", 2)] {
        let mut trace = Vec::new();
        let n = sample.propose(|cmd| {
            trace.push(cmd.to_string());
            Ok(if trace.len() == 1 { "2" } else { veto }.to_string())
        })?;
        assert_eq!(
            trace,
            ["pick 2 420 70 video/18 llm/82", "cool 3 420 2 3 82"]
        );
        assert_eq!(n, expected);
    }
    assert!(sample.propose(|_| Ok("3".into())).is_err());
    assert!(sample.propose(|_| Ok("1".into())).is_err());
    let invalid = Sample {
        queue: vec![(0, 0)],
        ..sample
    };
    assert!(invalid
        .propose(|_| panic!("invalid sample reached policy"))
        .is_err());
    Ok(())
}
