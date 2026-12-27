//! Guardian lifetime, child environment, readiness and CUDA engine identity.
use super::*;
fn basalt(pid: u32, dir: &str) -> Result<u32> {
    let target = fs::canonicalize(Path::new(dir).join("bin/basalt"))?;
    let mut matches = std::collections::BTreeSet::new();
    for task in fs::read_dir(format!("/proc/{pid}/task"))?.flatten() {
        for id in fs::read_to_string(task.path().join("children"))
            .unwrap_or_default()
            .split_whitespace()
        {
            let exe = fs::read_link(format!("/proc/{id}/exe")).ok();
            if exe.as_ref() == Some(&target)
                && fs::read(format!("/proc/{id}/cmdline"))?
                    .split(|b| *b == 0)
                    .nth(1)
                    == Some(b"--serve".as_slice())
            {
                matches.insert(id.parse::<u32>()?);
            }
        }
    }
    ensure!(matches.len() == 1, "Expected one local Basalt engine.");
    Ok(*matches.first().unwrap())
}
pub(crate) fn guard(msg: &str) -> Result<()> {
    let (a, plan, managed, n): (App, groups::Placement, bool, i32) = serde_json::from_str(msg)?;
    ensure!(n > 2, "Missing gate.");
    catalog::validate(&a, false)?;
    let mut cmd = session::command(&a)?;
    if managed {
        cmd.env("GGML_CUDA_ENABLE_UNIFIED_MEMORY", "1");
    } else if a["Adapter"] == "llama" {
        ensure!(
            env::var_os("GGML_CUDA_ENABLE_UNIFIED_MEMORY").is_none(),
            "Remove inherited GGML_CUDA_ENABLE_UNIFIED_MEMORY or select managed mode."
        );
    }
    let parent = std::process::id();

    if plan.multi_host {
        cmd.env("CUDA_VISIBLE_DEVICES", plan.ids.join(","));
    }
    let cpus = planning::affinity(&a)?;
    cmd.env_remove(placement::CPUS)
        .env_remove(placement::LANE)
        .env_remove("VRAMSHIFT_CHECKPOINT")
        .env_remove("VRAMSHIFT_BACKING_FILE")
        .env_remove("VRAMSHIFT_BACKING_FREE_MIB")
        .env("NVSB_ACTIVITY_FD", n.to_string())
        .env("NVSB_ACTIVITY_PORT", catalog::port(&a)?.to_string())
        .env(
            "LD_PRELOAD",
            root()?.join(if managed {
                "build/managed.so"
            } else {
                "build/activity.so"
            }),
        );
    // Only async-signal-safe syscalls between fork and exec. The counter
    // descriptor stays close-on-exec in the parent.
    unsafe {
        cmd.pre_exec(move || {
            if let Some(mask) = cpus {
                let mut set = std::mem::zeroed::<libc::cpu_set_t>();
                for i in 0..64 {
                    if mask & (1u64 << i) != 0 {
                        libc::CPU_SET(i, &mut set);
                    }
                }
                // Reject silent cpuset truncation before executing the target.
                let mut got = std::mem::zeroed::<libc::cpu_set_t>();
                if libc::sched_setaffinity(0, size_of_val(&set), &set) != 0
                    || libc::sched_getaffinity(0, size_of_val(&got), &mut got) != 0
                    || !libc::CPU_EQUAL(&set, &got)
                {
                    return Err(std::io::Error::from_raw_os_error(libc::EINVAL));
                }
            }
            if libc::fcntl(n, libc::F_SETFD, 0) < 0
                || libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) != 0
                || libc::getppid() != parent as i32
            {
                return Err(std::io::Error::from_raw_os_error(libc::ECHILD));
            }
            Ok(())
        });
    }
    let mut child = Owned(cmd.spawn()?);
    unsafe {
        libc::close(n);
    }
    let pid = child.0.id();

    session::ready(pid)?;
    // An orderly stop closes the supervisor's private input pipe. Reap
    // our own app before exiting, even under a PID 1 that never waits.
    // Parent-death signals remain the fallback for an abrupt crash.
    let mut pipe = libc::pollfd {
        fd: libc::STDIN_FILENO,
        events: libc::POLLIN,
        revents: 0,
    };
    while child.0.try_wait()?.is_none() {
        // SAFETY: one live pollfd, valid throughout the call. No other
        // messages are sent on this pipe after the launch description.
        match unsafe { libc::poll(&mut pipe, 1, 250) } {
            -1 => {
                let error = std::io::Error::last_os_error();
                if error.kind() != std::io::ErrorKind::Interrupted {
                    return Err(error.into());
                }
            }
            0 => (),
            _ => return child.close(),
        }
    }
    Ok(())
}

pub(super) struct Guardian {
    process: Owned,
}
impl Guardian {
    pub(super) fn id(&self) -> u32 {
        self.process.0.id()
    }
    pub(super) fn close(&mut self) -> Result<()> {
        self.process.0.stdin.take();
        let start = Instant::now();
        while self.process.0.try_wait()?.is_none() {
            ensure!(
                start.elapsed() < Duration::from_secs(10),
                "Waiting for the app guardian to stop its worker."
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    }
}
impl Drop for Guardian {
    fn drop(&mut self) {
        // Also cover failures between launch and readiness.
        let _ = self.close();
    }
}
impl Worker {
    pub(super) fn alive(&self) -> bool {
        host::started(self.engine) == Some(self.created)
            && host::started(self.pid) == Some(self.born)
            && host::started(self.child.id()).is_some()
    }
    pub(super) fn spawn(a: &App, plan: &groups::Placement) -> Result<Self> {
        ensure!(
            env::var_os("LD_PRELOAD").is_none() && env::var_os("CUDA_INJECTION64_PATH").is_none(),
            "Remove other preload libraries."
        );
        let settings = catalog::env_vars(a, false)?;
        let mode = settings.get("VRAMSHIFT_CHECKPOINT").map(String::as_str);
        let managed = mode == Some("managed");
        let native_peak = if !plan.multi_host && mode.is_none() {
            settings
                .get("VRAMSHIFT_WORKING_SET_MIB")
                .map(|v| v.parse())
                .transpose()?
        } else {
            None
        };
        if managed {
            ensure!(
                !plan.multi_host
                    && a["Adapter"] == "llama"
                    && !settings.contains_key("VRAMSHIFT_BACKING_FILE"),
                "Managed memory requires one Linux GPU and an idle-capable llama.cpp server."
            );
            let (manifest, _) = kit::inventory(&root()?)?;
            ensure!(
                manifest["files"]["build/managed.so"].is_string(),
                "Missing managed activity gate."
            );
        }
        let storage = if mode == Some("stream") {
            Some(std::cell::RefCell::new(checkpoint::Storage::new(
                &settings,
            )?))
        } else {
            None
        };
        let (gate, fd) = Gate::create()?;
        let n = fd.as_raw_fd();
        let mut cmd = Command::new(env::current_exe()?);
        let parent = std::process::id();
        // The launcher is the only parent allowed to supply this shared gate.
        unsafe {
            cmd.pre_exec(move || {
                if libc::fcntl(n, libc::F_SETFD, 0) < 0
                    || libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) != 0
                    || libc::getppid() != parent as i32
                {
                    return Err(std::io::Error::from_raw_os_error(libc::ECHILD));
                }
                Ok(())
            });
        }
        let (process, pid, born) = session::custodian(cmd, &(a, plan, managed, n))?;
        let child = Guardian { process };
        drop(fd);
        let server = server::Server::new(a, pid)?;
        server.ready()?;
        ensure!(
            gate.word(2).load(SeqCst) != 0 && gate.count() > 0,
            "Server bypassed the activity gate."
        );
        if managed {
            ensure!(
                gate.word(3).load(SeqCst) == 1,
                "Managed allocation was not observed or the driver lacks concurrent access."
            );
        }
        let engine = if a["Adapter"] == "basalt" {
            basalt(pid, &a["Folder"])?
        } else {
            pid
        };
        let created = host::started(engine).context("Worker exited during launch")?;
        Ok(Self {
            child,
            pid,
            born,
            plan: plan.clone(),
            gate,
            native_peak,
            storage,
            managed,
            server,
            engine,
            created,
            rank: a["Rank"].parse()?,
            baseline: 0,
            pending: None,
            preempt: a.get("LinuxPreempt").is_some_and(|v| v == "true")
                && a["Adapter"] == "comfy"
                && a["Standalone"] == "false",
            resume: false,
        })
    }
}
