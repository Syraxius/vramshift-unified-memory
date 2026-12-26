//! Verify the published round order, response digests and the vision
//! controls, then calculate medians of sums. Runs offline without CUDA.
use anyhow::{ensure, Result};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::path::Path;

#[derive(Deserialize)]
struct Round {
    path: String,
    output_sha256: String,
    solo_us: [u64; 18],
    first_token_us: [u64; 18],
    alternating_us: [u64; 5],
    simultaneous_us: [u64; 5],
}

#[derive(Deserialize)]
struct Render {
    seed: u32,
    tensor_sha256: String,
    color: String,
    render_ms: u64,
    read_ms: u64,
    text_ms: u64,
}

#[derive(Deserialize)]
struct Interrupt {
    step: u8,
    same_job_active: bool,
    ms: u64,
}

#[derive(Deserialize)]
struct Session {
    installed: bool,
    preload_tokens: u32,
    interrupt: Option<Interrupt>,
    renders: Vec<Render>,
}

#[derive(Deserialize)]
struct Vision {
    control: [String; 2],
    sessions: [Session; 3],
    background_mib: u32,
}

#[derive(Deserialize)]
struct Report {
    schema: u32,
    replies: Vec<String>,
    rounds: [Round; 9],
    vision: Vision,
}

fn total(times: &[u64]) -> Result<u64> {
    ensure!(times.iter().all(|t| (1..60_000_000).contains(t)));
    Ok(times.iter().sum())
}

fn median(mut values: [u64; 3]) -> u64 {
    values.sort_unstable();
    values[1]
}

fn check_rounds(replies: &[String], rounds: &[Round; 9]) -> Result<()> {
    ensure!(replies.len() == 38);
    for h in replies {
        ensure!(h.len() == 64 && h.bytes().all(|c| c.is_ascii_hexdigit()));
    }
    let digest: String = Sha256::digest(replies.concat().as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    println!("median total ms        solo   first tokens    alternating   simultaneous");
    for (i, name) in ["direct", "base", "rebuilt"].iter().enumerate() {
        let mut groups = [[0_u64; 3]; 4];
        for j in 0..3 {
            // Rotate each path through all three positions.
            let r = &rounds[3 * j + (i + 3 - j) % 3];
            ensure!(&r.path == name && r.output_sha256 == digest);
            ensure!(r.first_token_us.iter().zip(&r.solo_us).all(|(a, b)| a <= b));
            groups[0][j] = total(&r.solo_us)?;
            groups[1][j] = total(&r.first_token_us)?;
            groups[2][j] = total(&r.alternating_us)?;
            groups[3][j] = total(&r.simultaneous_us)?;
        }
        let [solo, first, alt, both] = groups.map(|values| median(values) as f64 / 1000.0);
        println!("{name:9} {solo:16.3} {first:14.3} {alt:14.3} {both:14.3}");
    }
    Ok(())
}

fn check(report: &Report) -> Result<()> {
    ensure!(report.schema == 1);
    check_rounds(&report.replies, &report.rounds)?;
    let v = &report.vision;
    ensure!(v.background_mib == 3072 && v.control[0] != v.control[1]);
    for (i, s) in v.sessions.iter().enumerate() {
        ensure!(s.installed == (i != 0) && s.preload_tokens == [104175, 117645, 117645][i]);
        ensure!(s.renders.len() == [3, 1, 1][i] && s.interrupt.is_some() == (i == 1));
        if let Some(hit) = &s.interrupt {
            ensure!(
                hit.step == 2
                    && hit.same_job_active
                    && hit.ms > 0
                    && hit.ms < s.renders[0].render_ms
            );
            println!("interrupt {} ms at sampler step {}", hit.ms, hit.step);
        }
        for (j, r) in s.renders.iter().enumerate() {
            ensure!(r.seed == 77 + (j % 2) as u32 && r.tensor_sha256 == v.control[j % 2]);
            ensure!(r.color == ["red", "green", "blue"][j]);
            ensure!(r.render_ms > 0 && r.read_ms > 0 && r.text_ms > 0);
            println!(
                "{} tokens, seed {} (ms)  render {}  vision {}  text {}",
                s.preload_tokens, r.seed, r.render_ms, r.read_ms, r.text_ms
            );
        }
    }
    Ok(())
}

#[derive(Deserialize)]
struct Check {
    schema: u32,
    rounds: [Round; 9],
    reference: String,
    host_range: HostRange,
    recovery: Recovery,
    installed: Installed,
    vision: VisionChecks,
}
#[derive(Deserialize)]
struct HostRange {
    requested: u64,
    device: u64,
    tile: u64,
    readbacks: u32,
}
#[derive(Deserialize)]
struct Recovery {
    rounds: [Restart; 2],
}
#[derive(Deserialize)]
struct Restart {
    restarts: usize,
    generation: usize,
    original_instances: usize,
    verified_readbacks: usize,
}
#[derive(Deserialize)]
struct Installed {
    bytes: usize,
    workers: usize,
    switches: usize,
    completed: usize,
    status: String,
}
#[derive(Deserialize)]
struct VisionChecks {
    context: u32,
    preload_tokens: u32,
    step: u32,
    steps: u32,
    tensor_sha256: String,
    runs: [VisionRun; 2],
}
#[derive(Deserialize)]
struct VisionRun {
    answer: String,
    answer_ms: u64,
    same_job_active: bool,
    post_render_answer: Option<String>,
    background_mib: Option<usize>,
}

fn check_controller(previous: &Report, controller: &Check) -> Result<()> {
    ensure!(controller.schema == 1 && controller.reference == "auto-execution-4090.json");
    check_rounds(&previous.replies, &controller.rounds)?;
    let span = &controller.host_range;
    ensure!(
        span.tile == 16 << 20
            && span.requested.checked_sub(span.device) == Some(4 * span.tile + 13)
            && span.readbacks == 2
    );
    let v = &controller.vision;
    ensure!(v.context == 131072 && v.preload_tokens == 117645 && v.step == 2 && v.steps == 8);
    ensure!(v.tensor_sha256 == previous.vision.control[0]);
    for r in &v.runs {
        ensure!(r.answer == "blue" && r.answer_ms > 0);
    }
    let second = &v.runs[1];
    ensure!(!v.runs[0].same_job_active && second.same_job_active);
    ensure!(
        second.post_render_answer.as_deref() == Some("red") && second.background_mib == Some(3072)
    );
    for (i, r) in controller.recovery.rounds.iter().enumerate() {
        ensure!(r.restarts == i + 1 && r.generation == i + 2);
        ensure!(r.original_instances == 3 && r.verified_readbacks == 3);
    }
    let d = &controller.installed;
    ensure!(
        d.status == "passed"
            && d.completed == 5
            && d.workers == 3
            && d.bytes == 9 * 8 * 1024 * 1024
            && d.switches >= 9
    );
    println!(
        "Two matched latent tensors, one reply during rendering, six verified recovery readbacks"
    );
    Ok(())
}

fn main() -> Result<()> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../evidence");
    let previous = serde_json::from_slice(&std::fs::read(dir.join("auto-execution-4090.json"))?)?;
    check(&previous)?;
    println!("Controller refactor");
    check_controller(
        &previous,
        &serde_json::from_slice(&std::fs::read(dir.join("controller-4090.json"))?)?,
    )
}
