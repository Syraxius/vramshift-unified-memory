//! Real, unregistered llama.cpp processes. Keep the user's account settings,
//! servers, weights and prompts out of the disposable test environment.
use super::*;
use std::{
    net::TcpListener,
    process::{Child, Stdio},
    thread::sleep,
    time::{Duration, Instant},
};

fn fetch(port: u16, completion: bool) -> Result<V> {
    let mut cmd = Command::new("curl");
    cmd.args([
        "-q",
        "-fs",
        "--noproxy",
        "*",
        "--max-time",
        if completion { "120" } else { "3" },
    ]);
    let path = if completion {
        cmd.args(["-H","Content-Type: application/json","--data-binary"]).arg(json!({"prompt":"Count from one to ten. One, two,","temperature":0,"seed":17,"n_predict":16,"cache_prompt":false}).to_string());
        "/completion"
    } else {
        "/health"
    };
    let out = cmd.arg(format!("http://127.0.0.1:{port}{path}")).output()?;
    ensure!(out.status.success(), "Local endpoint unavailable.");
    Ok(serde_json::from_slice(&out.stdout)?)
}
struct Server(Child, u16);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Expect {
    Handoff,
    Together,
}

impl Expect {
    /// Require positive evidence for the selected behavior. Two live processes
    /// alone prove neither a handoff nor simultaneous residency.
    fn check(self, requested: bool, before: u64, after: u64, state: &V) -> Result<()> {
        ensure!(after > 0 && after >= before, "Invalid GPU turn counter");
        match self {
            Self::Handoff => ensure!(
                !requested || after > before,
                "No new GPU turn. If both servers fit, test with pair --co-resident."
            ),
            Self::Together => ensure!(
                !requested || state == "active",
                "Expected the responding worker to be active, observed {state} on turn {after}"
            ),
        }
        Ok(())
    }
}

// One admission cycle and two opportunities to requalify after growth.
// Report all warmup observations, including any parked workers.
const ADMISSION_CYCLES: usize = 3;
const OBSERVED_CYCLES: usize = 2;
const FIRST_SAMPLE: usize = 1 + 2 * ADMISSION_CYCLES;
/// Require both workers active with unchanged turn counts over a fixed
/// suffix. Never keep sampling until a favorable window appears.
pub(super) fn shared_window(rows: &[V]) -> Result<()> {
    ensure!(
        rows.len() == FIRST_SAMPLE + 2 * OBSERVED_CYCLES,
        "Incomplete pair observation window"
    );
    let counters = &rows[FIRST_SAMPLE]["turns"];
    ensure!(counters
        .as_array()
        .is_some_and(|v| v.len() == 2 && v.iter().all(|c| c.as_u64().is_some_and(|n| n > 0))));
    for (i, row) in rows[FIRST_SAMPLE..].iter().enumerate() {
        ensure!(
            row["managed"] == true
                && row["worker"] == i % 2
                && row["states"] == json!(["active", "active"])
                && &row["turns"] == counters,
            "Two stable active workers were not observed over both post-admission cycles. Trace: {rows:?}"
        );
    }
    Ok(())
}

pub fn run(kit: &Path, server: &Path, model: &Path, context: u32, expect: Expect) -> Result<()> {
    let kit = kit.canonicalize()?;
    let manifest = super::package::verify(&kit)?;
    let identity = hash_file(&kit.join("manifest.json"))?;
    let dir = tempfile::tempdir()?;
    let envs = [
        ("LOCALAPPDATA", dir.path()),
        ("XDG_CONFIG_HOME", dir.path()),
    ];
    let ctl = kit.join(format!("vramshiftctl{}", env::consts::EXE_SUFFIX));
    let call = |args: &[&str]| -> Result<V> {
        let output = Command::new(&ctl)
            .args(args)
            .envs(envs)
            .env_remove("CUDA_INJECTION64_PATH")
            .output()?;
        let v: V = serde_json::from_slice(&output.stdout)?;
        ensure!(
            output.status.success() && v["protocol"] == PROTOCOL,
            "{}",
            v["error"]
        );
        Ok(v["result"].clone())
    };
    let enabled = call(&["auto", "enable", "--session"])?;
    let loader = enabled["library"].as_str().context("No session path")?;
    let mut observations = vec![];
    let mut expected = None;
    let mut previous_turns = [0; 2];
    let start = |index: usize, managed: bool| -> Result<Server> {
        let port = TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
        let path = dir.path().join(format!("server-{index}.log"));
        let log = fs::File::create(&path)?;
        let mut cmd = Command::new(server);
        cmd.envs(envs)
            .env_remove("CUDA_INJECTION64_PATH")
            .env_remove("LD_PRELOAD");
        let mut search = vec![];
        if managed {
            cmd.env("CUDA_INJECTION64_PATH", loader);
            if let Some(driver) = enabled["driver_dir"].as_str() {
                search.push(PathBuf::from(driver));
            }
        }
        search.push(server.parent().unwrap().to_owned());
        if let Some(existing) = env::var_os("LD_LIBRARY_PATH") {
            search.extend(
                env::split_paths(&existing)
                    .filter(|p| p.is_absolute() && !p.join("libcuda.so.1").is_file()),
            );
        }
        cmd.env("LD_LIBRARY_PATH", env::join_paths(search)?);
        cmd.arg("-m").arg(model).args([
            "--host",
            "127.0.0.1",
            "--port",
            &port.to_string(),
            "-c",
            &context.to_string(),
            "-ngl",
            "999",
            "-t",
            "3",
            "--parallel",
            "1",
            "--no-warmup",
            "-lv",
            "4",
        ]);
        let mut s = Server(
            cmd.stdin(Stdio::null())
                .stdout(log.try_clone()?)
                .stderr(log)
                .spawn()?,
            port,
        );
        let now = Instant::now();
        while !fetch(port, false).is_ok_and(|v| v["status"] == "ok") {
            if s.0.try_wait()?.is_some() || now.elapsed() > Duration::from_secs(120) {
                let last = fs::read_to_string(&path)?;
                bail!(
                    "Worker {index} unavailable. {}",
                    last.lines().rev().take(4).collect::<Vec<_>>().join(" ")
                );
            }
            sleep(Duration::from_millis(200));
        }
        let logs = fs::read_to_string(&path)?;
        ensure!(
            logs.lines()
                .any(|line| line.contains("CUDA0") && line.contains("buffer")),
            "No CUDA0 buffers. Check server dependencies."
        );
        Ok(s)
    };
    let mut servers: Vec<Server> = Vec::new();
    let cycles = match expect {
        Expect::Handoff => 3,
        Expect::Together => ADMISSION_CYCLES + OBSERVED_CYCLES,
    };
    for (idx, managed) in std::iter::once((0, false)).chain((0..2 * cycles).map(|i| (i % 2, true)))
    {
        if idx == servers.len() {
            servers.push(start(idx, managed)?);
        }
        let server = &servers[idx];
        let now = Instant::now();
        let pid = server.0.id();
        vramshift_platform::require_endpoint(
            pid,
            vramshift_platform::started(pid).context("Worker exited")?,
            server.1,
        )?;
        let result = fetch(server.1, true)?;
        let text = result["content"].as_str().context("No completion")?;
        ensure!(
            !text.is_empty() && result["tokens_predicted"].as_u64().unwrap_or(0) > 0,
            "Empty completion"
        );
        let hash = digest(text.as_bytes());
        ensure!(
            expected.get_or_insert(hash.clone()) == &hash,
            "Reply differs from direct execution"
        );
        let ms = now.elapsed().as_millis();
        let status = call(&["auto", "status"])?;
        let rows = status["apps"].as_array().context("No inventory")?;
        let mut turns = Vec::new();
        let mut states = Vec::new();
        if managed {
            ensure!(rows.len() == servers.len(), "Unexpected worker count");
            for (slot, s) in servers.iter().enumerate() {
                let row = rows
                    .iter()
                    .find(|r| r["pid"] == s.0.id())
                    .context("Worker exited")?;
                ensure!(
                    row["worker_matches"] == true
                        && matches!(row["state"].as_str(), Some("active" | "parked")),
                    "Unconfirmed worker or handoff still in progress"
                );
                let count = row["turns"].as_u64().context("Missing worker turn count")?;
                expect.check(slot == idx, previous_turns[slot], count, &row["state"])?;
                previous_turns[slot] = count;
                turns.push(count);
                states.push(row["state"].clone());
            }
        } else {
            ensure!(rows.is_empty(), "Direct worker unexpectedly enrolled");
        }
        let mut entry = json!({"worker":idx,"managed":managed,"ms":ms,"turns":turns,"tokens":result["tokens_predicted"]});
        if expect == Expect::Together {
            entry["states"] = json!(states);
        }
        observations.push(entry);
        if !managed {
            servers.clear();
        }
    }
    match expect {
        Expect::Handoff => ensure!(
            previous_turns.iter().all(|turns| *turns >= 3),
            "Both workers must take three GPU turns"
        ),
        Expect::Together => shared_window(&observations)?,
    }
    ensure!(
        hash_file(&kit.join("manifest.json"))? == identity,
        "Kit changed during comparison"
    );
    let mut report = json!({"schema":2,"revision":manifest["revision"],"manifest_sha256":identity,"reply_sha256":expected,"context":context,"observations":observations});
    if expect == Expect::Together {
        report["mode"] = json!("co-resident");
        report["warmup_cycles"] = json!(ADMISSION_CYCLES);
    }
    println!("{report}");
    Ok(())
}

#[test]
fn handoff_and_residency_are_distinct_observations() {
    let active = json!("active");
    assert!(Expect::Together.check(true, 1, 1, &active).is_ok());
    assert!(Expect::Handoff.check(true, 1, 1, &active).is_err());
    assert!(Expect::Handoff.check(true, 1, 2, &active).is_ok());

    assert!(Expect::Together
        .check(true, 1, 1, &json!("parked"))
        .is_err());
    assert!(Expect::Handoff.check(false, 2, 1, &active).is_err());
}

#[test]
fn launch_parking_is_allowed_but_late_swaps_are_not() -> Result<()> {
    let mut rows = vec![
        V::Null,
        json!({"states":["active"]}),
        json!({"states":["parked","active"]}),
    ];
    rows.resize(FIRST_SAMPLE, V::Null);
    for i in 0..2 * OBSERVED_CYCLES {
        rows.push(json!({"managed":true,"worker":i%2,"states":["active","active"],"turns":[2,1]}));
    }
    shared_window(&rows)?;
    assert!(shared_window(&rows[1..]).is_err());
    for i in FIRST_SAMPLE..rows.len() {
        for (field, value) in [
            ("turns", json!([3, 2])),
            ("states", json!(["parked", "active"])),
            ("worker", V::Null),
        ] {
            let mut mismatch = rows.clone();
            mismatch[i][field] = value;
            assert!(shared_window(&mismatch).is_err());
        }
    }
    Ok(())
}
