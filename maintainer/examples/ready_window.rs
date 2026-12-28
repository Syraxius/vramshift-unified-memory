//! Standalone experiment 60. One CUDA context per process, no hooks.
//! Vary how much dependent work the producer submits before observing completion.
//! A small, independent product arrives at a progress marker or on its own clock.
use anyhow::{ensure, Context, Result};
use libloading::Library;
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};
use std::{
    env,
    io::{Read, Write},
    path::PathBuf,
    process::{Child, Command, Stdio},
    time::Instant,
};

const JOBS: usize = 64;
// Zero is the direct control. Record just the arrival marker in that case.
const WINDOWS: [usize; 8] = [0, 1, 2, 4, 8, 16, 32, JOBS];
const LANES: [&str; 4] = ["fifo", "independent", "priority", "process"];

// An already warm, independent CUDA process. Only the probe command and
// acknowledgement are timed. Reset and full readback happen between runs.
struct Peer(Child);

impl Peer {
    fn request(&mut self, op: u8) -> Result<()> {
        let mut ack = [0];
        self.0
            .stdin
            .as_mut()
            .context("Missing command pipe")?
            .write_all(&[op])?;
        self.0
            .stdout
            .as_mut()
            .context("Missing reply pipe")?
            .read_exact(&mut ack)?;
        ensure!(ack == [op], "Wrong reply");
        Ok(())
    }
}

impl Drop for Peer {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        let _ = self.0.wait();
    }
}

#[cfg(windows)]
fn check_native() -> Result<()> {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetModuleHandleA(module: *const u8) -> usize;
    }
    // SAFETY: static NUL-terminated module name. No ownership of the handle.
    ensure!(
        unsafe { GetModuleHandleA(b"nvsb-apps.dll\0".as_ptr()) } == 0,
        "Worker present"
    );
    Ok(())
}
#[cfg(not(windows))]
fn check_native() -> Result<()> {
    Ok(())
}

// Exclusive upper bound on submitted jobs after observing this many completions.
// The last few calls drain the same queue.
fn next_job(retired: usize, window: usize) -> usize {
    (retired + window).min(JOBS)
}

// An independent requester can arrive between completions. The response
// clock includes host wake-up jitter and pipe overhead. The optional
// priority hint is visible before the foreground process submits work.
fn timed_probe(
    peer: &mut Peer,
    urgent: &AtomicBool,
    n: usize,
    round: usize,
    bulk: impl FnOnce() -> Result<()>,
) -> Result<(u128, u128, u128)> {
    use std::{sync::mpsc::sync_channel, thread, time::Duration};
    let fraction = [37, 59, 21, 67, 46, 29, 74, 52][round];
    let offset = Duration::from_micros(if n == 1024 { 29 } else { 1420 } * fraction);
    let (tx, rx) = sync_channel::<Instant>(0);
    let (ready, start_signal) = sync_channel(0);
    thread::scope(|scope| {
        let handle = scope.spawn(move || -> Result<_> {
            ready.send(())?;
            let due = rx.recv()?;
            // The request clock runs on a dedicated host thread.
            let delay = due.saturating_duration_since(Instant::now());
            thread::sleep(delay.saturating_sub(Duration::from_millis(3)));
            while Instant::now() < due {
                std::hint::spin_loop();
            }
            urgent.store(true, Ordering::Release);
            let result = peer.request(b'P');
            urgent.store(false, Ordering::Release);
            result?;
            Ok(due.elapsed())
        });
        start_signal.recv()?;
        let start = Instant::now();
        tx.send(start + offset)?;
        bulk()?;
        let elapsed = start.elapsed();
        let reply = handle
            .join()
            .map_err(|_| anyhow::anyhow!("Probe thread failed"))??;
        ensure!(elapsed > offset, "Bulk finished before timed arrival");
        Ok((
            offset.as_nanos(),
            reply.as_nanos(),
            elapsed.max(offset + reply).as_nanos(),
        ))
    })
}

fn main() -> Result<()> {
    ensure!(cfg!(target_pointer_width = "64"));
    for key in ["CUDA_INJECTION64_PATH", "LD_PRELOAD"] {
        ensure!(
            env::var_os(key).is_none(),
            "Use an isolated process without {key}"
        );
    }
    let mut args = env::args_os().skip(1);
    let blas_path = PathBuf::from(
        args.next()
            .context("Pass the absolute path of the installed cuBLAS library")?,
    );
    ensure!(blas_path.is_absolute() && blas_path.is_file());
    let role = args.next().unwrap_or_default();
    let defer = role == "--defer";
    let timed = role == "--timed" || defer;
    let after = if timed {
        0
    } else if role == "--process" {
        args.next()
            .map(|n| n.to_string_lossy().parse::<usize>())
            .transpose()?
            .unwrap_or(24)
    } else {
        24
    };
    ensure!(
        (timed || (1..JOBS).contains(&after))
            && args.next().is_none()
            && (role.is_empty() || role == "--process" || role == "--probe" || timed),
        "Expected [--process [arrival from 1 to 63] | --timed | --defer]"
    );
    let child = role == "--probe";
    let mut peer = if role == "--process" || timed {
        Some(Peer(
            Command::new(env::current_exe()?)
                .arg(&blas_path)
                .arg("--probe")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()?,
        ))
    } else {
        None
    };
    let driver = if cfg!(windows) {
        PathBuf::from(env::var_os("SystemRoot").unwrap())
            .join("System32")
            .join("nvcuda.dll")
    } else {
        PathBuf::from("libcuda.so.1")
    };
    // SAFETY: x64 CUDA driver and cuBLAS v2 ABI. A private context owns all
    // streams, events and allocations. Neither handle nor pointer escapes.
    unsafe {
        let cuda = Library::new(driver)?;
        let blas = Library::new(blas_path)?;
        type H = usize;
        type Out = *mut H;
        macro_rules! api {
            ($library:ident, $f:ident $(, $t:ty)*) => {
                $library.get::<unsafe extern "system" fn($($t),*) -> i32>(stringify!($f).as_bytes())?
            };
        }
        macro_rules! check {
            ($f:ident($($v:expr),*)) => {{
                let status = $f($($v),*);
                ensure!(status == 0, "{} returned {}",stringify!($f),status);
            }};
        }
        // Resolve before timing. All CUDA calls remain on this thread.
        let init = api!(cuda, cuInit, u32);
        let create = api!(cuda, cuCtxCreate_v2, Out, u32, i32);
        let destroy = api!(cuda, cuCtxDestroy_v2, H);
        let range = api!(cuda, cuCtxGetStreamPriorityRange, *mut i32, *mut i32);
        let stream = api!(cuda, cuStreamCreateWithPriority, Out, u32, i32);
        let sync = api!(cuda, cuStreamSynchronize, H);
        let event = api!(cuda, cuEventCreate, Out, u32);
        let record = api!(cuda, cuEventRecord, H, H);
        let wait = api!(cuda, cuEventSynchronize, H);
        let alloc = api!(cuda, cuMemAlloc_v2, Out, usize);
        let fill = api!(cuda, cuMemsetD32_v2, H, u32, usize);
        let download = api!(cuda, cuMemcpyDtoH_v2, *mut f32, H, usize);
        let synchronize = api!(cuda, cuCtxSynchronize);
        let new_blas = api!(blas, cublasCreate_v2, Out);
        let close_blas = api!(blas, cublasDestroy_v2, H);
        let bind = api!(blas, cublasSetStream_v2, H, H);
        let version = api!(blas, cublasGetVersion_v2, H, *mut i32);
        let sgemm = api!(
            blas,
            cublasSgemm_v2,
            H,
            i32,
            i32,
            i32,
            i32,
            i32,
            *const f32,
            H,
            i32,
            H,
            i32,
            *const f32,
            H,
            i32
        );
        check!(init(0));
        check_native()?;
        let mut ctx = 0;
        check!(create(&mut ctx, 0, 0));
        let mut handles = [0; 3];
        let result = (|| -> Result<_> {
            let (mut low, mut high, mut library) = (0, 0, 0);
            check!(range(&mut low, &mut high));
            ensure!(high < 0, "No separate higher-priority stream");
            let mut streams = [0; 3];
            for i in 0..3 {
                check!(stream(&mut streams[i], 1, if i == 2 { high } else { 0 }));
                check!(new_blas(&mut handles[i]));
                check!(bind(handles[i], streams[i]));
            }
            check!(version(handles[0], &mut library));
            let mut events = [0; JOBS];
            for e in &mut events {
                check!(event(e, 2));
            }
            const N: usize = 4096;
            const P: usize = 512;
            let (mut input, mut bulk, mut probe) = (0, 0, 0);
            check!(alloc(&mut input, N * N * 4));
            check!(alloc(&mut bulk, N * N * 4));
            check!(alloc(&mut probe, P * P * 4));
            check!(fill(input, 1f32.to_bits(), N * N));
            check!(fill(bulk, 0, N * N));
            check!(fill(probe, 0, P * P));
            check!(synchronize());
            let product = |lane: usize, n: usize, dst: H| -> Result<()> {
                let dim = n as i32;
                // A and B are read-only ones. The sum adds exactly one to
                // every output element, so each bulk step depends on its predecessor.
                check!(sgemm(
                    handles[lane],
                    0,
                    0,
                    dim,
                    dim,
                    dim,
                    &(1.0 / n as f32),
                    input,
                    dim,
                    input,
                    dim,
                    &1.0,
                    dst,
                    dim
                ));
                Ok(())
            };
            let mut data = vec![0f32; N * N];
            if child {
                for _ in 0..12 {
                    product(0, P, probe)?;
                }
                check!(sync(streams[0]));
                check_native()?;
                let (mut rx, mut tx) = (std::io::stdin().lock(), std::io::stdout().lock());
                let mut op = [0];
                let mut expected = b'R';
                while rx.read(&mut op)? == 1 {
                    ensure!(op[0] == expected, "Probe command out of order");
                    expected = match op[0] {
                        b'R' => {
                            check!(fill(probe, 0, P * P));
                            check!(synchronize());
                            b'P'
                        }
                        b'P' => {
                            product(0, P, probe)?;
                            check!(sync(streams[0]));
                            b'V'
                        }
                        _ => {
                            check!(download(data.as_mut_ptr(), probe, P * P * 4));
                            ensure!(
                                data[..P * P].iter().all(|&x| x == 1.0),
                                "Peer output mismatch"
                            );
                            check_native()?;
                            b'R'
                        }
                    };
                    tx.write_all(&op)?;
                    tx.flush()?;
                }
                ensure!(expected == b'R');
                return Ok(json!(null));
            }
            let mut rows = Vec::new();
            for n in [1024, N] {
                for _ in 0..12 {
                    product(0, n, bulk)?;
                }
                for lane in 0..3 {
                    product(lane, P, probe)?;
                    check!(sync(streams[lane]));
                }
                check_native()?;
                // Rotate the starting window, alternate the lane order.
                for round in 0..WINDOWS.len() {
                    let lanes = if peer.is_some() { 3..4 } else { 0..3 };
                    for p in lanes {
                        let lane = if round % 2 == 0 || p == 3 { p } else { 2 - p };
                        for offset in 0..WINDOWS.len() {
                            let window = WINDOWS[(round + offset) % WINDOWS.len()];
                            check!(fill(bulk, 0, n * n));
                            check!(fill(probe, 0, P * P));
                            check!(synchronize());
                            if let Some(peer) = &mut peer {
                                peer.request(b'R')?;
                            }
                            let urgent = AtomicBool::new(false);
                            let mut hold_ns = None;
                            let mut run = |request: &mut dyn FnMut() -> Result<()>| -> Result<()> {
                                let mut issued = 0;
                                for retired in 0..JOBS {
                                    if !timed && retired == after {
                                        request()?;
                                    }
                                    let target = if window == 0 {
                                        JOBS
                                    } else {
                                        next_job(retired, window)
                                    };
                                    while issued < target {
                                        if defer
                                            && window != 0
                                            && hold_ns.is_none()
                                            && urgent.load(Ordering::Acquire)
                                        {
                                            let begin = Instant::now();
                                            // One bounded deferral per probe. The
                                            // producer owns all dependencies here.
                                            while urgent.load(Ordering::Acquire)
                                                && begin.elapsed().as_micros() < 2000
                                            {
                                                std::thread::yield_now();
                                            }
                                            hold_ns = Some(begin.elapsed().as_nanos());
                                        }
                                        product(0, n, bulk)?;
                                        if window != 0 || issued + 1 == after {
                                            check!(record(events[issued], streams[0]));
                                        }
                                        issued += 1;
                                    }
                                    if window != 0 || retired + 1 == after {
                                        check!(wait(events[retired]));
                                    }
                                }
                                check!(sync(streams[0]));
                                Ok(())
                            };
                            let (arrival, response, total) = if timed {
                                timed_probe(
                                    peer.as_mut().context("Missing timed peer")?,
                                    &urgent,
                                    n,
                                    round,
                                    || run(&mut || unreachable!()),
                                )?
                            } else {
                                let (mut arrival, mut response) = (0, 0);
                                let start = Instant::now();
                                run(&mut || {
                                    arrival = start.elapsed().as_nanos();
                                    let ask = Instant::now();
                                    // Hold further bulk submissions while servicing
                                    // the probe. Already submitted work is untouched.
                                    if let Some(peer) = &mut peer {
                                        peer.request(b'P')?;
                                    } else {
                                        product(lane, P, probe)?;
                                        check!(sync(streams[lane]));
                                    }
                                    response = ask.elapsed().as_nanos();
                                    Ok(())
                                })?;
                                (arrival, response, start.elapsed().as_nanos())
                            };
                            for (ptr, count, expected) in [(bulk, n * n, JOBS), (probe, P * P, 1)] {
                                if ptr == probe {
                                    if let Some(peer) = &mut peer {
                                        peer.request(b'V')?;
                                        continue;
                                    }
                                }
                                check!(download(data.as_mut_ptr(), ptr, count * 4));
                                ensure!(
                                    data[..count].iter().all(|&x| x == expected as f32),
                                    "Output mismatch"
                                );
                            }
                            rows.push(
                                json!({"n":n,"lane":LANES[lane],"round":round,"window":window,
                                "arrival_ns":arrival,"response_ns":response,"total_ns":total,"hold_ns":hold_ns}),
                            );
                        }
                    }
                }
            }
            check_native()?;
            Ok(
                json!({"cublas":library,"priority":high,"jobs":JOBS,"after":after,"defer":defer,
                "probe":P,"checked":rows.len()*2,"trials":rows}),
            )
        })();
        for handle in handles.into_iter().filter(|&h| h != 0) {
            check!(close_blas(handle));
        }
        check!(destroy(ctx));
        let report = result?;
        if !child {
            if let Some(peer) = &mut peer {
                drop(peer.0.stdin.take());
                ensure!(peer.0.wait()?.success(), "Probe failed");
            }
            println!("{}", report);
        }
    }
    Ok(())
}

#[test]
fn no_retirement_can_release_more_than_one_new_slot() {
    for w in WINDOWS.into_iter().skip(1) {
        assert_eq!(next_job(0, w), w);
        for i in 0..JOBS {
            let target = next_job(i, w);
            assert!(target > i && target - i <= w);
            assert!(next_job(i + 1, w) - target <= 1);
        }
        assert_eq!(next_job(JOBS, w), JOBS);
    }
}
