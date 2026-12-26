//! Opt-in Windows hardware exercise. Two ordinary CUDA clients, one
//! virtual range larger than the card, a real handoff and two full reads.
//! Run on an idle GPU only. No changes to the account's auto settings.
#[cfg(not(windows))]
fn main() {
    eprintln!("The automatic private VMM test requires Windows x64.");
    std::process::exit(2);
}

#[cfg(windows)]
fn main() -> anyhow::Result<()> {
    windows_probe::run()
}

#[cfg(windows)]
mod windows_probe {
    use anyhow::{ensure, Context, Result};
    use serde_json::json;
    use std::{
        env, fs,
        io::{BufRead, BufReader, Write},
        path::Path,
        process::{Child, Command, Stdio},
        time::{Duration, Instant},
    };
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

    const MIB: usize = 1 << 20;
    const TILE: usize = 16 * MIB;
    type Addr = u64;
    type ContextPtr = *mut std::ffi::c_void;

    // Each tile has its own pattern. Read back every byte at the original VA
    // on either side of a forced switch, including the ragged final tile.
    unsafe fn worker(big: bool) -> Result<()> {
        let lib = libloading::Library::new(
            Path::new(&env::var_os("SystemRoot").context("Windows root")?)
                .join("System32")
                .join("nvcuda.dll"),
        )?;
        macro_rules! api {
            ($name:literal, $($ty:ty),*) => {
                *lib.get::<unsafe extern "system" fn($($ty),*) -> i32>($name.as_bytes())?
            };
        }
        macro_rules! check {
            ($call:expr) => {{
                let status = $call;
                ensure!(status == 0, "{} returned {}", stringify!($call), status);
            }};
        }
        let mut ctx = std::ptr::null_mut();
        check!(api!("cuInit", u32)(0));
        check!(api!("cuDevicePrimaryCtxRetain", *mut ContextPtr, i32)(
            &mut ctx, 0
        ));
        check!(api!("cuCtxSetCurrent", ContextPtr)(ctx));
        let info = api!("cuMemGetInfo_v2", *mut usize, *mut usize);
        let (mut free, mut cap) = (0, 0);
        check!(info(&mut free, &mut cap));
        ensure!(cap > 0 && free <= cap);
        let n =
            if big {
                let mut m = MEMORYSTATUSEX {
                    dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
                    ..std::mem::zeroed()
                };
                ensure!(GlobalMemoryStatusEx(&mut m)!=0 && free>cap*4/5 &&
                m.ullAvailPhys.min(m.ullAvailPageFile) as usize>cap*2,
                "requires idle GPU and at least two card capacities of available RAM and commit");
                cap + 64 * MIB + 13
            } else {
                TILE
            };
        let mut base = 0;
        let alloc = api!("cuMemAlloc_v2", *mut Addr, usize);
        let fill = api!("cuMemsetD8_v2", Addr, u8, usize);
        let read = api!("cuMemcpyDtoH_v2", *mut u8, Addr, usize);
        let started = Instant::now();
        check!(alloc(&mut base, n));
        let mut buf = vec![0u8; TILE];
        for pass in 0..2 {
            if pass == 0 {
                for i in (0..n).step_by(TILE) {
                    let len = TILE.min(n - i);
                    check!(fill(base + i as u64, pattern(i), len));
                }
            }
            check!(info(&mut free, &mut cap));
            for i in (0..n).step_by(TILE) {
                let len = TILE.min(n - i);
                check!(read(buf.as_mut_ptr(), base + i as u64, len));
                ensure!(
                    buf[..len].iter().all(|&v| v == pattern(i)),
                    "changed bytes at tile {i}, pass {pass}"
                );
            }
            println!(
                "{}",
                json!({"phase":pass,"logical_bytes":n,"total_bytes":cap,
                "free_bytes":free,"elapsed_ms":started.elapsed().as_millis()})
            );
            std::io::stdout().flush()?;
            if pass == 0 {
                let mut line = String::new();
                ensure!(std::io::stdin().read_line(&mut line)? > 0);
            }
        }
        check!(api!("cuMemFree_v2", Addr)(base));
        check!(api!("cuDevicePrimaryCtxRelease_v2", i32)(0));
        Ok(())
    }
    fn pattern(offset: usize) -> u8 {
        ((offset / TILE * 113 + 89) % 251 + 1) as u8
    }

    struct Client(Child);
    impl Drop for Client {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    impl Client {
        fn start(root: &Path, dll: &Path, kind: &str) -> Result<Self> {
            let mut child = Self(
                Command::new(env::current_exe()?)
                    .arg(kind)
                    .env("LOCALAPPDATA", root)
                    .env("CUDA_INJECTION64_PATH", dll)
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .spawn()?,
            );
            let line = BufReader::new(child.0.stdout.as_mut().unwrap())
                .lines()
                .next()
                .context("probe stopped before verification")??;
            let v: serde_json::Value = serde_json::from_str(&line)?;
            ensure!(v["phase"] == 0);
            if kind == "--large" {
                ensure!(v["logical_bytes"].as_u64() > v["total_bytes"].as_u64());
            }
            println!("{kind} {line}");
            child.state(root, "active", 1)?;
            Ok(child)
        }
        fn state(&self, root: &Path, expected: &str, turn: u32) -> Result<()> {
            let file = root
                .join("vramshift-auto")
                .join(format!("app-{}", self.0.id()));
            for _ in 0..100 {
                if let Ok(text) = fs::read_to_string(&file) {
                    let f: Vec<_> = text.trim().split('\t').collect();
                    if f.len() == 5 && f[0] == expected && f[2].parse::<u32>()? >= turn {
                        println!(
                            "{} {} turn {} tracked {} MiB",
                            self.0.id(),
                            expected,
                            f[2],
                            f[3]
                        );
                        return Ok(());
                    }
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            anyhow::bail!("worker did not reach {expected} on turn {turn}")
        }
        fn finish(&mut self) -> Result<()> {
            self.0.stdin.take().unwrap().write_all(b"verify\n")?;
            let line = BufReader::new(self.0.stdout.take().unwrap())
                .lines()
                .next()
                .context("probe stopped before second pass")??;
            println!("{line}");
            ensure!(serde_json::from_str::<serde_json::Value>(&line)?["phase"] == 1);
            ensure!(self.0.wait()?.success());
            Ok(())
        }
    }

    pub fn run() -> Result<()> {
        let arg = env::args_os()
            .nth(1)
            .context("pass an absolute path to nvsb-apps.dll")?;
        if arg == "--large" || arg == "--peer" {
            return unsafe { worker(arg == "--large") };
        }
        let dll = Path::new(&arg);
        ensure!(dll.is_absolute() && dll.is_file() && dll.ends_with("nvsb-apps.dll"));
        let base = tempfile::tempdir()?;
        let settings = base.path().join("vramshift-auto");
        fs::create_dir(&settings)?;
        fs::write(
            settings.join("enabled"),
            dll.to_str().context("non-Unicode path")?,
        )?;
        fs::write(settings.join("rules"), "")?;
        let mut big = Client::start(base.path(), dll, "--large")?;
        let mut peer = Client::start(base.path(), dll, "--peer")?;
        big.state(base.path(), "parked", 1)?;
        peer.finish()?;
        big.finish()?;
        println!("PASS full-range handoff");
        Ok(())
    }
}
