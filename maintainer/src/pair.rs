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
pub fn run(kit: &Path, server: &Path, model: &Path, context: u32) -> Result<()> {
    let kit = kit.canonicalize()?;
    super::package::verify(&kit)?;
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
        ensure!(output.status.success(), "{}", v["error"]);
        Ok(v["result"].clone())
    };
    let enabled = call(&["auto", "enable", "--session"])?;
    let loader = enabled["library"].as_str().context("No session path")?;
    let mut observations = vec![];
    let mut expected = None;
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
    for (idx, managed) in [
        (0, false),
        (0, true),
        (1, true),
        (0, true),
        (1, true),
        (0, true),
        (1, true),
    ] {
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
        if managed {
            for s in &servers {
                ensure!(
                    rows.iter().any(|r| r["pid"] == s.0.id()
                        && r["worker_matches"] == true
                        && r["turns"].as_u64().unwrap_or_default() > 0
                        && !matches!(r["state"].as_str(), Some("bypassed" | "resident"))),
                    "Unconfirmed worker {:?}",
                    rows
                );
            }
        } else {
            ensure!(rows.is_empty(), "Direct worker unexpectedly enrolled");
        }
        let mut turns = Vec::new();
        for s in &servers {
            if let Some(r) = rows.iter().find(|r| r["pid"] == s.0.id()) {
                turns.push(r["turns"].as_u64().unwrap());
            }
        }
        observations.push(json!({"worker":idx,"managed":managed,"ms":ms,"turns":turns,"tokens":result["tokens_predicted"]}));
        if !managed {
            servers.clear();
        }
    }
    let turns = observations.last().unwrap()["turns"].as_array().unwrap();
    ensure!(
        turns.len() == 2 && turns[0].as_u64().unwrap() > 1,
        "No verified handoff"
    );
    println!(
        "{}",
        json!({"schema":1,"reply_sha256":expected,"context":context,"observations":observations})
    );
    Ok(())
}
