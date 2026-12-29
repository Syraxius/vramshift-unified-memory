# Answering a question while video generation continues

> Archived v1 source experiment. The results below describe the build tested here. For the released scheduling policy see [v1.0.0-alpha.2 measurements](65-release.md).

**Windows 11 Pro build 26300 · NVIDIA RTX 4090 · 24 GiB · driver 621.47 · source experiment**

## What changed for the person waiting?

**Four of ten replies both started streaming sooner and finished sooner.** Nine finished sooner. The ten renders together took 1.56% longer, so this timing policy remains opt-in. Both processes stayed alive and every reply finished while Wan was rendering. All 128-token answers and all nine decoded frames matched their controls.

### Interactive latency and background throughput

Measure an interactive request from arrival to its first visible token and to its full answer. Count a win only when both improve on the same request. For background work, compare the time to finish a fixed amount of work. A later start or slower individual step is acceptable if the whole batch finishes sooner. Equal batch time preserves throughput.

| LLM with Wan | First token sooner | Reply sooner | Both sooner | Direct render time | Paced render time |
| --- | ---: | ---: | ---: | ---: | ---: |
| Glimmer | 2/5 | 4/5 | 2/5 | 109.359 s | 111.332 s |
| Qwen | 2/5 | 5/5 | 2/5 | 66.378 s | 67.137 s |
| **All** | **4/10** | **9/10** | **4/10** | **175.736 s** | **178.469 s** |

These are sums of independent, non-overlapping interrupted renders. They exclude test setup and uninterrupted controls. Because the answer always finished first, the render clock ran until both jobs finished. History polling and launch variability limit precision. For a live batch with overlapping jobs, measure from batch availability through the final background completion, including time waiting for admission. The [evidence replay](../../maintainer/src/evidence/residency.rs) reports these paired comparisons under `service_objectives`.

### Median timings

The following medians include all five comparisons per model, including the two repeats at step 6. This gives that arrival point three times the weight of step 3 or 12.

| Model with Wan | Direct reply | VRAMShift reply | First token, direct → VRAMShift | Both finished, direct → VRAMShift |
| --- | ---: | ---: | ---: | ---: |
| Glimmer 30B | 7.002 s | **6.123 s** | 672 → 725 ms | 21.499 → 21.206 s |
| Qwen3 4B | 1.200 s | **0.832 s** | 56 → 60 ms | 13.214 → 13.298 s |

VRAMShift used `driver` mode here. Windows managed memory in both arms. VRAMShift paced the renderer's CUDA submissions while the LLM was active. The strongest result was time to a complete answer. These runs do not establish a consistent reduction in time to finish both jobs.

### Three different arrival points

Each row shows medians across sampler steps 6, 12 and 3. Compare rows within one model. A smaller number is better.

| Model | Scheduling | First token | Longest gap | Full reply | Both finished |
| --- | --- | ---: | ---: | ---: | ---: |
| Glimmer 30B | Direct | 672 ms | 83 ms | 7.002 s | 21.499 s |
| Glimmer 30B | Windows priority | 1,043 ms | 436 ms | 10.562 s | 23.402 s |
| Glimmer 30B | VRAMShift `driver` | 291 ms | 57 ms | **3.639 s** | 20.828 s |
| Qwen3 4B | Direct | 48 ms | 19 ms | 1.190 s | 13.268 s |
| Qwen3 4B | Windows priority | 60 ms | 20 ms | 1.200 s | 13.185 s |
| Qwen3 4B | VRAMShift `driver` | 63 ms | 18 ms | **0.744 s** | 13.064 s |

This is one launch per cell on one GPU. In particular, Qwen's 0.20 s difference in combined time is around the resolution of the render completion check. The first block used an earlier worker. The second and third used the same worker identity as the package. The file digests are recorded separately. Some launches overlapped CPU checks and builds.

### Repeating step 6 with the packaged worker

The second series used fresh processes. VRAMShift ran first in both Glimmer comparisons. The Qwen comparisons switched order, with VRAMShift first in block 4 and direct first in block 5.

| LLM | Block | First token, direct → VRAMShift | Reply, direct → VRAMShift | Both finished, direct → VRAMShift |
| --- | --- | ---: | ---: | ---: |
| Glimmer | 4 | 1.175 → 4.266 s | 11.951 → 9.840 s | 24.359 → 25.788 s |
| Glimmer | 5 | 0.249 → 3.607 s | 6.137 → 9.447 s | 19.521 → 24.246 s |
| Qwen | 4 | 56 → 56 ms | 1.205 → 1.189 s | 13.139 → 14.153 s |
| Qwen | 5 | 65 → 57 ms | 1.200 → 1.128 s | 13.214 → 13.572 s |

Both packaged Glimmer trials spent most of the time to first token in llama.cpp prompt evaluation (4.245 s and 3.584 s). Neither recorded a scheduler wait in the LLM. The renderer did yield. These observations locate the delay in the request but do not isolate its hardware cause. All four repeat pairs took longer to finish both jobs with timing enabled. The data include calibration runs and separate mode checks as block 0, outside the paired comparisons.

### Separating the mechanisms

* **Single process.** The five Qwen controls (direct, observe, upload offset, driver and managed) finished in 0.518–0.530 s with matching replies and zero waits. This sample establishes no single-model speedup.
* **Managed memory.** A separate step 6 launch using VRAMShift's allocator finished the Glimmer reply in 5.442 s and both jobs in 22.197 s. Qwen took 2.030 s and 16.024 s. Both retained mappings. Neither recorded early restore bytes. The early restore paths have deterministic fault tests and still need a qualifying GPU workload.
* **Upload overlap.** Two equal-priority processes each alternated between two 256 MiB pinned inputs. Each of eight iterations uploaded an input on a nonblocking stream, synchronized and performed four dependent 4096 × 4096 FP32 matrix multiplies. Across both processes that is 4 GiB and 64 multiplies. The clock runs from the first launch to the last synchronization. After timing, the harness checked every element of both output matrices per process. All matched.

| Two-process test | Direct | Observe | Initial upload offset only | Driver |
| --- | ---: | ---: | ---: | ---: |
| First order | 321.0 ms | 328.0 ms | 199.6 ms | 217.0 ms |
| Reverse order | 380.3 ms | 381.0 ms | 204.9 ms | 193.8 ms |

Each cell is the median of five paired runs following three warmups. A new pair of processes ran each cell. Offsetting colliding uploads saved **38% and 46%** on this transfer-heavy workload. The application measurements above include their own I/O, kernels and dependencies.

## What the scheduler changes

When an interactive request arrives, the Windows driver may already have a queue of video work. VRAMShift can see the next submission while it is still in the application. It can briefly delay that submission so the higher-priority process has a chance to submit its next batch.

In this experiment, memory ownership is a separate choice made at launch. The timing signal never grants VRAM, skips a memory check or proves a CUDA context safe to evict. A driver-backed process cannot turn into a managed process mid-job.

## How we measured it

Each trial started a new llama.cpp server (build `b4db4eb`) and ComfyUI 0.49.0 with its standard allocator. Muse Glimmer 1.5 30B Q4_K had a context of 131,072 tokens. Qwen3 4B had 8,192. Both ran with three CPU threads, one client and full GPU offload requested. The [video workflow](../../workflows/wan.json) used Wan 2.1 14B FP8 at 320 × 192, nine frames and 24 sampling steps.

Each launch included a coding question and an uninterrupted render, then the same question during a second render. The question arrived at sampler step 6, 12 or 3 in successive blocks. We varied the order of the three policies. Direct runs checked that the VRAMShift worker was absent from both processes. The Windows priority control raised only the LLM's [GPU scheduling class](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmthk/nf-d3dkmthk-d3dkmtsetprocessschedulingpriorityclass) to above normal and checked the setting. The VRAMShift arm used high priority for the LLM and normal priority for the renderer, leaving memory management to Windows.

The [trial data](../../evidence/residency/windows-phases.json) include the executable, graph, model reply and RGB digests, worker identities, timings and counters. Each launch checks all 128 streamed tokens against its own uninterrupted reply and compares the decoded RGB frames in order. We also compare digests across arms. Each column has its own median. The reply clock starts when the question is sent. The combined clock starts when the second render is submitted. It includes waiting for the render to finish, with up to about 0.2 seconds of history polling. The longest gap is the largest interval between output chunks after streaming starts.

## Where the boundary sits

| Lab mode | Memory ownership | Timing behavior |
| --- | --- | --- |
| `native` | Windows | Unmodified processes |
| `priority` | Windows | Raise only the LLM's GPU priority |
| `observe` | Windows | Sample completions and count opportunities without waiting |
| `once` | Windows | Give the first large upload a head start when uploads collide |
| `driver` | Windows | Add priority-based delays for competing compute submissions |
| `pressure` | Windows | [Sample unfinished work](62-pressure.md) on a lower-priority stream and reserve delay for an interactive peer |
| `elastic` | VRAMShift | Use the [existing elastic worker](58-elastic.md) |
| `managed` | VRAMShift | Add timing hints, measured retention and optional early restore to elastic admission |

These are opt-in research modes for independent workloads. Keep the usual worker for applications that require managed parking. An opt-in driver-backed client does not join the managed reservation ledger. Use the same mode on both sides of a comparison and a fresh private session for each arm. Leaving `VRAMSHIFT_PHASES` unset preserves the ordinary policy. The lab clears inherited overrides and sets options only for its own children.

The [Windows adapter](../../experiment/phase_windows.h) pairs up to two workers in a session on one visible GPU. It uses short-lived generation and activity signals. It measures the interval to the next observed completion of sampled CUDA events. This interval includes host scheduling. Repeated slow samples of the same graph on the same stream extend the activity window. Legacy streams publish activity without an extra event. Capturing streams, competing local submissions and unknown contexts skip timing work. In the original experiment, requests for delay are capped at 16 ms per compute decision, 24 ms for an initial upload and 218 ms per 250 ms accounting period. A stalled Windows thread can wake late. These limits apply to requested delays.

The [managed path](../../experiment/phase_restore.h) can prepare up to 256 MiB of complete mappings after a handoff. It first needs a warm measurement, a shared lease, a seat, both reservation extents and a fresh memory check for the full working set. The application stays closed. If demand does not return within 200 ms after staging, or a writer needs the device, the controller cancels the prefix before releasing its grant. [Retention](../../experiment/auto_retention.h) ranks complete mappings by estimated transfer savings per occupied byte when both transfer costs have samples.

The [Lean model](../../VRAMShift/Pipeline.lean) proves the strict compute priority order, the per-period accounting bound, the necessary conditions for staging and the capacity bound under any retention order. It also proves an optimal schedule for two independent, constant-duration stages under ideal overlap. Real GPU timing, kernel independence, OS scheduling and CUDA calls remain measurement and testing obligations.

## Repeat the comparison

Use an isolated source kit and the [same inputs as experiment 58](58-elastic.md). Set the paths to your own binaries and models. For ComfyUI, use the interpreter that owns the CUDA process. Run each arm separately on an otherwise idle card. This Rust lab uses a dedicated coding prompt and stream clock. Compare all arms in the same harness.

```powershell
$context = 131072
foreach ($step in 6, 12, 3) {
    foreach ($arm in 'native', 'priority', 'driver') {
        & $lab compare $arm $kit $server $gguf $context --step $step --single $interpreter $main $paths $graph
        if ($LASTEXITCODE) { throw "Comparison failed for $arm at step $step" }
    }
}
```

Use `8192` for the Qwen run. Check `matched`, `measurement.replied_during_render`, the reply digest and all frame digests before comparing timings. Compare `steps` before and after the measured work. A worker registration alone does not demonstrate a timing intervention. In the raw evidence the nine counters are mode, completion samples, waits, elapsed wait in microseconds, slow observations, early bytes, retained bytes, upload offsets and collisions. The CLI gives these fields names.

Run `vramshift-lab evidence` at the repository root to replay the checks and medians. The [policy tests](../../tests/phase_stub.c), [Windows event tests](../../tests/phase_windows_stub.c) and [restore tests](../../tests/phase_restore_stub.c) use deterministic faults, including a peer exiting during a wait, a recycled upload claim, a failed mapping, an incomplete reservation and an expired restore.
