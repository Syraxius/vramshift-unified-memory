//! Black-box controls for a packaged controller. Every profile, mailbox,
//! checkpoint, process and shortcut here belongs to a disposable workspace.
pub mod drivers;
use super::*;
use std::{
    io::Write,
    process::{Child, Stdio},
    thread::sleep,
    time::{Duration, Instant},
};
const POLL: Duration = Duration::from_millis(50);
const TIMEOUT: Duration = Duration::from_secs(25);

pub fn fixture() -> Result<()> {
    if let Some(path) = env::var_os("VRAMSHIFT_RESUME_FILE") {
        let raw = fs::read(path)?;
        ensure!(
            digest(&raw) == env::var("VRAMSHIFT_RESUME_SHA256")?,
            "Wrong checkpoint"
        );
        fs::write(
            "result",
            (std::str::from_utf8(&raw)?.parse::<u64>()? + 1).to_string(),
        )?;
    }
    let start = Instant::now();
    while !Path::new("finish").exists() && start.elapsed() < Duration::from_secs(100) {
        fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(format!("beat-{}", std::process::id()))?
            .write_all(b"x")?;
        sleep(POLL);
    }
    Ok(())
}

struct Sandbox {
    dir: tempfile::TempDir,
    ctl: PathBuf,
    home: PathBuf,
    guardian: Option<Child>,
}
impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::write(self.dir.path().join("finish"), b"");
        if let Some(child) = &mut self.guardian {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn until(note: &str, mut check: impl FnMut() -> bool) -> Result<()> {
    let start = Instant::now();
    while !check() {
        ensure!(start.elapsed() < TIMEOUT, "Timed out waiting for {note}");
        sleep(POLL);
    }
    Ok(())
}

impl Sandbox {
    fn new(dir: &Path) -> Result<Self> {
        let dir_path = dir.canonicalize()?;
        let tmp = tempfile::Builder::new()
            .prefix("vramshift test ")
            .tempdir()?;
        let ctl = dir_path.join(format!("vramshiftctl{}", env::consts::EXE_SUFFIX));
        let home = tmp.path().join(if cfg!(windows) {
            "VRAMShift"
        } else {
            "vramshift"
        });
        Ok(Self {
            dir: tmp,
            ctl,
            home,
            guardian: None,
        })
    }
    fn command(&self) -> Command {
        let mut cmd = Command::new(&self.ctl);
        cmd.current_dir(self.dir.path())
            .env("LOCALAPPDATA", self.dir.path())
            .env("XDG_CONFIG_HOME", self.dir.path())
            .env("XDG_DATA_HOME", self.dir.path().join("local data"))
            .env_remove("CUDA_INJECTION64_PATH")
            .env_remove("LD_PRELOAD");
        if self
            .dir
            .path()
            .join(format!("nvidia-smi{}", env::consts::EXE_SUFFIX))
            .exists()
        {
            cmd.env(
                "PATH",
                env::join_paths(
                    std::iter::once(self.dir.path().to_owned())
                        .chain(env::split_paths(&env::var_os("PATH").unwrap())),
                )
                .unwrap(),
            )
            .env_remove("CUDA_VISIBLE_DEVICES")
            .env_remove("GGML_CUDA_ENABLE_UNIFIED_MEMORY");
            #[cfg(unix)]
            cmd.env("LD_LIBRARY_PATH", self.dir.path());
        }
        cmd
    }
    fn query(&self, args: &[&str], input: V, ok: bool) -> Result<V> {
        let mut child = self
            .command()
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let mut stdin = child.stdin.take().unwrap();
        if !input.is_null() {
            stdin.write_all(&serde_json::to_vec(&input)?)?;
        }
        drop(stdin);
        let stdout = child.stdout.take().unwrap();
        let grab = std::thread::spawn(move || std::io::read_to_string(stdout));
        if until(args[0], || child.try_wait().is_ok_and(|v| v.is_some())).is_err() {
            let _ = child.kill();
            let _ = child.wait();
            bail!("Command timed out: {}", args[0]);
        }
        let status = child.wait()?;
        let raw = grab
            .join()
            .map_err(|_| anyhow::anyhow!("Reader stopped"))??;
        let data: V =
            serde_json::from_str(&raw).with_context(|| format!("No JSON for {}", args[0]))?;
        ensure!(
            data["protocol"] == PROTOCOL
                && status.success() == ok
                && data.get("result").is_some() == ok
                && data.get("error").is_some() != ok,
            "Unexpected result for {} (expected success {ok}): {}",
            args[0],
            data["error"]
        );
        Ok(data[if ok { "result" } else { "error" }].clone())
    }
    fn call(&self, args: &[&str]) -> Result<V> {
        self.query(args, V::Null, true)
    }
    fn state(&self) -> Result<V> {
        read(&self.home.join("runtime.json"))
    }
    fn dashboard(&self) -> Result<V> {
        self.query(
            &["--desktop"],
            json!({"protocol":PROTOCOL,"op":"dashboard"}),
            true,
        )
    }
    fn guardian(&mut self) -> Result<()> {
        let g = self
            .command()
            .arg("--guardian")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()?;
        let pid = g.id();
        self.guardian = Some(g);
        until("supervisor ready", || {
            self.state()
                .is_ok_and(|s| s["pid"] == pid && s["scheduler"]["pid"].is_u64())
        })
    }
    fn stop_guardian(&mut self) -> Result<()> {
        let mut g = self.guardian.take().context("Missing guardian")?;
        g.kill()?;
        g.wait()?;
        Ok(())
    }
    fn row(&self, name: &str, allow: bool) -> Result<V> {
        Ok(
            json!({"Name":name,"File":env::current_exe()?,"Folder":self.dir.path(),"Standalone":"true",
            "Arguments":"--fixture","Variables":if allow{"VRAMSHIFT_ACCEPT_CHECKPOINT=1"}else{""}}),
        )
    }
    fn expect_alive(&self, pid: u64) -> Result<()> {
        let beat = self.dir.path().join(format!("beat-{pid}"));
        let size = || fs::metadata(&beat).map(|m| m.len()).unwrap_or(0);
        let old = size();
        until("worker heartbeat", || size() > old)
    }
    fn interrupt(&self, suspend: bool) -> Result<()> {
        let before = self.state()?;
        let pid = before["scheduler"]["pid"]
            .as_u64()
            .context("Missing scheduler")?;
        ensure!(pid > 1 && pid < i32::MAX as u64, "Invalid scheduler");
        #[cfg(unix)]
        {
            use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
            let raw = unsafe { libc::syscall(libc::SYS_pidfd_open, pid as libc::pid_t, 0) };
            ensure!(raw >= 0, "Missing pidfd");
            let fd = unsafe { OwnedFd::from_raw_fd(raw as i32) };
            ensure!(
                fs::canonicalize(format!("/proc/{pid}/exe"))? == self.ctl
                    && fs::read(format!("/proc/{pid}/cmdline"))?
                        .split(|&c| c == 0)
                        .any(|arg| arg == b"--scheduler"),
                "Unexpected scheduler"
            );
            let sig = if suspend {
                libc::SIGSTOP
            } else {
                libc::SIGKILL
            };
            ensure!(
                unsafe {
                    libc::syscall(libc::SYS_pidfd_send_signal, fd.as_raw_fd(), sig, 0usize, 0)
                } == 0,
                "Signal failed"
            );
        }
        #[cfg(windows)]
        {
            ensure!(!suspend, "Unsupported Windows signal");
            let status=Command::new("powershell.exe").args(["-NoProfile","-NonInteractive","-Command",
                r#"$ErrorActionPreference='Stop'; $p=Get-Process -Id $env:VRAMSHIFT_TEST_PID; $null=$p.Handle; if ((Get-Item -LiteralPath $p.Path).FullName -ne $env:VRAMSHIFT_TEST_CTL) {throw 'Wrong scheduler'}; $p.Kill(); $p.WaitForExit()"#])
                .env("VRAMSHIFT_TEST_PID",pid.to_string()).env("VRAMSHIFT_TEST_CTL",self.ctl.to_string_lossy().trim_start_matches(r"\\?\")).status()?;
            ensure!(status.success(), "Failed to stop fixture scheduler");
        }
        until("scheduler recovery", || {
            self.state().is_ok_and(|s| {
                s["scheduler"]["restarts"].as_u64() > before["scheduler"]["restarts"].as_u64()
            })
        })?;
        let after = self.state()?;
        ensure!(
            before["pid"] == after["pid"]
                && before["session"] == after["session"]
                && after["scheduler"]["generation"].as_u64()
                    > before["scheduler"]["generation"].as_u64(),
            "Lost supervisor"
        );
        for (id, instance) in before["instances"].as_object().unwrap() {
            for key in ["token", "pid", "worker_created"] {
                ensure!(
                    instance[key] == after["instances"][id][key],
                    "Replaced worker"
                );
            }
        }
        ensure!(
            after["recovery"]["events"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["code"] == "scheduler_restarted"),
            "Missing restart receipt"
        );
        Ok(())
    }
}

fn onboarding(kit: &Path) -> Result<()> {
    let t = Sandbox::new(kit)?;
    let first = t.dashboard()?;
    ensure!(
        first.get("rows").is_none()
            && first["active_pids"] == json!({})
            && first["automatic"]["needs_setup"] == true
            && first["automatic"]["enabled"] == false,
        "Invalid first use"
    );
    for mut cmd in [
        json!({"op":"complete_setup","gpu_check":{"status":"passed"}}),
        json!({"op":"auto","args":["enable"]}),
        json!({"op":"auto","args":["enable","--session"]}),
        json!({"op":"auto","args":["rule","worker","high"]}),
    ] {
        cmd["protocol"] = json!(PROTOCOL);
        t.query(&["--desktop"], cmd, false)?;
    }
    t.query(
        &["--desktop"],
        json!({"op":"dashboard","protocol":1}),
        false,
    )?;
    let orig = t.home.join("apps.xml");
    let bytes=b"<ArrayOfPreset><Preset><Id>demo</Id><Name>legacy</Name><File>private-app</File><Folder>dir</Folder></Preset></ArrayOfPreset>";
    fs::write(&orig, bytes)?;
    ensure!(
        t.call(&["status"])?["rows"] == json!([]),
        "Automatic import"
    );
    let plan = t.call(&["migrate", "preview"])?;
    ensure!(
        !plan.to_string().contains("private-app") && plan["supported"] == 1,
        "Invalid preview"
    );
    let hash = plan["preview"].as_str().unwrap();
    t.query(&["migrate", "apply", "--preview", "wrong"], V::Null, false)?;
    t.call(&["migrate", "apply", "--preview", hash])?;
    ensure!(
        t.call(&["status"])?["rows"][0]["id"] == "demo",
        "Import failed"
    );
    t.call(&["migrate", "rollback", "--preview", hash])?;
    ensure!(fs::read(&orig)? == bytes, "Lost legacy settings");
    fs::write(t.home.join("apps.v2.json"), b"invalid")?;
    t.dashboard()?;
    let export = t.call(&["export-diagnostics"])?;
    ensure!(
        Path::new(export.as_str().context("Missing export")?).is_file(),
        "Missing export"
    );
    ensure!(
        fs::read(t.home.join("apps.v2.json"))? == b"invalid",
        "Dashboard mutated catalog"
    );
    println!("PASS onboarding gates, compatibility, migration and rollback");
    Ok(())
}

fn recovery(kit: &Path) -> Result<()> {
    let mut t = Sandbox::new(kit)?;
    let mut rev = t.call(&["status"])?["revision"]
        .as_str()
        .unwrap()
        .to_string();
    let mut ids = vec![];
    for (name, allow) in [("first", true), ("second", false)] {
        let created = t.query(&["add", "-", "--revision", &rev], t.row(name, allow)?, true)?;
        let id = created["changes"][0]["id"].as_str().unwrap().to_string();
        t.query(
            &["update", &id, "-", "--revision", &rev],
            json!({"Rank":"3"}),
            false,
        )?;
        t.query(
            &[
                "update",
                &id,
                "-",
                "--revision",
                created["revision"].as_str().unwrap(),
            ],
            json!({"Rank":"3"}),
            true,
        )?;
        rev = t.call(&["status"])?["revision"]
            .as_str()
            .unwrap()
            .to_string();
        ids.push(id);
    }
    t.guardian()?;
    let mut live = vec![];
    for id in &ids {
        let result = t.call(&["start", id, "--revision", &rev])?;
        t.expect_alive(result["pid"].as_u64().unwrap())?;
        ensure!(
            !t.call(&["status"])?
                .to_string()
                .contains(result["token"].as_str().unwrap()),
            "Token leaked"
        );
        t.query(&["remove", id, "--revision", &rev], V::Null, false)?;
        live.push(result);
    }
    let state = t.home.join("runtime.json");
    let reply = t.home.join("reply.json");
    let request = t.home.join("request.json");
    let post = |bytes: &[u8]| -> Result<()> {
        let mut tmp = tempfile::NamedTempFile::new_in(&t.home)?;
        tmp.write_all(bytes)?;
        tmp.persist(&request)?;
        until("request consumed", || !request.exists())
    };
    let s = t.state()?;
    let mut stale = json!({"op":"stop","id":ids[0],"protocol":PROTOCOL,"ticket":"control","session":s["session"],"permit":s["permit"],"token":"wrong"});
    post(&serde_json::to_vec(&stale)?)?;
    until("stale reply", || {
        read(&reply).is_ok_and(|r| r["ticket"] == "control" && r["error"].is_string())
    })?;
    stale["ticket"] = json!("replay");
    stale["token"] = live[0]["token"].clone();
    post(&serde_json::to_vec(&stale)?)?;
    until("invalid permit", || {
        read(&reply).is_ok_and(|r| {
            r["ticket"] == "replay"
                && r["error"]
                    .as_str()
                    .is_some_and(|e| e.contains("Stale command"))
        })
    })?;
    t.interrupt(false)?;
    if cfg!(unix) {
        t.interrupt(true)?;
    }
    fs::rename(&state, t.dir.path().join("previous"))?;
    fs::create_dir(&state)?;
    post(b"{")?;
    sleep(Duration::from_millis(if cfg!(windows) {
        1400
    } else {
        350
    }));
    fs::remove_dir(&state)?;
    until("status recovery", || {
        t.state().is_ok_and(|s| {
            s["recovery"]["events"]
                .as_array()
                .is_some_and(|es| es.iter().any(|e| e["code"] == "status_recovered"))
        })
    })?;
    for w in &live {
        t.expect_alive(w["pid"].as_u64().unwrap())?;
    }
    fs::remove_file(&reply)?;
    fs::create_dir(&reply)?;
    for (i, row) in live.iter().enumerate() {
        t.call(&[
            "stop",
            &ids[i],
            "--instance",
            row["instance_id"].as_str().unwrap(),
        ])?;
        if i == 0 {
            fs::remove_dir(&reply)?;
        }
    }
    let file = t.dir.path().join("progress file");
    fs::write(&file, b"53")?;
    let hash = digest(b"53");
    let args = |i: usize, h: &str| {
        vec![
            "resume".to_string(),
            ids[i].clone(),
            "--revision".into(),
            rev.clone(),
            "--checkpoint".into(),
            file.display().to_string(),
            "--sha256".into(),
            h.into(),
        ]
    };
    let resume = |i, h: &str, ok| {
        t.query(
            &args(i, h).iter().map(String::as_str).collect::<Vec<_>>(),
            V::Null,
            ok,
        )
    };
    resume(0, &"0".repeat(64), false)?;
    resume(1, &hash, false)?;
    let fresh = resume(0, &hash, true)?;
    until("checkpoint", || {
        fs::read(t.dir.path().join("result")).is_ok_and(|b| b == b"54")
    })?;
    ensure!(
        fresh["instance_id"] != live[0]["instance_id"],
        "Reused checkpoint instance"
    );
    t.query(
        &[
            "stop",
            &ids[0],
            "--instance",
            live[0]["instance_id"].as_str().unwrap(),
        ],
        V::Null,
        false,
    )?;
    t.expect_alive(fresh["pid"].as_u64().unwrap())?;
    fs::write(t.dir.path().join("finish"), b"")?;
    until("idle exit", || !state.exists())?;
    let summary = t.call(&["status"])?;
    ensure!(
        summary["recovery"]["events"]
            .as_array()
            .is_some_and(|es| es.iter().any(|e| e["code"] == "worker_exited")),
        "Lost exit history"
    );
    println!("PASS storage outage, two live workers, scheduler loss, late requests and recovery");
    Ok(())
}

fn lost_guardian(kit: &Path) -> Result<()> {
    let mut t = Sandbox::new(kit)?;
    let data = t.call(&["status"])?;
    let saved = t.query(
        &["add", "-", "--revision", data["revision"].as_str().unwrap()],
        t.row("external", false)?,
        true,
    )?;
    let id = saved["changes"][0]["id"].as_str().unwrap();
    let args = [
        "start",
        id,
        "--revision",
        saved["revision"].as_str().unwrap(),
    ];
    t.guardian()?;
    let w = t.call(&args)?;
    t.expect_alive(w["pid"].as_u64().unwrap())?;
    t.stop_guardian()?;
    ensure!(
        t.call(&["status"])?["recovery"]["live_pids"] == json!([w["pid"]]),
        "Missing stranded process"
    );
    t.query(&args, V::Null, false)?;
    let finish = t.dir.path().join("finish");
    fs::write(&finish, b"")?;
    until("stranded exit", || {
        t.call(&["status"])
            .is_ok_and(|v| v["recovery"]["blocked"] != true)
    })?;
    fs::remove_file(finish)?;
    let w2 = t.call(&args)?;
    ensure!(w2["instance_id"] != w["instance_id"], "Instance reused");
    t.call(&["stop", id, "--token", w2["token"].as_str().unwrap()])?;
    t.call(&[
        "remove",
        id,
        "--revision",
        saved["revision"].as_str().unwrap(),
    ])?;
    until("guardian idle", || !t.home.join("runtime.json").exists())?;
    println!("PASS guardian loss, child quarantine and fresh restart");
    Ok(())
}

pub fn test(kit: &Path) -> Result<()> {
    super::package::verify(kit)?;
    onboarding(kit)?;
    recovery(kit)?;
    lost_guardian(kit)?;
    #[cfg(unix)]
    install(kit)?;
    Ok(())
}

#[cfg(unix)]
fn install(kit: &Path) -> Result<()> {
    let mut t = Sandbox::new(kit)?;
    let xdg = t.dir.path().join("local data");
    let menu = xdg.join("applications/io.github.syraxius.vramshift.desktop");
    let current = xdg.join("vramshift/current");
    let first = t.call(&["install"])?;
    ensure!(
        menu.is_file() && current.join("VRAMShift").is_file(),
        "Missing installed shortcut or program {first}"
    );
    let copy = t.dir.path().join("other");
    fs::create_dir(&copy)?;
    for item in walkdir::WalkDir::new(kit).min_depth(1) {
        let item = item?;
        let dest = copy.join(item.path().strip_prefix(kit)?);
        if item.file_type().is_dir() {
            fs::create_dir_all(dest)?;
        } else {
            fs::copy(item.path(), dest)?;
        }
    }
    super::package::manifest(&copy, "upgrade-test")?;
    let mut other = Sandbox::new(&copy)?;
    std::mem::swap(&mut other.dir, &mut t.dir);
    other.call(&["install"])?;
    ensure!(
        fs::read(current.join("manifest.json"))? == fs::read(copy.join("manifest.json"))?,
        "Failed upgrade"
    );
    other.call(&["install", "rollback"])?;
    ensure!(
        fs::read(current.join("manifest.json"))? == fs::read(kit.join("manifest.json"))?,
        "Failed rollback"
    );
    other.call(&["install", "unlink"])?;
    ensure!(
        !menu.exists() && current.join("VRAMShift").is_file(),
        "Unlink destroyed installation"
    );
    println!("PASS per-user install, upgrade, rollback and shortcut removal");
    Ok(())
}
