use super::*;
use std::{io::Read, net::TcpStream};
pub(super) fn managed() -> Result<()> {
    ensure!(Path::new("libcuda.so.1").exists());
    unsafe {
        let handle = libc::dlopen(
            c"./libcuda.so.1".as_ptr(),
            libc::RTLD_GLOBAL | libc::RTLD_NOW,
        );
        ensure!(!handle.is_null());
        let f = libc::dlsym(libc::RTLD_DEFAULT, c"cudaMallocManaged".as_ptr());
        ensure!(!f.is_null());
        let alloc: unsafe extern "C" fn(*mut *mut libc::c_void, usize, u32) -> i32 =
            std::mem::transmute(f);
        let mut address = std::ptr::null_mut();
        ensure!(alloc(&mut address, (6 << 20) + 3, 1) == 0 && !address.is_null());
    }
    Ok(())
}
fn request(port: u16, hold: bool) -> Result<TcpStream> {
    let mut s = TcpStream::connect(("127.0.0.1", port))?;
    s.set_read_timeout(Some(Duration::from_secs(10)))?;
    write!(s, "GET /completion HTTP/1.0\r\n\r\n")?;
    if !hold {
        let mut response = String::new();
        s.read_to_string(&mut response)?;
        ensure!(
            response.contains("200 OK") && response.ends_with("{}"),
            "Bad reply {response}"
        );
    }
    Ok(s)
}
fn exercise(kit: &Path, mode: &str) -> Result<()> {
    let groups = mode == "groups";
    let adaptive = mode == "adaptive";
    let t = Sandbox::drivers(kit, groups, adaptive)?;
    let dir = t.dir.path();
    let mut cc = Command::new("cc")
        .current_dir(dir)
        .args(["-shared", "-fPIC", "-x", "c", "-", "-o", "libcuda.so.1"])
        .arg(format!("-D{}", mode.to_ascii_uppercase()))
        .stdin(Stdio::piped())
        .spawn()?;
    let src = if groups {
        include_bytes!("../../../../tests/fixtures/group_driver.c").as_slice()
    } else {
        include_bytes!("../../../../tests/fixtures/driver.c").as_slice()
    };
    cc.stdin.take().unwrap().write_all(src)?;
    ensure!(cc.wait()?.success());
    let ports = ports(3)?;
    let mut rows = vec![];
    for (i, name) in ["llama", "comfy", "Split"]
        .iter()
        .take(if groups { 3 } else { 2 })
        .enumerate()
    {
        let vars = match mode {
            "adaptive" => "VRAMSHIFT_WORKING_SET_MIB=3400".into(),
            "stream" | "persistent" => "VRAMSHIFT_CHECKPOINT=stream".into(),
            "managed" if i == 0 => "VRAMSHIFT_CHECKPOINT=managed".into(),
            "groups" if i < 2 => format!("CUDA_VISIBLE_DEVICES={}", [A, B][i]),
            _ => String::new(),
        };
        rows.push(json!({"Name":name,"Adapter":if i==1{"comfy"}else{"llama"},"File":env::current_exe()?,"Folder":dir,
            "Rank":if i==1{"2"}else{"3"},"Variables":vars,"Arguments":format!("--port {}",ports[i]),"LinuxPreempt":if i==1{"true"}else{"false"}}));
    }
    let plan = t.query(&["preview", "-"], json!(rows), true)?;
    let config = t.query(
        &["apply", "-", "--preview", plan["preview"].as_str().unwrap()],
        json!(rows),
        true,
    )?;
    let ids: Vec<_> = config["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_str().unwrap())
        .collect();
    let status = || -> Result<Vec<V>> {
        let s = t.call(&["status"])?;
        Ok(ids
            .iter()
            .map(|id| {
                s["rows"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|r| r["id"] == *id)
                    .unwrap()
                    .clone()
            })
            .collect())
    };
    let owners = |ix: &[usize]| {
        until("owner change", || {
            status().is_ok_and(|rows| {
                rows.iter()
                    .enumerate()
                    .all(|(i, r)| r["owner"] == ix.contains(&i))
            })
        })
    };
    let pending = |which: usize, v: bool| {
        until("automatic resume", || {
            status().is_ok_and(|r| r[which]["owner"] == true && r[1]["resume_pending"] == v)
        })
    };
    let start = |i: usize, ok| {
        t.query(
            &[
                "start",
                ids[i],
                "--revision",
                config["revision"].as_str().unwrap(),
            ],
            V::Null,
            ok,
        )
    };
    let mut instances = vec![];
    let result = (|| -> Result<()> {
        for i in 0..2 {
            instances.push(start(i, true)?["instance_id"].as_str().unwrap().to_owned());
        }
        let r = status()?;
        ensure!(r[0]["managed_memory"] == (mode == "managed") && r[1]["managed_memory"] == false);
        match mode {
            "persistent" => {
                let _open = request(ports[0], true)?;
                until("fenced restore", || {
                    status().is_ok_and(|r| r[0]["status"] == "Restore unconfirmed")
                })?;
                ensure!(
                    t.state()?["recovery"]["active"][format!("app:{}", ids[0])]["code"]
                        == "restore_unconfirmed"
                );
                owners(&[])?;
                t.interrupt(false)?;
                owners(&[])?;
                let instance = instances[1].clone();
                let child = t
                    .command()
                    .args([
                        "watch",
                        ids[1],
                        "--instance",
                        &instance,
                        "--prompt",
                        "original-job",
                        "--timeout",
                        "9",
                    ])
                    .stdout(Stdio::piped())
                    .spawn()?;
                until("watch bound", || {
                    fs::read_dir(format!("/proc/{}/task", child.id())).is_ok_and(|d| d.count() >= 2)
                })?;
                t.call(&["stop", ids[1], "--instance", &instance])?;
                instances.pop();
                let response = child.wait_with_output()?;
                ensure!(
                    response.status.success()
                        && serde_json::from_slice::<V>(&response.stdout)?["result"]
                            == json!({"event":"unconfirmed","id":ids[1],"instance_id":instance,"prompt_id":"original-job"})
                );
            }
            "adaptive" => {
                owners(&[0, 1])?;
                ensure!(t.call(&["status"])?["adaptive"]["mode"] == "concurrent");
                t.touch("low")?;
                owners(&[0])?;
                t.remove("low")?;
                ensure!(
                    t.call(&["status"])?["adaptive"] == json!({"mode":"exclusive","low_samples":2})
                );
                request(ports[1], false)?;
                owners(&[1])?;
            }
            "groups" => {
                owners(&[0, 1])?;
                t.touch("render")?;
                ensure!(start(2, false)?.to_string().contains("idle"));
                owners(&[0, 1])?;
                t.remove("render")?;
                instances.push(start(2, true)?["instance_id"].as_str().unwrap().into());
                owners(&[2])?;
                ensure!(status()?[2]["gpu_uuids"] == json!([B, A]));
                for i in 0..3 {
                    request(ports[0], false)?;
                    request(ports[1], false)?;
                    owners(&[0, 1])?;
                    if i == 2 {
                        t.touch("render")?;
                    }
                    request(ports[2], false)?;
                    if i == 2 {
                        pending(2, true)?;
                        pending(1, false)?;
                    } else {
                        owners(&[2])?;
                    }
                }
            }
            _ => {
                t.touch("render")?;
                for i in 0..3 {
                    t.touch("writing")?;
                    request(ports[0], false)?;
                    pending(0, true)?;
                    if i == 0 {
                        let r = status()?;
                        ensure!(r[0]["guardian_pid"] != r[1]["guardian_pid"]);
                        t.interrupt(false)?;
                    }
                    ensure!(t
                        .query(
                            &["stop", ids[1], "--instance", &instances[1]],
                            V::Null,
                            false
                        )?
                        .to_string()
                        .contains("interrupted"));
                    t.remove("writing")?;
                    pending(1, false)?;
                }
                if mode == "stream" {
                    ensure!(t.state()?["recovery"]["events"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|v| v["code"] == "verification_repaired"));
                }
                ensure!(t
                    .query(
                        &["stop", ids[1], "--instance", &instances[1]],
                        V::Null,
                        false
                    )?
                    .to_string()
                    .contains("busy"));
            }
        }
        let r = status()?;
        for (i, id) in instances.iter().enumerate() {
            ensure!(r[i]["instance_id"] == *id);
        }
        Ok(())
    })();
    for f in ["writing", "render"] {
        let _ = t.remove(f);
    }
    let mut cleanup = Ok(());
    for (i, inst) in instances.iter().enumerate() {
        let r = status();
        if let Err(e) = t.call(&["stop", ids[i], "--instance", inst]) {
            cleanup = Err(e);
        } else if let Ok(r) = r {
            for k in ["pid", "guardian_pid"] {
                if let Some(pid) = r[i][k].as_u64() {
                    if Path::new(&format!("/proc/{pid}")).exists() {
                        cleanup = Err(anyhow::anyhow!("Worker leaked"))
                    }
                }
            }
        }
    }
    result?;
    cleanup?;
    println!("PASS packaged Linux {mode}");
    Ok(())
}
pub fn test(kit: &Path) -> Result<()> {
    for mode in [
        "adaptive",
        "persistent",
        "native",
        "stream",
        "groups",
        "managed",
    ] {
        exercise(kit, mode).with_context(|| format!("Linux fixture {mode}"))?;
    }
    Ok(())
}
