//! A fresh process tree per arm. No installed rules, host plugin or saved profile.
use super::*;
use crate::stack::{api, check_graph, frames, wait_receipt};
use std::{
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    process::{Child, Stdio},
    thread,
    time::{Duration, Instant},
};

pub(crate) mod overlap;
pub(crate) mod wan;

#[derive(Clone, Copy)]
enum Prompt<'a> {
    Queue(&'a str),
    Wan480(&'a str),
}

struct Service(Child, u16, u64);

// Restrict the Windows control to the disposable process we launched.
// Check it again after the measurement rather than assuming it stuck.
#[cfg(windows)]
fn gpu_priority(child: &Child, set: bool) -> Result<()> {
    use std::os::windows::io::{AsRawHandle, RawHandle};
    #[link(name = "gdi32")]
    extern "system" {
        fn D3DKMTSetProcessSchedulingPriorityClass(handle: RawHandle, class: i32) -> i32;
        fn D3DKMTGetProcessSchedulingPriorityClass(handle: RawHandle, class: *mut i32) -> i32;
    }
    const ABOVE_NORMAL: i32 = 3;
    let mut actual = -1;
    // SAFETY: Child owns a live process handle throughout. The query
    // writes one D3DKMT_SCHEDULINGPRIORITYCLASS into a local integer.
    unsafe {
        let handle = child.as_raw_handle();
        if set {
            ensure!(
                D3DKMTSetProcessSchedulingPriorityClass(handle, ABOVE_NORMAL) == 0,
                "Cannot set the Windows GPU priority"
            );
        }
        ensure!(
            D3DKMTGetProcessSchedulingPriorityClass(handle, &mut actual) == 0
                && actual == ABOVE_NORMAL,
            "Unexpected Windows GPU priority"
        );
    }
    Ok(())
}

fn timing(mode: &str) -> bool {
    matches!(mode, "observe" | "once" | "driver" | "managed" | "pressure")
}
fn enrolled(mode: &str, a: &V) -> bool {
    if timing(mode) && a["scheduling"]["mode"] != mode {
        return false;
    }
    if mode == "pressure" && !a["scheduling"]["pressure"].is_object() {
        return false;
    }
    if timing(mode) && mode != "managed" {
        return a["memory_owner"] == "driver"
            && a["turns"] == 0
            && a["admission"].is_null()
            && a["state"] == "active";
    }
    a["turns"].as_u64().is_some_and(|n| n > 0)
        && matches!(a["state"].as_str(), Some("active" | "parked"))
        && a["memory_owner"] != "driver"
        && (!matches!(mode, "elastic" | "managed") || a["admission"]["policy"] == "elastic")
        && (mode == "managed" || a["scheduling"].is_null())
}
impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
impl Service {
    fn verify(&self, managed: bool) -> Result<()> {
        let pid = self.0.id();
        vramshift_platform::require_endpoint(pid, self.2, self.1)?;
        // Check actual mappings as well as environment and private inventory.
        #[cfg(target_os = "linux")]
        let modules = fs::read_to_string(format!("/proc/{pid}/maps"))?;
        #[cfg(windows)]
        let modules = {
            let script = format!("(Get-Process -Id {pid} -ErrorAction Stop).Modules.FileName");
            let output = Command::new("powershell.exe")
                .args(["-NoProfile", "-NonInteractive", "-Command", &script])
                .output()?;
            ensure!(output.status.success());
            String::from_utf8_lossy(&output.stdout).to_lowercase()
        };
        #[cfg(any(target_os = "linux", windows))]
        {
            #[cfg(windows)]
            let driver = "nvcuda.dll";
            #[cfg(target_os = "linux")]
            let driver = "libcuda.so";
            ensure!(modules.contains(driver), "CUDA driver absent");
            let worker = modules.lines().any(|l| {
                l.contains("vramshift-auto")
                    || l.contains("nvsb") && l.contains(".dll")
                    || l.contains("/build/cuda/")
                    || l.contains("vramshift.dll")
            });
            ensure!(worker == managed, "Unexpected worker mapping");
        }
        Ok(())
    }
}
struct Profile {
    work: tempfile::TempDir,
    ctl: PathBuf,
    enabled: V,
    mode: String,
    static_vram: bool,
    uvm: bool,
    recall: bool,
}
impl Profile {
    fn command(&self, exe: &Path) -> Command {
        let mut c = Command::new(exe);
        for name in ["LOCALAPPDATA", "XDG_CONFIG_HOME"] {
            c.env(name, self.work.path());
        }
        for name in [
            "CUDA_INJECTION64_PATH",
            "LD_PRELOAD",
            "NVSB_ACTIVITY_FD",
            "VRAMSHIFT_ADAPTIVE",
            "VRAMSHIFT_POOL_TRIAL",
            "GGML_CUDA_ENABLE_UNIFIED_MEMORY",
            "VRAMSHIFT_ELASTIC",
            "VRAMSHIFT_PHASES",
            "VRAMSHIFT_RECALL",
        ] {
            c.env_remove(name);
        }
        c.env_remove("LD_LIBRARY_PATH");
        c
    }
    fn call(&self, action: &[&str]) -> Result<V> {
        let out = self.command(&self.ctl).args(action).output()?;
        let v: V = serde_json::from_slice(&out.stdout)?;
        ensure!(
            out.status.success() && v["protocol"] == PROTOCOL,
            "Controller failure {}",
            v["error"]
        );
        Ok(v["result"].clone())
    }
    fn new(kit: &Path, mode: &str, static_vram: bool, uvm: bool, recall: bool) -> Result<Self> {
        let mut p = Self {
            work: tempfile::tempdir()?,
            ctl: kit.join(format!("vramshiftctl{}", env::consts::EXE_SUFFIX)),
            enabled: V::Null,
            mode: mode.into(),
            static_vram,
            uvm,
            recall,
        };
        if !matches!(mode, "native" | "priority") {
            p.enabled = p.call(&["auto", "enable", "--session"])?;
        }
        Ok(p)
    }
    fn launch(&self, exe: &Path, args: &[&str], comfy: bool) -> Result<Service> {
        let port = TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
        let log = self.work.path().join(format!("{port}.log"));
        let file = fs::File::create(&log)?;
        let mut c = self.command(exe);
        let mut search = vec![];
        if !self.enabled.is_null() {
            c.env(
                "CUDA_INJECTION64_PATH",
                self.enabled["library"].as_str().context("Missing worker")?,
            );
            if let Some(driver) = self.enabled["driver_dir"].as_str() {
                search.push(PathBuf::from(driver));
            }
            if self.mode == "pool" {
                c.env("VRAMSHIFT_POOL_TRIAL", "1");
            }
            if self.mode == "elastic" {
                c.env("VRAMSHIFT_ELASTIC", "1");
            }
            if timing(&self.mode) {
                c.env("VRAMSHIFT_PHASES", &self.mode);
            }
            if self.mode == "adaptive" || self.mode == "pool" {
                c.env("VRAMSHIFT_ADAPTIVE", "1");
            }
        }
        search.push(exe.parent().context("Absolute path required")?.to_owned());
        if !comfy {
            if self.recall {
                c.env("VRAMSHIFT_RECALL", "1");
            }
            if self.uvm {
                c.env("GGML_CUDA_ENABLE_UNIFIED_MEMORY", "1");
            }
            if let Some(paths) = env::var_os("LD_LIBRARY_PATH") {
                search.extend(
                    env::split_paths(&paths)
                        .filter(|p| p.is_absolute() && !p.join("libcuda.so.1").is_file()),
                );
            }
        }
        c.env("LD_LIBRARY_PATH", env::join_paths(search)?);
        c.args(args).args(["--port", &port.to_string()]);
        if comfy {
            c.arg("--base-directory").arg(self.work.path());
            c.args(["--offline", "--preview-method", "none"]);
            c.env("PYTHONDONTWRITEBYTECODE", "1");
            if self.static_vram {
                c.args([
                    "--disable-cuda-malloc",
                    "--disable-dynamic-vram",
                    "--disable-async-offload",
                    "--disable-pinned-memory",
                ]);
                c.env("PYTORCH_CUDA_ALLOC_CONF", "backend:native");
            }
        }
        let child = c
            .stdin(Stdio::null())
            .stdout(file.try_clone()?)
            .stderr(file)
            .spawn()?;
        let mut service = Service(child, port, 0);
        service.2 =
            vramshift_platform::started(service.0.id()).context("Process identity unavailable")?;
        let start = Instant::now();
        loop {
            if service.0.try_wait()?.is_some() || start.elapsed() > Duration::from_secs(150) {
                let data = fs::read(&log)?;
                bail!(
                    "Worker unavailable. {}",
                    String::from_utf8_lossy(&data[data.len().saturating_sub(500)..])
                )
            }
            if TcpStream::connect(("127.0.0.1", port)).is_ok()
                && vramshift_platform::require_endpoint(service.0.id(), service.2, port).is_ok()
                && api(port, if comfy { "queue" } else { "health" }, None).is_ok()
            {
                break;
            }
            thread::sleep(Duration::from_millis(150));
        }
        if !comfy {
            #[cfg(windows)]
            if self.mode == "priority" {
                gpu_priority(&service.0, true)?;
            }
            ensure!(
                String::from_utf8_lossy(&fs::read(log)?)
                    .lines()
                    .any(|l| l.contains("CUDA0") && l.contains("buffer")),
                "No device buffers"
            );
        }
        Ok(service)
    }
    fn observations(&self, services: &[&Service]) -> Result<Vec<V>> {
        let managed = !self.enabled.is_null();
        #[cfg(windows)]
        if self.mode == "priority" {
            gpu_priority(&services[0].0, false)?;
        }
        for s in services {
            s.verify(managed)?;
        }
        let status = self.call(&["auto", "status"])?;
        let apps = status["apps"].as_array().context("Missing apps")?;
        ensure!(
            apps.len() == if managed { services.len() } else { 0 },
            "Enrollment mismatch: {apps:?}"
        );
        let mut states = vec![];
        if managed {
            for (index, s) in services.iter().enumerate() {
                let a = apps
                    .iter()
                    .find(|a| a["pid"] == s.0.id())
                    .context("Missing worker")?;
                ensure!(
                    a["worker_matches"] == true
                        && a["started"].as_str().and_then(|v| v.parse::<u64>().ok()) == Some(s.2)
                        && enrolled(&self.mode, a),
                    "Invalid participation {a}"
                );
                if self.uvm && index == 0 {
                    ensure!(
                        a["scheduling"]["managed_allocations"]
                            .as_u64()
                            .is_some_and(|n| n > 0),
                        "The LLM did not report a successful cuMemAllocManaged call"
                    );
                }
                states.push(
                    json!({"state":a["state"],"turns":a["turns"],"admission":a["admission"],
                    "memory_owner":a["memory_owner"],"scheduling":a["scheduling"]}),
                );
            }
        }
        Ok(states)
    }
}

const PROMPTS: [&str; 4] = [
    "Review a bounded queue for deadlocks.",
    "Propose a patch for a missed notification.",
    "Write a regression test for a full queue.",
    "Document the cancellation semantics.",
];
const TASK:&str = "A queue stores requests as (id, cost) in arrival order. submit rejects duplicate IDs. start(budget) checks only the head and returns None if its cost exceeds the budget. A running request consumes its cost until finish(id) removes it. There are three producers and two workers. They share one mutex and condition variable. finish wakes one worker and submit wakes both. The scheduler may receive requests that never fit. ";
// A reproducible, genuinely long prefill. Never send files from the user's workspace.
const REVIEW: &str = concat!(
    "Review this CUDA scheduler for lock ordering and missed wakeups.\n",
    include_str!("../../experiment/auto_pair.h"),
    include_str!("../../experiment/auto_window_policy.h"),
    include_str!("../../experiment/auto_elastic.h"),
    include_str!("../../experiment/auto_readers.h"),
    include_str!("../../experiment/checkpoint_linux.h"),
    include_str!("../../experiment/checkpoint.h"),
    include_str!("../../experiment/auto_linux.c"),
    "\nHow should the scheduler deal with a stalled worker? "
);
fn reply(port: u16, index: usize, slot: usize, clock: Instant, task: Prompt<'_>) -> Result<V> {
    let full = matches!(task, Prompt::Wan480(_));
    let prompt = match task {
        Prompt::Wan480(text) => text.to_owned(),
        Prompt::Queue(text) => format!("{text}{} Give concrete examples.", PROMPTS[index]),
    };
    let mut body = json!({"prompt":prompt,"id_slot":slot,"temperature":0,"seed":if full {42} else {17},"n_predict":128,"ignore_eos":true,"cache_prompt":false,"stream":true});
    if full {
        body["return_tokens"] = json!(true);
    }
    let mut token_ids = Vec::<u64>::new();
    let mut child = Command::new("curl")
        .args([
            "-q",
            "-NfsS",
            "--noproxy",
            "*",
            "--max-time",
            if full { "600" } else { "180" },
            "-H",
            "Content-Type: application/json",
            "--data-binary",
            "@-",
            &format!("http://127.0.0.1:{port}/completion"),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut evaluated = 0;
    let mut first = None;
    let mut previous = None;
    let mut longest_gap = 0;
    let mut content = String::new();
    let mut tokens = 0;
    let result = (|| -> Result<()> {
        child
            .stdin
            .take()
            .unwrap()
            .write_all(body.to_string().as_bytes())?;
        for line in BufReader::new(child.stdout.take().unwrap()).lines() {
            let line = line?;
            if let Some(raw) = line.strip_prefix("data: ") {
                if raw == "[DONE]" {
                    break;
                }
                let chunk: V = serde_json::from_str(raw)?;
                if full {
                    if let Some(ids) = chunk["tokens"].as_array() {
                        for id in ids {
                            first.get_or_insert_with(|| clock.elapsed().as_micros());
                            token_ids.push(id.as_u64().context("Bad token ID")?);
                        }
                    }
                }
                if let Some(s) = chunk["content"].as_str().filter(|s| !s.is_empty()) {
                    let us = clock.elapsed().as_micros();
                    first.get_or_insert(us);
                    if let Some(last) = previous.replace(us) {
                        longest_gap = longest_gap.max(us - last);
                    }
                    content.push_str(s);
                }
                if chunk["stop"] == true {
                    evaluated = chunk["tokens_evaluated"].as_u64().unwrap_or(0);
                    tokens = chunk["tokens_predicted"].as_u64().unwrap_or(0);
                }
            }
        }
        Ok(())
    })();
    let done = clock.elapsed().as_micros();
    if result.is_err() {
        let _ = child.kill();
    }
    let status = child.wait()?;
    result?;
    ensure!(
        status.success() && tokens == 128 && first.is_some(),
        "Incomplete completion ({tokens} tokens)"
    );
    let mut result = json!({"prompt_tokens":evaluated,"first_us":first,"done_us":done,"longest_gap_us":longest_gap,"sha256":digest(content.as_bytes())});
    if full {
        ensure!(
            evaluated == 7223 && token_ids.len() == 128 && !content.is_empty(),
            "Review tokens changed ({evaluated}, {})",
            token_ids.len()
        );
        result["tokens_sha256"] = json!(digest(&serde_json::to_vec(&token_ids)?));
    }
    Ok(result)
}
fn burst(ports: &[u16], task: Prompt<'_>) -> Result<Vec<V>> {
    burst_from(ports, Instant::now(), task)
}

fn burst_from(ports: &[u16], now: Instant, task: Prompt<'_>) -> Result<Vec<V>> {
    thread::scope(|s| {
        let joins: Vec<_> = ports
            .iter()
            .enumerate()
            .map(|(i, &port)| {
                s.spawn(move || {
                    reply(
                        port,
                        i,
                        ports[..i].iter().filter(|p| **p == port).count(),
                        now,
                        task,
                    )
                })
            })
            .collect();
        joins
            .into_iter()
            .map(|j| j.join().expect("client panicked"))
            .collect()
    })
}

struct Interruption {
    sent_us: u128,
    replies: Vec<V>,
    still_running: bool,
}

impl Interruption {
    fn finished_before(&self, success_us: u128) -> bool {
        self.still_running
            && !self.replies.is_empty()
            && self.replies.iter().all(|r| {
                r["done_us"]
                    .as_u64()
                    .is_some_and(|us| self.sent_us + u128::from(us) < success_us)
            })
    }
}

const RENDER_LIMIT: Duration = Duration::from_secs(600);

// Keep reading the render socket while a request is streaming. If the
// render wins the race, stop its clock before joining the reply worker.
struct RenderTrace<T> {
    steps: Vec<(u64, u128)>,
    success_us: u128,
    interruption: Option<T>,
}

// Trigger zero dispatches on execution_start. Positive values are sampler steps.
fn observe_render<T: Send>(
    id: &str,
    total: u64,
    trigger: u64,
    start: Instant,
    mut receive: impl FnMut() -> Result<V>,
    mut interrupt: Option<impl FnOnce() -> Result<T> + Send>,
) -> Result<RenderTrace<T>> {
    thread::scope(|scope| {
        let mut pending = None;
        let mut steps = Vec::new();
        let mut last = 0;
        loop {
            ensure!(
                start.elapsed() < RENDER_LIMIT,
                "Render time limit reached after step {last}"
            );
            let e = receive()
                .with_context(|| format!("Render stream stopped after step {last}/{total}"))?;
            let d = &e["data"];
            if d["prompt_id"] != id {
                continue;
            }
            match e["type"].as_str() {
                Some("execution_start") if trigger == 0 => {
                    if let Some(task) = interrupt.take() {
                        pending = Some(scope.spawn(task));
                    }
                }
                Some("execution_success") => break,
                Some("execution_error" | "execution_interrupted") => {
                    bail!(
                        "Render {id} failed at {} ({})",
                        d["node_id"],
                        d["exception_type"]
                    )
                }
                Some("progress") if d["node"] == "14" && d["max"] == total => {
                    let step = d["value"].as_u64().context("Invalid progress")?;
                    ensure!(step > last && step <= total);
                    last = step;
                    steps.push((step, start.elapsed().as_micros()));
                    if step == trigger {
                        if let Some(task) = interrupt.take() {
                            pending = Some(scope.spawn(task));
                        }
                    }
                }
                _ => (),
            }
        }
        let success_us = start.elapsed().as_micros();
        ensure!(last == total && interrupt.is_none(), "Incomplete run");
        let interruption = match pending {
            Some(task) => Some(
                task.join()
                    .map_err(|_| anyhow::anyhow!("Request worker panicked"))??,
            ),
            None => None,
        };
        Ok(RenderTrace {
            steps,
            success_us,
            interruption,
        })
    })
}

fn submit_render(
    port: u16,
    graph: &V,
) -> Result<(tungstenite::WebSocket<TcpStream>, String, Instant)> {
    let queue = api(port, "queue", None)?;
    ensure!(queue["queue_running"] == json!([]) && queue["queue_pending"] == json!([]));
    let session = tempfile::Builder::new().prefix("pair").tempdir()?;
    let sid = session.path().file_name().unwrap().to_string_lossy();
    let conn = TcpStream::connect(("127.0.0.1", port))?;
    conn.set_read_timeout(Some(Duration::from_secs(180)))?;
    let (mut ws, _) =
        tungstenite::client(format!("ws://127.0.0.1:{port}/ws?clientId={sid}"), conn)?;
    let first: V = serde_json::from_str(ws.read()?.to_text()?)?;
    ensure!(first["data"]["sid"] == sid.as_ref());
    let start = Instant::now();
    let submit = api(
        port,
        "prompt",
        Some(&json!({"client_id":sid,"prompt":graph})),
    )?;
    let id = submit["prompt_id"].as_str().context("Submission failed")?;
    ensure!(!id.is_empty() && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-'));
    Ok((ws, id.to_owned(), start))
}

fn render(port: u16, graph: &V, requests: &[u16], trigger: u64, task: Prompt<'_>) -> Result<V> {
    let total = check_graph(graph, "14", &[trigger])?;
    let (mut ws, job, start) = submit_render(port, graph)?;
    let id = job.as_str();
    eprintln!("Tracking {id}");
    let trace = observe_render(
        id,
        total,
        trigger,
        start,
        || {
            // A 480p launch can take longer than the quick test's read
            // timeout before emitting its first sampling progress event.
            // Share the original wall-clock limit across all reads.
            if matches!(task, Prompt::Wan480(_)) {
                let remaining = RENDER_LIMIT
                    .checked_sub(start.elapsed())
                    .context("Render time limit reached")?;
                ws.get_mut().set_read_timeout(Some(remaining))?;
            }
            let m = ws.read()?;
            if !m.is_text() {
                return Ok(V::Null);
            }
            Ok(serde_json::from_str(m.to_text()?)?)
        },
        (!requests.is_empty()).then_some(|| {
            let running = || -> Result<bool> {
                Ok(api(port, "queue", None)?["queue_running"]
                    .as_array()
                    .is_some_and(|a| a.iter().any(|j| j[1] == id)))
            };
            ensure!(running()?, "Render finished before interruption");
            if matches!(task, Prompt::Wan480(_)) {
                eprintln!(
                    "Review at step {trigger} after {:.2}s",
                    start.elapsed().as_secs_f64()
                );
            }
            let sent = Instant::now();
            Ok(Interruption {
                sent_us: sent.duration_since(start).as_micros(),
                replies: burst_from(requests, sent, task)?,
                still_running: running()?,
            })
        }),
    )?;
    let (sent, replies, before_finish) = match trace.interruption {
        Some(request) => {
            let overlap = request.finished_before(trace.success_us);
            (request.sent_us, request.replies, Some(overlap))
        }
        None => (0, vec![], None),
    };
    ensure!(replies.len() == requests.len(), "Incomplete run");
    let row = wait_receipt(
        id,
        50,
        || api(port, &format!("history/{id}"), None),
        || thread::sleep(Duration::from_millis(100)),
    )?;
    let history_us = start.elapsed().as_micros();
    let pixels = frames(port, &row)?;
    ensure!(
        pixels.len()
            == if matches!(task, Prompt::Wan480(_)) {
                33
            } else {
                9
            }
    );
    Ok(
        json!({"frames":pixels,"sent_us":sent,"total_us":trace.success_us,"replies":replies,
        "progress_us":trace.steps,"history_us":history_us,
        "replied_during_render":before_finish}),
    )
}

pub fn run(args: &[&str]) -> Result<()> {
    let [mode, kit, server, model, context, rest @ ..] = args else {
        bail!("Expected mode kit server model context [--uvm [--recall]] [--review | --wan-480p REVIEW.txt] [second-context | [--single|--single-static] interpreter main.py paths.yaml graph]")
    };
    ensure!(
        matches!(*mode, "native" | "current" | "adaptive" | "elastic")
            || timing(mode)
            || cfg!(windows) && matches!(*mode, "pool" | "priority")
    );
    let kit = Path::new(kit).canonicalize()?;
    let manifest = super::package::verify(&kit)?;
    let hash = hash_file(&kit.join("manifest.json"))?;
    // Managed allocations and process checkpoints have different lifetimes.
    // The renderer keeps its own allocator in both arms.
    let uvm = rest.first() == Some(&"--uvm");
    ensure!(
        !uvm || (cfg!(target_os = "linux") && matches!(*mode, "native" | "pressure")),
        "--uvm requires Linux native or pressure mode"
    );
    let rest = if uvm { &rest[1..] } else { rest };
    let recall = rest.first() == Some(&"--recall");
    ensure!(
        !recall || (uvm && *mode == "pressure"),
        "--recall requires pressure --uvm"
    );
    let rest = if recall { &rest[1..] } else { rest };
    let fixture;
    let (task, review, rest) = match rest {
        ["--wan-480p", path, more @ ..] => {
            fixture = wan::load(Path::new(path))?;
            (Prompt::Wan480(&fixture), true, more)
        }
        ["--review", more @ ..] => (Prompt::Queue(REVIEW), true, more),
        _ => (Prompt::Queue(TASK), false, rest),
    };
    let full = matches!(task, Prompt::Wan480(_));
    let (reserve, rest) = match rest {
        ["--reserve-vram", gib, more @ ..] if full => {
            let n = gib.parse::<f64>()?;
            ensure!(
                n.is_finite() && n > 0.,
                "Expected a positive ComfyUI reserve in GiB"
            );
            (Some(*gib), more)
        }
        _ => (None, rest),
    };
    let (trigger, rest) = match rest {
        ["--step", n, "--single" | "--single-static", ..] => {
            let step = n.parse::<u64>()?;
            ensure!(
                (1..24).contains(&step),
                "Choose a sampler step from 1 to 23"
            );
            (step, &rest[2..])
        }
        _ => (6, rest),
    };
    let (parallel, static_vram, rest) = match rest {
        ["--single", items @ ..] if items.len() == 4 => ("1", false, items),
        ["--single-static", items @ ..] if cfg!(windows) && items.len() == 4 => ("1", true, items),
        [arg, ..] if arg.starts_with("--") => {
            bail!("Expected a render mode and four render arguments")
        }
        [_, _, _, _] => ("4", false, rest),
        _ => ("1", false, rest),
    };
    if full {
        let [_, _, _, file] = rest else {
            bail!("Expected --single or --single-static and four render arguments")
        };
        ensure!(
            parallel == "1" && *context == "131072",
            "Expected one 131072-token slot"
        );
        wan::validate(&read(Path::new(file))?, trigger)?;
    }
    let profile = Profile::new(&kit, mode, static_vram, uvm, recall)?;
    // Only the single-request render gives the interactive client priority.
    // The historical four-client comparison uses normal priority throughout.
    let interactive = parallel == "1" && rest.len() == 4;
    ensure!(
        *mode != "priority" || interactive,
        "Priority control requires a single-client render"
    );
    ensure!(
        !recall || interactive,
        "--recall requires a priority render"
    );
    if interactive && !profile.enabled.is_null() {
        let name = Path::new(server)
            .file_name()
            .and_then(|s| s.to_str())
            .context("Missing server executable name")?;
        profile.call(&["auto", "rule", name, "high"])?;
    }
    ensure!(
        !review || (interactive && context.parse::<u32>()? >= 16384),
        "--review requires a single-client render with at least 16K context"
    );
    let launch = |ctx: &str| -> Result<Service> {
        ensure!(ctx.parse::<u32>()? >= 512);
        profile.launch(
            Path::new(server),
            &[
                "-m",
                model,
                "--host",
                "127.0.0.1",
                "-c",
                ctx,
                "-ngl",
                "999",
                "-t",
                "3",
                "--parallel",
                parallel,
                "--no-warmup",
                "-lv",
                "4",
            ],
            false,
        )
    };
    let clock = Instant::now();
    let a = launch(context)?;
    let ports = vec![a.1; parallel.parse()?];
    let mut warm = burst(&ports, task)?;
    let probe = full.then(|| wan::probe(a.1)).transpose()?;
    let mut prepared = true;
    let mut steps = vec![];
    let before;
    let measured;
    let mut services = vec![&a];
    let other;
    match rest {
        [interpreter, main, paths, file] => {
            let mut graph = read(Path::new(file))?;
            if full {
                wan::validate(&graph, trigger)?;
            } else if interactive {
                graph["9"]["inputs"]["width"] = json!(320);
                graph["9"]["inputs"]["height"] = json!(192);
                graph["9"]["inputs"]["length"] = json!(9);
            }
            if !full {
                graph["14"]["inputs"]["steps"] = json!(24);
            }
            graph["16"]["inputs"]["filename_prefix"] = json!("lab/teapot");
            let mut render_args = vec![
                main,
                "--extra-model-paths-config",
                paths,
                "--listen",
                "127.0.0.1",
                "--disable-all-custom-nodes",
                "--disable-auto-launch",
                "--cache-none",
                "--disable-metadata",
            ];
            if let Some(gib) = reserve {
                render_args.extend(["--reserve-vram", gib]);
            }
            other = profile.launch(Path::new(interpreter), &render_args, true)?;
            services.push(&other);
            let control = render(other.1, &graph, &[], trigger, task)?;
            if let Some(expected) = &probe {
                eprintln!("Control complete in {} µs", control["total_us"]);
                ensure!(wan::probe(a.1)? == *expected, "Probe changed after control");
            }
            steps.push(profile.observations(&services)?);
            before = clock.elapsed().as_micros();
            let mut report = render(other.1, &graph, &ports, trigger, task)?;
            if full {
                // Keep both frame sets in the failure receipt. A failed run
                // must still exit nonzero and cannot enter a speed comparison.
                report["control_frames"] = control["frames"].clone();
                report["reserve_gib"] = json!(reserve);
                report["frames_match"] = json!(control["frames"] == report["frames"]);
            } else {
                ensure!(
                    control["frames"] == report["frames"],
                    "Decoded frames changed"
                );
            }
            if let Some(expected) = &probe {
                ensure!(
                    wan::probe(a.1)? == *expected,
                    "Probe changed after interrupted render"
                );
                report["probe_sha256"] = json!(expected);
            }
            report["control_us"] = control["total_us"].clone();
            report["control_progress_us"] = control["progress_us"].clone();
            report["trigger_step"] = json!(trigger);
            measured = report;
        }
        [] | [_] => {
            if let [ctx] = rest {
                other = launch(ctx)?;
                services.push(&other);
                warm.push(reply(other.1, 1, 0, Instant::now(), task)?);
                let mut prior = None;
                for _ in 0..2 {
                    for (index, port) in [a.1, other.1].into_iter().enumerate() {
                        // These two alternating requests both use prompt 0.
                        let probe = burst(&[port], task)?;
                        if index == 0 {
                            prepared &= probe[0]["sha256"] == warm[0]["sha256"];
                        } else if let Some(hash) = prior.replace(probe[0]["sha256"].clone()) {
                            prepared &= probe[0]["sha256"] == hash;
                        }
                    }
                }
            }
            let ports: Vec<_> = services.iter().map(|s| s.1).collect();
            steps.push(profile.observations(&services)?);
            before = clock.elapsed().as_micros();
            let now = Instant::now();
            let replies = burst(&ports, task)?;
            measured = json!({"total_us":now.elapsed().as_micros(),"replies":replies});
        }
        _ => bail!("Invalid workload arguments"),
    }
    steps.push(profile.observations(&services)?);
    ensure!(hash_file(&kit.join("manifest.json"))? == hash);
    let replies = measured["replies"].as_array().context("No measurements")?;
    ensure!(replies.len() == warm.len());
    let mut matched = prepared && (!full || measured["frames_match"] == true);
    for (actual, expected) in replies.iter().zip(&warm) {
        if review {
            ensure!(
                actual["prompt_tokens"].as_u64().is_some_and(|n| n >= 4096)
                    && actual["prompt_tokens"] == expected["prompt_tokens"],
                "Missing long-prefill evidence"
            );
        }
        matched &= actual["sha256"] == expected["sha256"];
        if full {
            matched &= actual["tokens_sha256"] == expected["tokens_sha256"];
        }
    }
    // File hashing is outside both timed windows. Never publish local paths.
    let mut inputs =
        json!({"gguf":hash_file(Path::new(model))?,"launcher":hash_file(Path::new(server))?});
    if let [_, main, _, file] = rest {
        inputs["main"] = json!(hash_file(Path::new(main))?);
        inputs["graph"] = json!(hash_file(Path::new(file))?);
    }
    let input = match task {
        Prompt::Wan480(_) => wan::INPUT.to_owned(),
        Prompt::Queue(text) => digest(format!("{text}{PROMPTS:?}").as_bytes()),
    };
    println!(
        "{}",
        json!({"schema":1,"revision":manifest["revision"],"manifest":hash,"mode":mode,
        "context":context,"workload":match rest.len(){0=>"solo",1=>"pair",_=>"render"},
        "static_vram":static_vram,"llm_uvm_requested":uvm,"recall_requested":recall,"code_review":review,"slots":parallel,"interactive_priority":interactive && *mode != "native",
        "second_context":rest.first().filter(|_|rest.len()==1),
        "input_sha256":input,"matched":matched,"steps":steps,"measurement":measured,"warmup":warm,"setup_us":before,"inputs":inputs})
    );
    if *mode == "pool" {
        ensure!(
            steps
                .iter()
                .flatten()
                .any(|app| app["admission"]["pool_requests"]
                    .as_u64()
                    .is_some_and(|n| n > 0)),
            "No pool routing observed"
        );
    }
    if recall {
        let counters = |step: &[V]| -> Result<u64> {
            step.first()
                .and_then(|app| app["scheduling"]["recall"]["requests"].as_u64())
                .context("Missing managed prefetch counters")
        };
        ensure!(
            counters(steps.last().context("Missing final state")?)?
                > counters(steps.first().context("Missing initial state")?)?,
            "No successful managed prefetch during the measured render"
        );
    }
    if interactive {
        ensure!(
            measured["replied_during_render"] == true,
            "Reply missed the render"
        );
    }
    ensure!(
        !full || measured["frames_match"] == true,
        "Decoded frames changed"
    );
    ensure!(matched, "Reply changed from warmup");
    Ok(())
}

#[test]
fn start_trigger_requires_the_matching_comfyui_job() -> Result<()> {
    for match_start in [false, true] {
        let mut events = [
            json!({"type":"execution_start","data":{"prompt_id":"other"}}),
            json!({"type":"execution_start","data":{"prompt_id":if match_start {"job"} else {"other"}}}),
            json!({"type":"progress","data":{"prompt_id":"job","node":"14","max":1,"value":1}}),
            json!({"type":"execution_success","data":{"prompt_id":"job"}}),
        ].into_iter();
        let fired = std::sync::atomic::AtomicBool::new(false);
        let result = observe_render(
            "job",
            1,
            0,
            Instant::now(),
            || events.next().context("Missing completion"),
            Some(|| {
                fired.store(true, std::sync::atomic::Ordering::SeqCst);
                Ok(())
            }),
        );
        assert_eq!(result.is_ok(), match_start);
        assert_eq!(fired.into_inner(), match_start);
    }
    Ok(())
}

#[test]
fn progress_socket_drains_while_reply_is_blocked() {
    use std::sync::mpsc::channel;
    let (advance, wait) = channel();
    let mut stream = [
        json!({"type":"execution_success","data":{"prompt_id":"other"}}),
        json!({"type":"progress","data":{"prompt_id":"job","node":"14","max":2,"value":1}}),
        json!({"type":"progress","data":{"prompt_id":"job","node":"14","max":2,"value":2}}),
        json!({"type":"execution_success","data":{"prompt_id":"job"}}),
    ]
    .into_iter();
    let trace = observe_render(
        "job",
        2,
        1,
        Instant::now(),
        || {
            let e = stream.next().context("Missed completion")?;
            if e["data"]["value"] == 2 {
                advance.send(())?;
            }
            Ok(e)
        },
        Some(move || {
            wait.recv_timeout(Duration::from_secs(3))?;
            Ok(Interruption {
                sent_us: 1,
                replies: vec![],
                still_running: false,
            })
        }),
    )
    .unwrap();
    assert_eq!(trace.steps.len(), 2);
    assert!(trace.steps[0].1 <= trace.steps[1].1 && trace.steps[1].1 <= trace.success_us);
    assert!(!trace.interruption.unwrap().still_running);
}

#[test]
fn overlap_requires_all_replies_and_live_render() {
    let mut request = Interruption {
        sent_us: 5,
        replies: vec![json!({"done_us":8}), json!({"done_us":10})],
        still_running: true,
    };
    assert!(request.finished_before(16));
    assert!(!request.finished_before(15));
    request.still_running = false;
    assert!(!request.finished_before(16));
}

#[test]
fn skipped_interruption_cannot_count_as_success() {
    let mut stream = [
        json!({"type":"progress","data":{"prompt_id":"job","node":"14","max":2,"value":2}}),
        json!({"type":"execution_success","data":{"prompt_id":"job"}}),
    ]
    .into_iter();
    let result = observe_render(
        "job",
        2,
        1,
        Instant::now(),
        || stream.next().context("Missed completion"),
        Some(|| -> Result<Interruption> { panic!("Missed step must not start a request") }),
    );
    assert!(result.is_err());
}

#[test]
fn timing_modes_require_distinct_worker_evidence() {
    let mut app = json!({"state":"active","turns":0,"memory_owner":"driver",
        "scheduling":{"mode":"driver"}});
    assert!(enrolled("driver", &app));
    let mut pressure = app.clone();
    pressure["scheduling"]["mode"] = json!("pressure");
    assert!(!enrolled("pressure", &pressure));
    pressure["scheduling"]["pressure"] =
        json!({"drains":0,"pending_probes":0,"waits":0,"delay_us":0});
    assert!(enrolled("pressure", &pressure));
    assert!(!enrolled("driver", &pressure));
    for other in [
        "managed", "elastic", "current", "observe", "once", "pressure",
    ] {
        assert!(!enrolled(other, &app));
    }
    app["admission"] = json!({"policy":"elastic"});
    assert!(!enrolled("driver", &app));
    app["turns"] = json!(1);
    app["scheduling"]["mode"] = json!("managed");
    assert!(!enrolled("managed", &app));
    app["memory_owner"] = V::Null;
    assert!(enrolled("managed", &app));
    assert!(!enrolled("elastic", &app));
    app["scheduling"] = V::Null;
    assert!(enrolled("elastic", &app));
    assert!(!enrolled("managed", &app));
}
