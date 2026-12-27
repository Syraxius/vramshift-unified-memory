//! One supervisor per profile retains the live inventory and manages custodians.
//! Commands and replies use atomic renames in the user's private profile. The
//! nonce targets one supervisor lifetime and no child action is replayed.
use super::*;
use catalog::App;
use groups::{Change, Notice, Service};
use std::collections::BTreeMap;
use std::process::Child;
use std::thread::sleep;

pub fn log(path: impl AsRef<Path>) -> Result<fs::File> {
    Ok(fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?)
}
pub fn legacy() -> Result<()> {
    let home = data()?;
    let path = home.join(if cfg!(windows) {
        "logs/nvsb-session.json"
    } else {
        "live.json"
    });
    if path.try_exists()? {
        let v = read_json(&path)?;
        if let Some(pid) = v["broker"].as_u64() {
            ensure!(
                host::started(pid as u32).is_none(),
                "An earlier controller is active. Finish that session first."
            )
        }
    }
    #[cfg(windows)]
    if home.join("logs").is_dir() {
        for f in fs::read_dir(home.join("logs"))?.flatten() {
            let s = f.file_name();
            let s = s.to_string_lossy();
            if s.starts_with("direct-") && s.ends_with(".json") {
                if let Some(pid) = read_json(&f.path())?["pid"].as_u64() {
                    ensure!(
                        host::started(pid as u32).is_none(),
                        "Stop standalone apps in the previous launcher first."
                    )
                }
            }
        }
    }
    Ok(())
}
// A lost supervisor cannot authenticate old control requests or reconstruct
// CUDA state. Preserve evidence of the loss and never adopt or kill a PID.
fn stranded(v: &V, started: impl Fn(u32) -> Option<u64>) -> V {
    let mut pending = Vec::new();
    let mut affected = 0;
    for w in v["instances"]
        .as_object()
        .into_iter()
        .flat_map(|m| m.values())
    {
        affected += 1;
        for (pid, stamp) in [("pid", "worker_created"), ("engine_pid", "engine_created")] {
            if let Some(id) = w[pid].as_u64().and_then(|n| u32::try_from(n).ok()) {
                if let Some(now) = started(id) {
                    if w[stamp].as_u64().is_none_or(|expected| expected == now) {
                        pending.push(id);
                    }
                }
            }
        }
    }
    pending.sort_unstable();
    pending.dedup();
    let mut empty = json!({"instances":{},"transfers":[]});
    if affected != 0 {
        empty["recovery"] =
            json!({"affected":affected, "live_pids":pending,"blocked":!pending.is_empty()});
        empty["warning"] = if pending.is_empty() {
            json!("Previous session ended unexpectedly. Check saved outputs before starting again. Jobs were not retried.")
        } else {
            json!(format!("Supervisor lost. Check previous processes {pending:?} and close them when safe before relaunching. No job was retried."))
        };
    }
    empty
}

pub(crate) fn can_restart(v: &V) -> Result<()> {
    ensure!(
        v["recovery"]["blocked"] != true,
        "Previous workers are still present. Check recovery.live_pids in status before restarting."
    );
    Ok(())
}

pub fn snapshot() -> Result<V> {
    let path = data()?.join("runtime.json");
    if path.try_exists()? {
        let v = read_json(&path)?;
        if let (Some(pid), Some(created)) = (v["pid"].as_u64(), v["created"].as_u64()) {
            if host::started(pid as u32) == Some(created) {
                return Ok(v);
            }
        }
        legacy()?;
        return Ok(stranded(&v, host::started));
    }
    legacy()?;
    Ok(json!({"instances":{},"transfers":[],"recovery":recovery::history()}))
}
pub fn request(cmd: &V) -> Result<V> {
    let _serial = lock("requests.lock")?;
    let dir = data()?;
    let mut state = snapshot()?;
    if state["session"].is_null() {
        can_restart(&state)?;
        ensure!(cmd["op"] == "start", "Session ended. Refresh status.");
        drop(automatic::exclusive()?);
        let log = log(dir.join("runtime.log"))?;
        let mut launch = Command::new(env::current_exe()?);
        launch.current_dir(root()?);
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            launch.process_group(0);
        }
        let mut child = silent(launch.arg("--guardian"))
            .stdin(Stdio::null())
            .stdout(log.try_clone()?)
            .stderr(log)
            .spawn()?;
        for _ in 0..200 {
            sleep(Duration::from_millis(25));
            state = snapshot()?;
            if state["session"].is_string() {
                break;
            }
            ensure!(
                child.try_wait()?.is_none(),
                "Controller exited during startup."
            );
        }
    }
    ensure!(
        state["protocol"] == vramshift_contracts::PROTOCOL,
        "Finish the older supervisor session with its matching controller."
    );
    let nonce = state["session"]
        .as_str()
        .context("Controller startup timed out.")?;
    ensure!(
        cmd["checkpoint"].is_null() || state["checkpoint_protocol"] == 1,
        "Finish the previous session before using a checkpoint."
    );
    ensure!(
        cmd["pair"].is_null() || state["pair_protocol"] == 1,
        "Finish the previous session before using a pair study."
    );
    ensure!(
        cmd["lanes"] != true || state["lane_protocol"] == 1,
        "Finish the previous session before using GPU lanes."
    );
    let ticket = uid();
    let mut mail = cmd.clone();
    mail["protocol"] = json!(vramshift_contracts::PROTOCOL);
    mail["session"] = json!(nonce);
    mail["ticket"] = json!(&ticket);
    mail["permit"] = state["permit"].clone();
    let file = dir.join("request.json");
    let reply = dir.join("reply.json");
    ensure!(
        !file.try_exists()?,
        "Controller is processing another command."
    );
    catalog::atomic(&file, &serde_json::to_vec(&mail)?)?;
    let start = Instant::now();
    loop {
        // The last receipt is published with the new state. A blocked reply
        // file must not make the client repeat a successful Start or Stop.
        let fresh = snapshot()?;
        let msg = if fresh["receipt"]["ticket"] == ticket {
            Some(fresh["receipt"].clone())
        } else {
            read_json(&reply).ok().filter(|v| v["ticket"] == ticket)
        };
        if let Some(v) = msg {
            if let Some(s) = v["error"].as_str() {
                bail!("{s}")
            }
            return Ok(v["result"].clone());
        }
        ensure!(
            start.elapsed().as_secs() < 780,
            "Command outcome unknown. Refresh before retrying."
        );
        ensure!(
            fresh["session"] == nonce,
            "Session changed. Refresh status."
        );
        sleep(Duration::from_millis(30));
    }
}

pub fn command(a: &App) -> Result<Command> {
    let mut cmd = Command::new(&a["File"]);
    #[cfg(unix)]
    {
        cmd.args(shlex::split(&a["Arguments"]).context("Unbalanced quotes in arguments.")?);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.raw_arg(&a["Arguments"]);
    }
    let file = log(data()?.join(format!("{}.log", a["Id"])))?;
    cmd.current_dir(&a["Folder"])
        .env_remove("VRAMSHIFT_RESUME_FILE")
        .env_remove("VRAMSHIFT_RESUME_SHA256")
        .envs(catalog::env_vars(a, true)?)
        .envs(recovery::app_environment(a))
        .stdin(Stdio::null())
        .stdout(file.try_clone()?)
        .stderr(file);
    #[cfg(target_os = "linux")]
    if catalog::env_vars(a, false)?.contains_key("VRAMSHIFT_ALLOCATOR") {
        ensure!(
            env::var_os("LD_PRELOAD").is_none() && env::var_os("CUDA_INJECTION64_PATH").is_none(),
            "Remove other preload libraries."
        );
        let base = root()?;
        let library = base.join("build/allocator.so");
        let path = library.to_str().context("Invalid preload path.")?;
        ensure!(
            !path.contains([' ', ':', '\t', '\n'])
                && kit::inventory(&base)?.0["files"]["build/allocator.so"].is_string(),
            "Install the verified allocator kit in a path without spaces or colons."
        );
        cmd.env("LD_PRELOAD", path);
    }
    silent(&mut cmd);
    Ok(cmd)
}
/// Dedicated managed app custodian. The scheduler never inherits its IPC.
/// Transfer settings over private stdin, never process arguments or files.
pub fn custodian(mut cmd: Command, spec: &impl serde::Serialize) -> Result<(Owned, u32, u64)> {
    use std::io::BufRead;
    let payload = serde_json::to_string(spec)?;
    ensure!(payload.len() < LIMIT, "Launch description too large.");
    let mut guard = Owned(
        silent(cmd.arg("--app-guardian"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?,
    );
    writeln!(guard.0.stdin.as_mut().unwrap(), "{payload}")?;
    let mut reader = guard.0.stdout.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new().spawn(move || {
        // Do not read ahead into the following CUDA control messages.
        let mut hello = String::new();
        if std::io::BufReader::with_capacity(1, &mut reader)
            .take(80)
            .read_line(&mut hello)
            .is_ok()
        {
            let _ = tx.send((hello, reader));
        }
    })?;
    let (hello, reader) = rx
        .recv_timeout(Duration::from_secs(30))
        .context("App guardian timed out.")?;
    guard.0.stdout = Some(reader);
    let (pid, stamp): (u32, u64) = serde_json::from_str(&hello)
        .context("App guardian failed to launch. Check the app log.")?;
    ensure!(
        host::started(pid) == Some(stamp),
        "Worker identity changed during launch."
    );
    Ok((guard, pid, stamp))
}
pub fn ready(pid: u32) -> Result<()> {
    let stamp = host::started(pid).context("App exited during launch.")?;
    writeln!(std::io::stdout(), "{}", json!([pid, stamp]))?;
    Ok(())
}

pub struct Owned(pub Child);
impl Owned {
    pub fn close(&mut self) -> Result<()> {
        if self.0.try_wait()?.is_none() {
            self.0.kill()?;
            self.0.wait()?;
        }
        Ok(())
    }
}
impl Drop for Owned {
    fn drop(&mut self) {
        let _ = self.close();
    }
}
/// Preserve a monotone cursor when the public activity window drops old
/// records. The stack checker still verifies the server identities separately.
pub fn record_transfer(state: &mut V, mut event: V) {
    let events = state["transfers"].as_array_mut().unwrap();
    let seq = events
        .last()
        .and_then(|e| e["sequence"].as_u64())
        .unwrap_or(0);
    event["sequence"] = json!(seq.saturating_add(1));
    events.push(event);
    events.drain(..events.len().saturating_sub(64));
}

struct Supervisor {
    state: V,
    direct: BTreeMap<String, Owned>,
    engine: Service,
    pending: Option<(String, String, &'static str)>,
    router_lost: bool,
}
impl Supervisor {
    fn apply(&mut self, q: &V) -> Result<Option<V>> {
        ensure!(
            q["protocol"] == vramshift_contracts::PROTOCOL,
            "Incompatible control protocol."
        );
        ensure!(self.pending.is_none(), "Another command is pending.");
        let ticket = q["ticket"].as_str().context("Missing ticket.")?;
        let id = q["id"].as_str().context("Missing row.")?;
        if q["op"] == "stop" {
            let (key, instance) = self.state["instances"]
                .as_object()
                .unwrap()
                .iter()
                .find(|(_, v)| v["row"] == id)
                .context("Instance no longer exists.")?;
            let key = key.clone();
            ensure!(
                q["token"].is_string() && instance["token"] == q["token"],
                "Stale stop request."
            );
            if let Some(c) = self.direct.get_mut(&key) {
                c.close()?;
                self.direct.remove(&key);
            } else {
                ensure!(!self.router_lost, "Device router unavailable.");
                self.engine.submit(ticket, Change::Stop(key))?;
                self.pending = Some((ticket.into(), id.into(), "stopped"));
                return Ok(None);
            }
            self.state["instances"]
                .as_object_mut()
                .unwrap()
                .remove(&key);
            recovery::resolved(&mut self.state, &format!("app:{id}"), "stopped");
            return Ok(Some(json!(true)));
        }
        ensure!(q["op"] == "start", "Invalid operation.");
        let mut a = {
            let _guard = lock("catalog.lock")?;
            let rows = catalog::load(&data()?)?;
            ensure!(
                q["revision"] == catalog::revision(&rows),
                "Settings changed. Refresh status."
            );
            catalog::get(&rows, id)?.clone()
        };
        catalog::validate(&a, false)?;
        recovery::attach(&mut a, &q["checkpoint"])?;
        let key = catalog::binding(&a)?;
        let live = self.state["instances"].as_object().unwrap();
        ensure!(
            !live.contains_key(&key)
                && !live.values().any(|i| i["row"] == id)
                && !host::listeners()?.contains(&catalog::port(&a)?),
            "App or port already in use."
        );
        let instance = if a["Standalone"] == "true" {
            let child = Owned(command(&a)?.spawn()?);
            let v = groups::info(&a, child.0.id())?;
            self.direct.insert(key.clone(), child);
            v
        } else {
            ensure!(!self.router_lost, "Device router unavailable.");
            host::ensure_idle_lab()?;
            let study: Option<concurrent::Study> =
                serde_json::from_value(q["pair"].clone()).context("Invalid pair study.")?;
            self.engine
                .submit(ticket, Change::Start(a, study.map(Box::new)))?;
            self.pending = Some((ticket.into(), id.into(), "restarted"));
            return Ok(None);
        };
        self.state["instances"][&key] = instance.clone();
        recovery::resolved(&mut self.state, &format!("app:{id}"), "restarted");
        Ok(Some(instance))
    }

    fn merge(&mut self, r: groups::RoutingReport) {
        let rows = self.state["instances"].as_object_mut().unwrap();
        rows.retain(|_, v| v["adapter"] == "standalone");
        rows.extend(r.workers.rows);
        self.state["owner"] = match r.owners.as_slice() {
            [key] => json!(key),
            _ => V::Null,
        };
        self.state["owners"] = json!(r.owners);
        self.state["adaptive"] = r.adaptive;
        self.state["pending_operations"] = json!(r.pending);
        if let Some(message) = r.workers.warning {
            self.state["warning"] = json!(message);
        }
        #[cfg(windows)]
        {
            self.state["controller"] = json!(r.workers.controller);
            self.state["telemetry"] = r.workers.telemetry;
        }
        for notice in r.workers.events {
            match notice {
                Notice::Transfer(v) => record_transfer(&mut self.state, v),
                Notice::Recovery {
                    scope,
                    code,
                    phase: Some(phase),
                } => recovery::event(&mut self.state, &scope, code, phase),
                Notice::Recovery {
                    scope,
                    code,
                    phase: None,
                } => recovery::resolved(&mut self.state, &scope, code),
            }
        }
    }

    fn collect(&mut self) -> Result<bool> {
        let mut changed = false;
        while let Some(update) = self.engine.poll()? {
            if let Some((ticket, _)) = &update.receipt {
                ensure!(
                    self.pending.as_ref().is_some_and(|p| p.0 == *ticket),
                    "Unexpected router receipt."
                );
            }
            self.merge(update.report);
            changed = true;
            if let Some((ticket, result)) = update.receipt {
                let (_, id, code) = self.pending.take().unwrap();
                self.state["receipt"] = match result {
                    Ok(v) => {
                        recovery::resolved(&mut self.state, &format!("app:{id}"), code);
                        json!({"ticket":ticket,"result":v})
                    }
                    Err(e) => json!({"ticket":ticket,"error":e.to_string()}),
                };
                self.state
                    .as_object_mut()
                    .unwrap()
                    .remove("pending_command");
                break;
            }
        }
        Ok(changed)
    }
    fn consume(&mut self, q: &V) -> Option<V> {
        if q["session"] != self.state["session"] || !q["ticket"].is_string() {
            return None;
        }
        if self.state["receipt"]["ticket"] == q["ticket"] {
            return Some(self.state["receipt"].clone());
        }
        if !q["permit"].is_string() || self.state["permit"] != q["permit"] {
            return Some(json!({"ticket":q["ticket"],"error":"Stale command. Refresh status."}));
        }
        // Consume before any external action. Even failed actions can have
        // side effects. A replacement guardian starts with a new nonce.
        self.state["permit"] = json!(uid());
        let reply = match self.apply(q) {
            Ok(None) => {
                self.state["pending_command"] = json!({"operation":q["op"],"row":q["id"]});
                return None;
            }
            Ok(Some(r)) => json!({"ticket":q["ticket"],"result":r}),
            Err(e) => json!({"ticket":q["ticket"],"error":e.to_string()}),
        };
        self.state["receipt"] = reply.clone();
        Some(reply)
    }

    fn receive(&mut self, request: &Path, home: &Path) -> Result<bool> {
        if !request.try_exists()? {
            return Ok(false);
        }
        let meta = request.symlink_metadata()?;
        ensure!(meta.is_file(), "Expected a regular command file.");
        let data = read_limited(request);
        // Transient file access failures leave the request in place.
        if let Err(ref e) = data {
            if e.is::<std::io::Error>() {
                bail!("Cannot read command file.")
            }
        }
        fs::remove_file(request)?;
        let q = data.ok().and_then(|b| serde_json::from_slice::<V>(&b).ok());
        let Some(q) = q.filter(|v| v["ticket"].as_str().is_some_and(|s| s.len() <= 128)) else {
            recovery::event(&mut self.state, "commands", "invalid_request", "notice");
            return Ok(true);
        };
        if let Some(reply) = self.consume(&q) {
            scheduler::monitor(&mut self.state, true);
            self.publish()?;
            catalog::atomic(&home.join("reply.json"), &serde_json::to_vec(&reply)?)?;
        } else if self.pending.is_some() {
            self.publish()?;
        }
        Ok(true)
    }
    // Each tick consumes driver reports before publishing a response or
    // accepting the next mutation. Neither a failed report nor an expired
    // planner request grants permission to repeat a native operation.
    fn observe(&mut self) -> (bool, bool) {
        let direct = self.direct.len();
        self.direct.retain(|key, c| {
            if matches!(c.0.try_wait(), Ok(Some(_))) {
                recovery::worker(&mut self.state, key, "worker_exited", "intervention");
                self.state["instances"].as_object_mut().unwrap().remove(key);
                false
            } else {
                true
            }
        });
        let pending = self.pending.is_some();
        let mut changed = self.direct.len() != direct;
        if !self.router_lost {
            match self.collect() {
                Ok(updated) => changed |= updated,
                Err(e) => {
                    changed = true;
                    self.state
                        .as_object_mut()
                        .unwrap()
                        .remove("pending_command");
                    self.router_lost = true;
                    self.state["warning"] = json!(e.to_string());
                    recovery::event(&mut self.state, "router", "router_lost", "intervention");
                    if let Some((ticket, _, _)) = self.pending.take() {
                        self.state["receipt"] = json!({"ticket":ticket,"error":"Unknown device outcome. Check recovery status."});
                    }
                }
            }
        }
        let completed = pending && self.pending.is_none();
        changed |= scheduler::monitor(&mut self.state, changed);
        (changed, completed)
    }
    fn publish(&self) -> Result<()> {
        catalog::atomic(
            &data()?.join("runtime.json"),
            &serde_json::to_vec(&self.state)?,
        )
    }
}
pub fn serve() -> Result<()> {
    let home = data()?;
    let life = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .truncate(false)
        .create(true)
        .open(home.join("guardian.lock"))?;
    life.try_lock().context("Another supervisor is running.")?;
    let _lease = automatic::exclusive()?;
    let previous = snapshot()?;
    ensure!(previous["session"].is_null(), "Active supervisor identity.");
    can_restart(&previous)?;
    let request = home.join("request.json");
    if request.exists() {
        fs::remove_file(&request)?;
    }
    let pid = std::process::id();
    let nonce = uid();
    let state = json!({"protocol":vramshift_contracts::PROTOCOL,"lane_protocol":1,"pair_protocol":1,"checkpoint_protocol":1,"recovery":recovery::history(),"permit":uid(),"pid":pid,"session":nonce,"created":host::started(pid).context("Missing supervisor identity")?,"instances":{},"transfers":[],"owner":null,"warning":""});
    let mut s = Supervisor {
        state,
        direct: BTreeMap::new(),
        engine: Service::launch()?,
        pending: None,
        router_lost: false,
    };
    scheduler::start()?;
    scheduler::monitor(&mut s.state, true);
    s.publish()?;
    let mut flush = None;
    let mut blocked = None;
    let mut idle = Instant::now();
    loop {
        let (changed, completed) = s.observe();
        if (changed || flush.is_some()) && flush.is_none_or(|time| Instant::now() >= time) {
            if s.publish().is_err() {
                recovery::event(&mut s.state, "storage", "status_unavailable", "recovering");
                flush = Some(Instant::now() + Duration::from_millis(500));
            } else {
                let dirty = s.state["recovery"]["active"]["storage"].is_object();
                recovery::resolved(&mut s.state, "storage", "status_recovered");
                flush = dirty.then(Instant::now);
                if completed
                    && catalog::atomic(
                        &home.join("reply.json"),
                        &serde_json::to_vec(&s.state["receipt"])?,
                    )
                    .is_err()
                {
                    recovery::event(&mut s.state, "mailbox", "mailbox_unavailable", "recovering");
                    blocked = Some(Instant::now() + Duration::from_millis(500));
                    flush = Some(Instant::now());
                }
            }
        }
        // Never let a damaged mailbox unwind live process owners. Stop
        // accepting mutations while the authoritative view cannot be saved.
        if s.pending.is_none()
            && flush.is_none()
            && blocked.is_none_or(|time| Instant::now() >= time)
        {
            let seq = s.state["recovery"]["sequence"].clone();
            match s.receive(&request, &home) {
                Ok(true) => {
                    idle = Instant::now();
                    blocked = None;
                    recovery::resolved(&mut s.state, "mailbox", "mailbox_recovered");
                }
                Ok(false) => {
                    blocked = None;
                    if s.state["recovery"]["active"]["mailbox"].is_object()
                        && !home.join("reply.json").is_dir()
                    {
                        recovery::resolved(&mut s.state, "mailbox", "mailbox_recovered");
                    }
                }
                Err(_) => {
                    recovery::event(&mut s.state, "mailbox", "mailbox_unavailable", "recovering");
                    blocked = Some(Instant::now() + Duration::from_millis(500));
                }
            }
            if blocked.is_some() || seq != s.state["recovery"]["sequence"] {
                flush = Some(Instant::now())
            }
        }
        if s.pending.is_some() || !s.state["instances"].as_object().unwrap().is_empty() {
            idle = Instant::now()
        }
        if idle.elapsed() > Duration::from_secs(4) && flush.is_none() && blocked.is_none() {
            let guard = fs::OpenOptions::new()
                .write(true)
                .read(true)
                .open(home.join("requests.lock"))?;
            if guard.try_lock().is_ok() {
                if s.state["recovery"]["events"].is_array() {
                    catalog::atomic(
                        &home.join("recovery.json"),
                        &serde_json::to_vec(&s.state["recovery"])?,
                    )?;
                }
                scheduler::shutdown();
                fs::remove_file(home.join("runtime.json"))?;
                break;
            }
        }
        sleep(Duration::from_millis(15));
    }
    Ok(())
}

#[test]
fn lost_supervisor_rejects_live_worker_but_never_adopts_reused_pid() {
    let stale = json!({"session":"old","instances":{"one":{"pid":40,"worker_created":17,
        "engine_pid":50,"engine_created":18,"token":"private"}}});
    for id in [40, 50] {
        let state = stranded(&stale, |p| {
            (p == id).then_some(if id == 40 { 17 } else { 18 })
        });
        assert!(can_restart(&state).is_err());
        assert_eq!(state["instances"], json!({}));
        assert_eq!(state["recovery"]["live_pids"], json!([id]));
        assert!(!state.to_string().contains("private"));
    }
    let reused = stranded(&stale, |_| Some(19));
    assert!(can_restart(&reused).is_ok());
    assert_eq!(reused["recovery"]["affected"], 1);
    assert!(
        can_restart(&stranded(&json!({"instances":{"old":{"pid":40}}}), |_| {
            Some(1)
        }))
        .is_err()
    );
    assert!(stranded(&json!({}), |_| None)["recovery"].is_null());
}
