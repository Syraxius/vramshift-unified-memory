# How much CUDA work should be ready?

> Archived v1 source experiment. The results below describe the build tested here. For the released scheduling policy see [v1.0.0-alpha.2 measurements](65-release.md).

**A short queue helped when the background producer also gave the next opening to the interactive process.** The effect depended on the length of each operation. A second process could respond much sooner during a chain of short matrix multiplies. During longer multiplies, most requests arrived and finished before the producer had another chance to act.

This is a standalone Windows experiment. It uses two CUDA programs with their own contexts and a controlled request signal. It makes no changes to installed applications. The [earlier Glimmer and Wan comparison](59-windows-scheduling.md) measured real application requests. The times here are for matrix operations.

## Turning a CPU ready queue into a CUDA admission decision

A host can see a new submission, outstanding work on streams it controls and completion of a recorded event. A submission can contain a whole graph. Within a kernel the GPU schedules blocks and warps, with residency depending on resources including registers and shared memory. See NVIDIA's [execution model](https://docs.nvidia.com/cuda/cuda-programming-guide/03-advanced/advanced-kernel-programming.html), [streams and priorities](https://docs.nvidia.com/cuda/cuda-programming-guide/02-basics/asynchronous-execution.html) and [event semantics](https://docs.nvidia.com/cuda/cuda-driver-api/cuda_driver_api/group__CUDA__EVENT.html).

Count outstanding submissions at the boundary we control. A window of two admits at most two operations with unobserved completions. One may be running while the next is ready. Both can also be waiting behind an earlier dependency. The controller cannot distinguish those cases from a pending event alone.

The [Lean proof](../../VRAMShift/ReadyWindow.lean) considers a single ordered bottleneck with continuous demand, constant service time `d > 0` and a delay `r` to return a credit after completion. The smallest gap-free window is

```text
outstanding = 1 + ceil(r / d)
```

One queued operation covers the refill delay exactly when `r ≤ d`. A 15 µs refill needs one spare at 40 µs per operation. A 21 µs refill needs three spares at 10 µs. The proof also bounds outstanding work if observations lag and gives a feasibility check for a queueing budget. If each piece can block the next request for up to `b`, the conservative charge is `outstanding × b`. When the minimum window exceeds the budget, a fixed depth cannot certify both objectives under these assumptions. Neither GPU service times nor Windows scheduling have those guarantees.

## What a second process experienced

We tried a direct launch and windows of 1, 2, 4, 8, 16, 32 and 64. In three calibration pairs the small request arrived after the 24th observed background completion. From those observations we chose the smallest tested window with at least 10% lower median response time and at most 2% higher median total time in **each** calibration pair. The thresholds were chosen after calibration. We kept the choices fixed for all subsequent pairs. This is an offline selection test.

| Background matrix | Window | Early arrival, after 11 | Late arrival, after 43 |
| --- | ---: | ---: | ---: |
| 1024 × 1024 | 2 | 649 → 127 µs | 338 → 128 µs |
| 4096 × 4096 | 1 | 369 → 142 µs | 1,153 → 128 µs |

Both programs finished within 1.1% of the direct total time in all four comparisons. But these arrivals follow a completion. At depth one the background queue is empty at that instant. The producer also stops refilling until the answer comes back. Both details matter.

### When requests arrive independently

We repeated the comparison with a dedicated host thread issuing requests on a clock. In the first series the background producer refilled every available slot. Only two of six comparisons met both criteria. In the second series the requester also signaled its intent immediately before dispatch. The producer could defer one new submission until the reply returned, checking a 2 ms time budget. Already submitted work continued.

Each row compares medians of eight trials in one fresh process pair. The final column counts trials in which the producer actually observed the signal before a new submission.

| Matrix | Pair | Direct response | Window plus priority | Change in total time | Held back work |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1024 | 1 | 380 µs | 158 µs | +2.35% | 8/8 |
| 1024 | 2 | 354 µs | 160 µs | −0.06% | 8/8 |
| 1024 | 3 | 425 µs | 159 µs | −0.01% | 8/8 |
| 4096 | 1 | 449 µs | 388 µs | +2.25% | 1/8 |
| 4096 | 2 | 430 µs | 421 µs | +1.81% | 2/8 |
| 4096 | 3 | 341 µs | 557 µs | +1.32% | 1/8 |

For short operations the response improved by 55–63%. The first pair missed the total-time target. No large-operation pair met both criteria. Different pairs ran the two series, so compare each with its own direct control. These small samples do not estimate tail latency in deployed workloads.

### What can this test establish?

The [application criteria](59-windows-scheduling.md#interactive-latency-and-background-throughput) require earlier first output and earlier completion on the same interactive request, plus better aggregate background throughput. This probe produces only one result and measures the combined finish. It can screen a candidate for a faster response and equal or shorter total time. It cannot establish both interactive endpoints separately. The 2% calibration allowance above applied only to the original experiment.

With the original choices and independent arrivals plus priority, two of three short-operation pairs and zero of three long-operation pairs passed this screen. No tested window passed it in all three pairs for either size. These comparisons use within-pair medians. Small differences around zero can be measurement noise. In this experiment the long job was already in progress, so the controller could delay its next submission. The experiment did not measure delaying an entire application's startup.

### Why one stream can mislead

In an ordered stream, 40 remaining 4096 × 4096 products could sit ahead of the small request. Limiting submissions to two cut the median response from 88.70 to 2.23 ms with total time close to 142 ms. With a separate equal-priority stream in the same context the corresponding numbers were 2.21 and 2.21 ms. A separate high-priority stream gave 0.244 and 0.217 ms. A stream priority is a hint. Separate processes have separate contexts and may be [time-sliced](https://docs.nvidia.com/deploy/mps/595/architecture.html).

## Implications for VRAMShift

* Keep application startup, VRAM admission and submission depth separate. A process waiting for input needs no compute credit. Its allocations still count. A pending event cannot authorize eviction.
* At an eligible boundary, favor an interactive request, then already resident ready work. Age waiting work so a stream of new requests cannot exclude it indefinitely. Admit new producers only with a valid memory grant and evidence of spare capacity on the resource they need.
* Estimate outstanding service time per device and type of work. Copies can overlap some compute. Short launches can be grouped for observation. Preserve stream order, capture semantics and all dependency-producing operations.
* Return credit only for an observed completion of that submission. Use a bounded delay when independence is known. The probe knows about a request before dispatch. An automatic CUDA worker may only see its first CUDA call. It cannot interrupt arbitrary submitted graphs or recover time already spent waiting for memory.
* Test a live policy against direct launches and identical outputs with independently timed requests before enabling it. Use the direct path where a bounded queue repeatedly misses either objective.

## Reproduce

Windows 11 Pro 26300.10251, RTX 4090 24 GiB, WDDM, driver 621.47, CUDA Toolkit 12.3, cuBLAS version 120304. The [Rust example](../../maintainer/examples/ready_window.rs) was developed on base `4916fa4ca1e6a7267f8d7737e7258bc888d30490`. The modes were added in the order below. No scheduling DLL was loaded. Use an idle GPU and an isolated shell without CUDA injection. The example takes an absolute path to a trusted cuBLAS installation.

```powershell
cargo build --locked --release --manifest-path maintainer/Cargo.toml --example ready_window
$bench = '.\maintainer\target\release\examples\ready_window.exe'
$blas = Join-Path $env:CUDA_PATH 'bin\cublas64_12.dll'
& $bench $blas
1..3 | ForEach-Object { & $bench $blas --process }
& $bench $blas --process 11
& $bench $blas --process 43
1..3 | ForEach-Object { & $bench $blas --timed }
1..3 | ForEach-Object { & $bench $blas --defer }
```

Each invocation warms the GPU and tests 1024 then 4096. Each trial runs 64 dependent FP32 products plus one independent 512 × 512 product. Inputs are all ones. Each product adds exactly one to each element of its output. Both entire matrices are read back after timing. The first invocation alternates stream order each round. All invocations rotate the starting depth over eight rounds. Zero identifies the direct control, which submits all work and records only the requested progress marker, if any. Finite windows record an event per operation.

For clock arrivals, the eight offsets use 37, 59, 21, 67, 46, 29, 74 and 52 times 29 µs or 1,420 µs respectively for the two sizes. The clock starts before the first bulk submission. Reply time includes requester scheduling and pipe overhead. Total time ends after both jobs finish. No process startup, warmup or readback is timed.

The [measurements](../../evidence/residency/windows-ready-window.json) contain 1,792 trials and 3,584 verified output matrices. Each series lists rows by window, then samples by round. Recompute the choices and check the arrival and hold records with `cargo test --locked --release --manifest-path maintainer/Cargo.toml --test ready_window -- --nocapture`.
