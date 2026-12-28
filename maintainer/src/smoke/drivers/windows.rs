use super::*;
use std::{
    fs::File,
    os::windows::io::FromRawHandle,
    sync::{Arc, Mutex},
};
pub fn worker(rest: &[&str]) -> Result<()> {
    let ids = env::var("NVSB_GPU_IDS")?;
    if Path::new("mask").is_file() {
        ensure!(fs::read_to_string("mask")? == ids && env::var("CUDA_VISIBLE_DEVICES")? == ids);
    } else {
        ensure!(env::var_os("CUDA_VISIBLE_DEVICES").is_none());
    }
    let n = ids.split(',').count();
    ensure!(
        env::var("NVSB_GPU_CAPS")? == vec!["256"; n].join(",")
            && env::var("NVSB_CAP_MIB")? == (n * 256).to_string()
    );
    ensure!(
        env::var("NVSB_REPORT_V2")? == "1"
            && fs::canonicalize(env::var("NVSB_APP_TARGET")?)?
                == env::current_exe()?.canonicalize()?
    );
    let handle = |key: &str| -> Result<File> {
        let raw = env::var(key)?.parse::<usize>()?;
        ensure!(raw != 0 && raw != usize::MAX);
        Ok(unsafe { File::from_raw_handle(raw as _) })
    };
    let source = handle("NVSB_READ")?;
    let sink = Arc::new(Mutex::new(handle("NVSB_WRITE")?));
    if let ["--port", p, ..] = rest {
        let port = p.parse()?;
        std::thread::spawn(move || serve(port));
    }
    let send = |line: &str| writeln!(sink.lock().unwrap(), "{line}");
    send("ready")?;
    send("need")?;
    let extra = sink.clone();
    std::thread::spawn(move || loop {
        if fs::remove_file("request").is_ok() && writeln!(extra.lock().unwrap(), "need").is_err() {
            return;
        }
        sleep(Duration::from_millis(20));
    });
    const UNIT: u64 = 64 << 20;
    let (mut size, mut tracked, mut prefix) = (0, 0, 0);
    for line in BufReader::new(source).lines() {
        let line = line?;
        let mut words = line.split_whitespace();
        let action = words.next().context("Missing action")?;
        let mut epoch = words.next().context("Missing epoch")?;
        let has = |name: &str| Path::new(name).exists();
        let mut answer = match action {
            "spill" => {
                ensure!(size == 2 * UNIT && env::var("NVSB_TILES")? == "32");
                send(&format!("spilled {epoch} {UNIT}"))?;
                continue;
            }
            "preload" => {
                ensure!(words.next() == Some("64") && prefix == 0);
                prefix = UNIT;
                send(&format!("preloaded {epoch} {prefix}"))?;
                continue;
            }
            "prepare" => {
                ensure!(size >= UNIT);
                send(&format!("prepared {epoch} {}", 16 << 20))?;
                continue;
            }
            "discard" => {
                ensure!(prefix == UNIT);
                prefix = 0;
                fs::write("discarded", b"")?;
                "discarded"
            }
            "keep" => {
                ensure!(words.next() == Some("64") && tracked == 2 * UNIT && size == tracked);
                size -= UNIT;
                "kept"
            }
            "trim" => {
                ensure!(size == UNIT && tracked == 2 * UNIT);
                size = tracked;
                "trimmed"
            }
            "restore" => "restored",
            "open" => "opened",
            "pause" => "drained",
            "status" => "status",
            "copy" => "copied",
            "unmap" => "parked",
            _ => bail!("Unknown gate command"),
        };
        if action == "restore" && size > 0 && has("pressure") {
            if has("duplex") {
                ensure!(prefix == UNIT);
                prefix = 0;
                fs::write("rolled-back", b"")?;
            }
            fs::remove_file("pressure")?;
            answer = "pressure";
        }
        if action == "copy" && has("stale") {
            epoch = "0";
        }
        let room = if action == "pause" && !has("duplex") {
            " 1728 8192".into()
        } else if answer == "restored" {
            if has("repair") {
                fs::remove_file("repair")?;
                send(&format!("repaired {epoch}"))?;
            }
            let s = format!(" 0 {prefix} 0");
            prefix = 0;
            s
        } else {
            String::new()
        };
        let idle = if has("active") { 0 } else { 5000 };
        let copied = if action == "copy" { size } else { 0 };
        send(&format!(
            "{answer} {epoch} {} {size} {size} 1 1 {idle} 0 {tracked} 0 {copied}{room}",
            size / UNIT
        ))?;
        if action == "open" {
            size = 2 * UNIT;
            tracked = size;
        }
    }
    Ok(())
}
impl Sandbox {
    fn cmd(&self, mut v: V, ok: bool) -> Result<V> {
        v["protocol"] = json!(PROTOCOL);
        self.query(&["--desktop"], v, ok)
    }
    fn list(&self) -> Result<V> {
        self.cmd(json!({"op":"list"}), true)
    }
    fn wait(&self, check: impl Fn(&V) -> bool) -> Result<V> {
        let mut s = V::Null;
        until("windows state", || {
            if let Ok(v) = self.state() {
                s = v;
                return check(&s);
            }
            false
        })
        .with_context(|| {
            format!(
                "owners {}, warning {}, events {}",
                s["owners"], s["warning"], s["recovery"]["active"]
            )
        })?;
        Ok(s)
    }
}
fn same(a: &V, b: &V) -> bool {
    a["instances"]
        .as_object()
        .unwrap()
        .iter()
        .all(|(k, i)| i["pid"] == b["instances"][k]["pid"])
}
fn owns(s: &V, ids: &[&str]) -> bool {
    s["owners"]
        .as_array()
        .is_some_and(|a| a.len() == ids.len() && ids.iter().all(|id| a.contains(&json!(id))))
}
fn study(key: &V) -> V {
    let serial = json!({"ready_us":10,"sent_us":60,"first_us":65,"reply_us":100,"background_us":60,"free_mib":700,"outputs":["1".repeat(64),"2".repeat(64)]});
    let mut joint = serial.clone();
    joint["sent_us"] = json!(12);
    joint["first_us"] = json!(18);
    joint["reply_us"] = json!(52);
    let rounds = (0..2)
        .map(|i| {
            (0..3)
                .map(|j| json!({"case":(3*i+j).to_string(),"serial":serial,"concurrent":joint}))
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    json!({"key":key,"rounds":rounds})
}
fn exercise(kit: &Path, mode: &str) -> Result<()> {
    let (groups, auto, lanes) = (mode == "groups", mode == "auto", mode == "lanes");
    let adaptive = !matches!(mode, "exclusive" | "groups" | "transfer");
    let mut t = Sandbox::drivers(kit, groups, adaptive)?;
    // Windows resolves programs beside the parent executable ahead of PATH.
    let tmp = t.dir.path().join("vramshiftctl.exe");
    fs::copy(&t.ctl, &tmp)?;
    // TEMP can use an 8.3 alias on Windows runners. Keep the same canonical
    // path invariant as Sandbox::new for the scheduler identity check.
    t.ctl = tmp.canonicalize()?;
    for entry in walkdir::WalkDir::new(kit.join("build")) {
        let entry = entry?;
        let dst = t.dir.path().join(entry.path().strip_prefix(kit)?);
        if entry.file_type().is_dir() {
            fs::create_dir_all(dst)?;
        } else {
            fs::copy(entry.path(), dst)?;
        }
    }
    let dir = t.dir.path();
    let dev = t.list()?;
    ensure!(
        dev["device"]["device"] == "fixture",
        "Expected private probe {:?}",
        dev["device"]
    );
    let ports = ports(2)?;
    let access = dir.join("access");
    fs::write(&access, "fixture")?;
    let mut entries = vec![("first", "2"), ("second", "3")];
    if groups {
        entries.extend([("split", "3"), ("bad", "3")]);
    }
    if lanes {
        entries.extend([("third", "1"), ("fourth", "1")]);
    }
    for (i, (name, rank)) in entries.iter().enumerate() {
        let path = dir.join(name);
        fs::create_dir(&path)?;
        let mut app = json!({"Name":name,"Rank":rank,"File":env::current_exe()?,"Adapter":"cuda","Folder":path,"Arguments":"--gate","BudgetMiB":"256"});
        let mut vars = vec![];
        if groups {
            let mask = [A.into(), B.into(), format!("{B},{A}"), format!("{A},{A}")][i].clone();
            vars.push(format!("CUDA_VISIBLE_DEVICES={mask}"));
            fs::write(path.join("mask"), mask)?;
        } else if i == 1 {
            app["Adapter"] = json!("llama");
            vars.push(format!("LLAMA_API_KEY=@file:{}", access.display()));
            app["Arguments"] = json!(format!(
                "--gate --port {} --ctx-size 131072 --mmproj file",
                ports[0]
            ));
        } else if auto {
            app["Adapter"] = json!("comfy");
            app["Arguments"] = json!(format!("--gate --port {}", ports[1]));
        }
        if !auto {
            vars.push("VRAMSHIFT_TRANSFER=overlap".into());
            if adaptive {
                vars.push("VRAMSHIFT_WORKING_SET_MIB=256".into());
            }
        }
        if lanes {
            vars.push(format!(
                "VRAMSHIFT_LANE={}:32",
                if i == 3 { "3" } else { "auto" }
            ));
        }
        app["Variables"] = json!(vars.join("\n"));
        t.cmd(
            json!({"op":"save","app":app,"revision":t.list()?["revision"]}),
            true,
        )?;
    }
    let board = t.list()?;
    let ids: Vec<_> = entries
        .iter()
        .map(|(name, _)| {
            board["rows"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["app"]["Name"] == *name)
                .unwrap()["app"]["Id"]
                .as_str()
                .unwrap()
        })
        .collect();
    let start = |i: usize, ok| {
        t.cmd(
            json!({"op":"start","id":ids[i],"revision":board["revision"]}),
            ok,
        )
    };
    let ka = format!("port{}", ports[1]);
    let kb = format!("port{}", ports[0]);
    let a = if auto { ka.as_str() } else { ids[0] };
    let b = if groups { ids[1] } else { kb.as_str() };
    let result = (|| -> Result<()> {
        start(0, true)?;
        t.wait(|s| s["owner"] == a)?;
        let mut evidence = V::Null;
        let req = [
            "start",
            ids[1],
            "--revision",
            board["revision"].as_str().unwrap(),
            "--pair",
            "-",
        ];
        if mode == "measured" {
            let key = |i: usize| -> Result<V> {
                Ok(t.call(&["tune", "pair-key", ids[i], ids[1 - i]])?["key"].clone())
            };
            t.query(&req, study(&key(1)?), false)?;
            ensure!(t.state()?["instances"].as_object().unwrap().len() == 1);
            evidence = study(&key(0)?);
            ensure!(t.query(&["tune", "pair", "-"], evidence.clone(), true)?["qualified"] == true);
            ensure!(t.query(&req, evidence.clone(), true)?["pair_mode"] == "concurrent");
        } else {
            start(1, true)?;
        }
        let first = t.wait(|s| {
            s["owners"]
                .as_array()
                .is_some_and(|a| a.contains(&json!(b)))
        })?;
        match mode {
            "lanes" => {
                start(2, true)?;
                start(3, true)?;
                let s = t.wait(|s| owns(s, &[a, b, ids[3]]))?;
                ensure!(
                    s["adaptive"]["lanes"] == 3
                        && s["adaptive"]["reserved_mib"] == 800
                        && s["instances"][ids[2]]["lane"] == 3
                );
                t.touch("low")?;
                let last = t.wait(|s| owns(s, &[b]) && s["adaptive"]["mode"] == "exclusive")?;
                ensure!(same(&s, &last) && last["instances"].as_object().unwrap().len() == 4);
            }
            "joint" | "exclusive" => {
                let n = first["transfers"].as_array().map_or(0, Vec::len);
                for (k, f) in [(a, "first/request"), (b, "second/request")]
                    .into_iter()
                    .cycle()
                    .take(6)
                {
                    let owns = |s: &V| s["owners"].as_array().unwrap().contains(&json!(k));
                    if !owns(&t.state()?) {
                        t.touch(f)?;
                    }
                    ensure!(same(&first, &t.wait(owns)?));
                }
                let last = t.state()?;
                let ops = last["transfers"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .skip(n)
                    .map(|r| r["kind"].as_str().unwrap())
                    .collect::<Vec<_>>();
                ensure!(
                    ops == if adaptive {
                        vec![]
                    } else {
                        ["copied", "restored"].repeat(6)
                    },
                    "{ops:?}"
                );
            }
            "groups" => {
                let c = ids[2];
                ensure!(
                    start(3, false)?.to_string().contains("Repeated GPU")
                        && owns(&t.state()?, &[a, b])
                );
                start(2, true)?;
                let both = t.wait(|s| owns(s, &[c]))?;
                ensure!(
                    both["instances"][c]["gpu_uuids"] == json!([B, A])
                        && [a, b]
                            .iter()
                            .all(|k| both["instances"][*k]["snapshot"] == 128)
                );
                t.touch("split/active")?;
                t.touch("first/request")?;
                t.wait(|s| s["instances"][a]["gpu"] == "Waiting")?;
                sleep(Duration::from_millis(350));
                ensure!(owns(&t.state()?, &[c]));
                t.remove("split/active")?;
                t.touch("second/request")?;
                ensure!(same(&first, &t.wait(|s| owns(s, &[a, b]))?));
                t.touch("split/request")?;
                ensure!(same(&both, &t.wait(|s| owns(s, &[c]))?));
            }
            "transfer" => transfer(&t, a, b, &ids)?,
            _ => {
                ensure!(owns(&first, &[a, b]) && first["adaptive"]["mode"] == "concurrent");
                if auto {
                    ensure!([a, b]
                        .iter()
                        .all(|k| first["instances"][*k]["admission_mib"] == 2304));
                }
                t.touch("low")?;
                let last = t.wait(|s| s["owner"] == b && s["adaptive"]["mode"] == "exclusive")?;
                ensure!(last["adaptive"]["low_samples"] == 2 && same(&first, &last));
                if mode == "measured" {
                    t.cmd(
                        json!({"op":"stop","id":ids[1],"token":last["instances"][b]["token"]}),
                        true,
                    )?;
                    t.remove("low")?;
                    t.touch("first/request")?;
                    t.wait(|s| s["owner"] == a)?;
                    evidence["rounds"][1][2]["concurrent"]["outputs"] =
                        json!(["2".repeat(64), "3".repeat(64)]);
                    ensure!(
                        t.query(&["tune", "pair", "-"], evidence.clone(), true)?["qualified"]
                            == false
                    );
                    ensure!(t.query(&req, evidence, true)?["pair_mode"] == "priority");
                    t.wait(|s| s["owner"] == b && s["adaptive"]["mode"] == "exclusive")?;
                }
            }
        }
        Ok(())
    })();
    let _ = t.remove("second/busy");
    for r in t.list()?["rows"].as_array().unwrap() {
        if r["instance"].is_object() {
            t.cmd(
                json!({"op":"stop","id":r["app"]["Id"],"token":r["instance"]["token"]}),
                true,
            )?;
        }
    }
    result?;
    until("exit", || !t.home.join("runtime.json").exists())?;
    println!("PASS packaged Windows {mode}");
    Ok(())
}
fn transfer(t: &Sandbox, a: &str, b: &str, ids: &[&str]) -> Result<()> {
    let both = t.wait(|s| s["instances"][a]["snapshot"] == 64)?;
    ensure!(
        both["instances"][a]["guardian_pid"] != both["instances"][b]["guardian_pid"]
            && both["instances"][a]["kept_bytes"] == 64 << 20
    );
    t.interrupt(false)?;
    t.touch("second/busy")?;
    ensure!(t
        .cmd(
            json!({"op":"stop","id":ids[1],"token":both["instances"][b]["token"]}),
            false
        )?
        .to_string()
        .contains("busy"));
    t.remove("second/busy")?;
    for f in ["first/repair", "first/pressure", "first/request"] {
        t.touch(f)?;
    }
    let trimmed = t.wait(|s| s["telemetry"]["retries"] == 1 && s["owner"].is_null())?;
    ensure!([a, b]
        .iter()
        .all(|k| trimmed["instances"][*k]["snapshot"] == 128
            && trimmed["instances"][*k]["kept_bytes"] == 0));
    ensure!(
        trimmed["recovery"]["active"][format!("app:{}", ids[0])]["code"] == "memory_pressure"
            && trimmed["instances"][a]["prepared_bytes"] == 16 << 20
    );
    let after = t.wait(|s| s["owner"] == a && s["telemetry"]["restored"] == 128 << 20)?;
    ensure!(
        same(&both, &after)
            && after["recovery"]["events"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["code"] == "verification_repaired")
    );
    for f in [
        "first/duplex",
        "second/duplex",
        "second/pressure",
        "second/request",
    ] {
        t.touch(f)?;
    }
    t.wait(|s| s["telemetry"]["retries"] == 2 && s["owner"].is_null())?;
    ensure!(t.dir.path().join("second/rolled-back").exists());
    t.wait(|s| s["owner"] == b)?;
    t.touch("first/request")?;
    let finished = t.wait(|s| s["owner"] == a)?;
    ensure!(
        finished["transfers"].as_array().unwrap().last().unwrap()["preloaded_bytes"] == 64 << 20
    );
    t.touch("first/stale")?;
    t.touch("second/request")?;
    let last = t.wait(|s| s["owner"] == b && s["instances"].get(a).is_none())?;
    ensure!(
        last["instances"][b]["pid"] == both["instances"][b]["pid"]
            && last["recovery"]["active"][format!("app:{}", ids[0])]["code"] == "transfer_failed"
            && t.dir.path().join("second/discarded").exists()
    );
    Ok(())
}
pub fn test(kit: &Path) -> Result<()> {
    for mode in [
        "exclusive",
        "joint",
        "lanes",
        "adaptive",
        "measured",
        "auto",
        "transfer",
        "groups",
    ] {
        exercise(kit, mode).with_context(|| format!("Windows fixture {mode}"))?;
    }
    Ok(())
}
