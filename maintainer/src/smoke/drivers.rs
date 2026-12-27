//! Controller acceptance with disposable worker processes, loopback servers and
//! a private device probe. The package under test never selects the real driver.
use super::*;
use std::{
    io::{BufRead, BufReader},
    net::TcpListener,
};
#[cfg(unix)]
mod linux;
#[cfg(windows)]
pub mod windows;
const A: &str = "GPU-00000000-0000-0000-0000-000000000001";
const B: &str = "GPU-00000000-0000-0000-0000-000000000002";
pub fn probe() -> Result<()> {
    let dir = env::current_exe()?.parent().unwrap().to_owned();
    let big = cfg!(windows) || dir.join("adaptive").exists();
    let total = if big { 8192 } else { 128 };
    let free = if dir.join("low").exists() { 90 } else { total };
    println!("{A},fixture,0,{total},{free},0");
    if dir.join("groups").exists() {
        let n = if cfg!(windows) { 4096 } else { 256 };
        println!("{B},fixture,0,{n},{n},0");
    }
    Ok(())
}
impl Sandbox {
    fn drivers(kit: &Path, groups: bool, adaptive: bool) -> Result<Self> {
        let t = Self::new(kit)?;
        fs::copy(
            env::current_exe()?,
            t.dir
                .path()
                .join(format!("nvidia-smi{}", env::consts::EXE_SUFFIX)),
        )?;
        if groups {
            t.touch("groups")?
        }
        if adaptive {
            t.touch("adaptive")?
        }
        Ok(t)
    }
    fn touch(&self, name: &str) -> Result<()> {
        fs::write(self.dir.path().join(name), b"")?;
        Ok(())
    }
    fn remove(&self, name: &str) -> Result<()> {
        fs::remove_file(self.dir.path().join(name))?;
        Ok(())
    }
}
fn ports(count: usize) -> Result<Vec<u16>> {
    let sockets = (0..count)
        .map(|_| TcpListener::bind(("127.0.0.1", 0)))
        .collect::<std::io::Result<Vec<_>>>()?;
    sockets.iter().map(|s| Ok(s.local_addr()?.port())).collect()
}
pub fn serve(port: u16) -> Result<()> {
    #[cfg(unix)]
    if env::var("GGML_CUDA_ENABLE_UNIFIED_MEMORY").as_deref() == Ok("1") {
        linux::managed()?
    }
    let server = TcpListener::bind(("127.0.0.1", port))?;
    for stream in server.incoming() {
        let mut stream = stream?;
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        let mut lines = BufReader::new(&stream).lines();
        let Some(Ok(line)) = lines.next() else {
            continue;
        };
        let path = line.split_whitespace().nth(1).unwrap_or_default();
        let auth = lines
            .map_while(Result::ok)
            .take_while(|s| !s.is_empty())
            .any(|s| s.eq_ignore_ascii_case("authorization: Bearer fixture"));
        let status = if cfg!(windows) && !auth && !matches!(path, "/system_stats" | "/queue") {
            "401 Unauthorized"
        } else {
            "200 OK"
        };
        let has = |f: &str| Path::new(f).exists();
        let body = match path {
            "/health" => json!({"status":"ok"}),
            "/props" => {
                json!({"default_generation_settings":{"n_ctx":131072},"modalities":{"vision":true}})
            }
            "/slots" => json!([{"is_processing":has("writing")||has("busy")}]),
            "/system_stats" => json!({"devices":[{"type":"cuda"}]}),
            "/queue" => {
                json!({"queue_running":if has("render"){vec![1]}else{vec![]},"queue_pending":[]})
            }
            _ => json!({}),
        }
        .to_string();
        let _ = write!(
            stream,
            "HTTP/1.0 {status}\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
    }
    Ok(())
}
pub fn test(kit: &Path) -> Result<()> {
    #[cfg(windows)]
    return windows::test(kit);
    #[cfg(unix)]
    linux::test(kit)
}
