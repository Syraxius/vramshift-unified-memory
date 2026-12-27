//! A user-approved graph on two existing local endpoints. No new models,
//! clients or workflows are selected automatically. Never resubmit a prompt.
use super::*;
use std::{
    io::{Cursor, Write},
    net::TcpStream,
    process::Stdio,
    time::{Duration, Instant},
};
fn http(port: u16, path: &str, payload: Option<&V>) -> Result<Vec<u8>> {
    let mut c = Command::new("curl");
    c.args([
        "-q",
        "--noproxy",
        "*",
        "-fsS",
        "--max-time",
        "240",
        "--max-filesize",
        "67108864",
    ]);
    // llama.cpp returns HTTP 503 during startup. Poll quietly until ready.
    if path == "health" && payload.is_none() {
        c.stderr(Stdio::null());
    }
    if payload.is_some() {
        c.args([
            "-H",
            "Content-Type: application/json",
            "--data-binary",
            "@-",
        ])
        .stdin(Stdio::piped());
    }
    let mut child = c
        .arg(format!("http://127.0.0.1:{port}/{path}"))
        .stdout(Stdio::piped())
        .spawn()?;
    if let Some(v) = payload {
        child
            .stdin
            .take()
            .unwrap()
            .write_all(&serde_json::to_vec(v)?)?;
    }
    let o = child.wait_with_output()?;
    ensure!(
        o.status.success(),
        "Local request failed, check the original job before any retry"
    );
    Ok(o.stdout)
}
pub(super) fn api(port: u16, path: &str, body: Option<&V>) -> Result<V> {
    Ok(serde_json::from_slice(&http(port, path, body)?)?)
}
fn number(v: &V) -> Result<u64> {
    v.as_u64().context("Expected a nonnegative measurement")
}
pub(super) fn check_graph(graph: &V, node: &str, steps: &[u64]) -> Result<u64> {
    let nodes = graph.as_object().context("Expected an API graph")?;
    ensure!(
        nodes
            .values()
            .all(|v| v["class_type"].is_string() && v["inputs"].is_object())
            && nodes.values().any(|v| v["class_type"] == "SaveImage"),
        "Expected SaveImage"
    );
    let total = number(&graph[node]["inputs"]["steps"])?;
    ensure!(
        graph[node]["class_type"] == "KSampler"
            && (1..=5).contains(&steps.len())
            && steps[0] > 0
            && steps.windows(2).all(|w| w[0] < w[1])
            && steps.last().unwrap() < &total,
        "Choose increasing interior KSampler steps"
    );
    Ok(total)
}
fn ask(port: u16) -> Result<String> {
    let res = api(
        port,
        "completion",
        Some(
            &json!({"prompt":"What is the capital of Japan? Respond in a single word.","temperature":0,"seed":4090,"n_predict":32,"cache_prompt":false}),
        ),
    )?;
    let content = res["content"].as_str().context("No llama.cpp reply")?;
    ensure!(
        !content.trim().is_empty() && number(&res["tokens_predicted"])? > 0,
        "Empty reply"
    );
    Ok(digest(content.as_bytes()))
}
fn pixel_digest(data: &[u8]) -> Result<String> {
    let mut input = png::Decoder::new(Cursor::new(data)).read_info()?;
    let n = input.output_buffer_size().context("Frame size")?;
    ensure!(n <= 256 << 20);
    let mut pixels = vec![0; n];
    let info = input.next_frame(&mut pixels)?;
    ensure!(matches!(
        info.color_type,
        png::ColorType::Rgb | png::ColorType::Rgba
    ));
    pixels.truncate(info.buffer_size());
    pixels.extend(info.width.to_be_bytes());
    pixels.extend(info.height.to_be_bytes());
    pixels.extend([info.bit_depth as u8, info.color_type as u8]);
    Ok(digest(&pixels))
}
// ComfyUI emits execution_success before the queue publishes the final
// history record. Only poll that receipt. Never repeat a POST on timeout.
pub(super) fn wait_receipt(
    job: &str,
    attempts: usize,
    mut read: impl FnMut() -> Result<V>,
    mut pause: impl FnMut(),
) -> Result<V> {
    for attempt in 0..attempts {
        if attempt != 0 {
            pause();
        }
        let mut history = read()?;
        let obj = history.as_object_mut().context("Invalid job history")?;
        if let Some(row) = obj.remove(job) {
            ensure!(
                row["status"]["completed"] == true && row["status"]["status_str"] == "success",
                "Job {job} did not complete successfully"
            );
            return Ok(row);
        }
    }
    bail!("Job {job} missing from history. Check the original job before retrying.")
}
pub(super) fn frames(port: u16, row: &V) -> Result<Vec<String>> {
    let mut hashes = vec![];
    for node in row["outputs"]
        .as_object()
        .context("Missing outputs")?
        .values()
    {
        for file in node["images"].as_array().into_iter().flatten() {
            if file["type"] != "output" {
                continue;
            }
            let mut path = "view?type=output".to_string();
            for k in ["filename", "subfolder"] {
                path.push_str(&format!("&{k}="));
                for &b in file[k].as_str().context("Invalid output path")?.as_bytes() {
                    path.push_str(&format!("%{b:02X}"));
                }
            }
            hashes.push(pixel_digest(&http(port, &path, None)?)?);
        }
    }
    ensure!(!hashes.is_empty(), "No saved PNG frames");
    Ok(hashes)
}
fn endpoints(kit: &Path, pids: [u32; 2], ports: [u16; 2]) -> Result<Vec<(String, u64)>> {
    let rows = inventory(kit, pids)?;
    for ((pid, port), (birth, _)) in pids.into_iter().zip(ports).zip(&rows) {
        vramshift_platform::require_endpoint(pid, birth.parse()?, port)?;
    }
    Ok(rows)
}
fn inventory(kit: &Path, pids: [u32; 2]) -> Result<Vec<(String, u64)>> {
    let o = Command::new(kit.join(format!("vramshiftctl{}", env::consts::EXE_SUFFIX)))
        .args(["auto", "status"])
        .output()?;
    let s: V = serde_json::from_slice(&o.stdout)?;
    ensure!(o.status.success() && s["protocol"] == PROTOCOL);
    let rows = s["result"]["apps"].as_array().context("No live workers")?;
    pids.iter()
        .map(|pid| {
            let r = rows
                .iter()
                .find(|r| r["pid"] == *pid)
                .context("Worker went away")?;
            ensure!(
                r["worker_matches"] == true
                    && !matches!(r["state"].as_str(), Some("resident" | "bypassed")),
                "Unconfirmed live worker"
            );
            Ok((
                r["started"]
                    .as_str()
                    .context("Missing process start")?
                    .into(),
                number(&r["turns"])?,
            ))
        })
        .collect()
}
struct Trial<'a> {
    graph: &'a V,
    node: &'a str,
    steps: &'a [u64],
    total: u64,
    ports: [u16; 2],
    pids: [u32; 2],
    kit: &'a Path,
    warmup: String,
    identity: &'a [String],
}
impl Trial<'_> {
    fn validate(&self) -> Result<()> {
        let live = endpoints(self.kit, self.pids, self.ports)?;
        ensure!(
            live.iter().map(|(b, _)| b).eq(self.identity.iter()),
            "Worker identity changed"
        );
        Ok(())
    }
    fn render(&self, interrupt: bool) -> Result<V> {
        self.validate()?;
        let [llm, comfy] = self.ports;
        let q = api(comfy, "queue", None)?;
        for k in ["queue_running", "queue_pending"] {
            ensure!(q[k] == json!([]), "ComfyUI has existing work");
        }
        let session = tempfile::Builder::new().prefix("job").tempdir()?;
        let sid = session.path().file_name().unwrap().to_string_lossy();
        let conn = TcpStream::connect(("127.0.0.1", comfy))?;
        conn.set_read_timeout(Some(Duration::from_secs(240)))?;
        let (mut ws, _) =
            tungstenite::client(format!("ws://127.0.0.1:{comfy}/ws?clientId={sid}"), conn)?;
        let first: V = serde_json::from_str(ws.read()?.to_text()?)?;
        ensure!(first["data"]["sid"] == sid.as_ref(), "Unexpected socket");
        let start = Instant::now();
        let submit = api(
            comfy,
            "prompt",
            Some(&json!({"client_id":sid,"prompt":self.graph})),
        )?;
        let id = submit["prompt_id"]
            .as_str()
            .context("Submission unconfirmed. Check history before retrying.")?;
        ensure!(!id.is_empty() && id.bytes().all(|c| c.is_ascii_hexdigit() || c == b'-'));
        eprintln!("Tracking original prompt {id}");
        let mut replies = vec![];
        let mut last = 0;
        let mut pending: Option<Vec<(String, u64)>> = None;
        let mut returns = 0;
        let mut request = |step| -> Result<()> {
            self.validate()?;
            let sent = start.elapsed().as_millis();
            let reply = ask(llm)?;
            ensure!(reply == self.warmup, "Reply changed");
            replies.push(
                json!({"step":step,"sent_ms":sent,"finished_ms":start.elapsed().as_millis()}),
            );
            Ok(())
        };
        loop {
            ensure!(
                start.elapsed() < Duration::from_secs(1800),
                "No confirmed finish"
            );
            let event = ws.read()?;
            if !event.is_text() {
                continue;
            }
            let v: V = serde_json::from_str(event.to_text()?)?;
            let data = &v["data"];
            if data["prompt_id"] != id {
                continue;
            }
            match v["type"].as_str() {
                Some("execution_success") => break,
                Some("execution_error" | "execution_interrupted") => {
                    bail!("Original job interrupted or failed")
                }
                Some("progress") if data["node"] == self.node && data["max"] == self.total => {
                    let step = number(&data["value"])?;
                    ensure!(step > last && step <= self.total, "Non-monotone progress");
                    last = step;
                    if let Some(after) = pending.take() {
                        let now = inventory(self.kit, self.pids)?;
                        if now[1].1 > after[1].1 {
                            returns += 1;
                        } else {
                            pending = Some(after);
                        }
                    }
                    if interrupt && self.steps.contains(&step) {
                        ensure!(
                            pending.is_none(),
                            "No observed GPU return before next request"
                        );
                        let queue = api(comfy, "queue", None)?;
                        ensure!(
                            queue["queue_running"]
                                .as_array()
                                .is_some_and(|r| r.iter().any(|entry| entry[1] == id)),
                            "Render ended before the requested step could be tested"
                        );
                        let before = inventory(self.kit, self.pids)?;
                        request(step)?;
                        let after = inventory(self.kit, self.pids)?;
                        ensure!(after[0].1 > before[0].1, "No observed GPU handoff to LLM");
                        pending = Some(before);
                    }
                }
                _ => (),
            }
        }
        let row = wait_receipt(
            id,
            300,
            || api(comfy, &format!("history/{id}"), None),
            || std::thread::sleep(Duration::from_millis(200)),
        )?;
        let elapsed = start.elapsed().as_millis();
        if !interrupt {
            for &step in self.steps {
                request(step)?;
            }
        }
        ensure!(
            replies.len() == self.steps.len() && (!interrupt || returns == self.steps.len()),
            "Missing requested handoff or return"
        );
        self.validate()?;
        Ok(
            json!({"render_ms":elapsed,"total_ms":start.elapsed().as_millis(),"requests":replies,"round_trips":returns,"frames":frames(comfy,&row)?}),
        )
    }
}
pub fn run(args: &[&str]) -> Result<()> {
    let [mode, kit, graph, node, steps, llm, comfy, pid1, pid2, extra @ ..] = args else {
        bail!("stack preview|run KIT GRAPH NODE STEPS LLM_PORT COMFY_PORT LLM_PID COMFY_PID [PREVIEW]")
    };
    let path = Path::new(graph);
    ensure!(path.metadata()?.len() <= 1 << 20);
    let graph = read(path)?;
    let steps = steps
        .split(',')
        .map(str::parse)
        .collect::<Result<Vec<u64>, _>>()?;
    let total = check_graph(&graph, node, &steps)?;
    let ports = [llm.parse()?, comfy.parse()?];
    let pids = [pid1.parse()?, pid2.parse()?];
    ensure!(
        ports[0] != ports[1] && !ports.contains(&0) && pids[0] != pids[1] && !pids.contains(&0)
    );
    let kit = Path::new(kit);
    let manifest = package::verify(kit)?;
    let live = endpoints(kit, pids, ports)?;
    let born = live.iter().map(|r| r.0.clone()).collect::<Vec<_>>();
    let token = digest(&serde_json::to_vec(&json!([
        manifest, graph, node, steps, ports, pids, born
    ]))?);
    if *mode == "preview" && extra.is_empty() {
        println!(
            "{}",
            json!({"preview":token,"jobs":2,"steps":steps,"ports":ports,"pids":pids})
        );
        return Ok(());
    }
    ensure!(
        *mode == "run" && extra == [token.as_str()],
        "Run a fresh preview and approve both jobs"
    );
    let trial = Trial {
        graph: &graph,
        node,
        steps: &steps,
        total,
        ports,
        pids,
        kit,
        warmup: ask(ports[0])?,
        identity: &born,
    };
    let control = trial.render(false)?;
    let interrupted = trial.render(true)?;
    let end = endpoints(kit, pids, ports)?;
    ensure!(
        end.iter().map(|(b, _)| b).eq(born.iter()) && control["frames"] == interrupted["frames"],
        "Instance or frames changed"
    );
    println!(
        "{}",
        json!({"schema":2,"passed":true,"revision":manifest["revision"],"steps":steps,"reply_sha256":trial.warmup,"control":control,"interrupted":interrupted})
    );
    Ok(())
}
#[test]
fn reject_malformed_plans() {
    let g = json!({"1":{"class_type":"KSampler","inputs":{"steps":10}},"2":{"class_type":"SaveImage","inputs":{}}});
    for v in [
        vec![],
        vec![0],
        vec![1, 1],
        vec![4, 3],
        vec![10],
        vec![2, 3, 4, 5, 6, 7],
    ] {
        assert!(check_graph(&g, "1", &v).is_err());
    }
    assert_eq!(check_graph(&g, "1", &[1, 9]).unwrap(), 10);
    assert!(pixel_digest(b"not png").is_err());
}

#[test]
fn completion_can_precede_the_history_record() -> Result<()> {
    let ok = json!({"status":{"completed":true,"status_str":"success"}});
    let mut replies = [json!({}), json!({"other":ok}), json!({"job":ok})].into_iter();
    let mut waits = 0;
    assert_eq!(
        wait_receipt("job", 3, || Ok(replies.next().unwrap()), || waits += 1)?,
        ok
    );
    assert_eq!(waits, 2);
    assert!(wait_receipt("job", 2, || Ok(json!({"other":ok})), || {}).is_err());
    assert!(wait_receipt(
        "job",
        2,
        || Ok(json!({"job":{"status":{"completed":false,"status_str":"error"}}})),
        || panic!("terminal failure must stop polling")
    )
    .is_err());
    Ok(())
}
