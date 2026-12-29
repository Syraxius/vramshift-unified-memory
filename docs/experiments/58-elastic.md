# Asking a local LLM a question while Wan renders

> Archived v1 source experiment. The results below describe the build tested here. For the released scheduling policy see [v1.0.0-alpha.2 measurements](65-release.md).

**Windows · RTX 4090 · 24 GiB · driver 621.47 · opt-in source build**

**The full Glimmer answer arrived 4.69 seconds earlier.** With ComfyUI 0.49.0 and its default CUDA allocator, finishing the video took about 22 seconds either way. The time to start streaming went up. The difference in time to finish both jobs is smaller than the polling interval.

### One question during a video render

The table shows medians of three launches per row. The uninterrupted column is the first render with the LLM loaded and idle. The other columns are measured during the second render. Each column has its own median.

| LLM | Mode | Uninterrupted | First token | Full reply | Both finished |
| --- | --- | ---: | ---: | ---: | ---: |
| Glimmer 30B | Direct | 17.72 s | 0.58 s | 9.87 s | 21.91 s |
| Glimmer 30B | Elastic | 14.04 s | 2.86 s | 5.18 s | 21.82 s |
| Qwen3 4B | Direct | 14.00 s | 0.063 s | 1.20 s | 13.37 s |
| Qwen3 4B | Elastic | 13.74 s | 1.09 s | 1.60 s | 15.98 s |

The smaller model shows where the improvement came from. In a separate baseline launch with the fixed worker, Qwen and Wan took **57.34 s** together. Even the uninterrupted control took **52.70 s**. The new worker routed 53,135 allocations to CUDA's default pool during each timed render. That closed most of the gap on the control. Both processes still changed turns when the question arrived, and direct execution finished both jobs **2.61 s earlier**. The policy changed several things together, so these measurements cannot attribute the entire improvement to pool reuse.

The Glimmer totals ranged from 21.59 to 23.41 s directly and 21.49 to 21.88 s with sharing. Qwen ranged from 13.09 to 14.60 s directly and 15.95 to 16.30 s with sharing. The direct controls include earlier launches with the same inputs and one fresh comparison per model. These are descriptive medians on one machine.

### What if ComfyUI uses its static allocator?

We repeated the workflow with `cudaMallocAsync`, dynamic VRAM, asynchronous offload and pinned memory disabled in ComfyUI. Each cell shows the time to finish **both** the video and the reply. Compare across each row. Switching allocators changes the workload itself.

| LLM | Direct | Fixed worker | Elastic worker |
| --- | ---: | ---: | ---: |
| Glimmer 30B | 33.94 s (3 runs) | 28.50 s (3) | 27.10 s (1) |
| Qwen3 4B | 19.51 s (3 runs) | 24.05 s (2) | 19.49 s (1) |

In the Qwen probe, both workers held unequal reservations throughout the measured interval. Each stayed on its first turn. The first token arrived in 57 ms, close to 53 ms directly. Glimmer still needed a handoff. These single elastic probes illustrate the two paths. They do not establish a repeatable advantage. Both direct and elastic runs finished sooner with ComfyUI's default allocator.

### The original four-client regression

We also [replayed the earlier workload](../../evidence/residency/windows-four-elastic.json) with its original llama.cpp b13468 executable, Qwen3 4B, 8,192 tokens split across four slots and normal priority for both processes. These are individual probes, separate from the one-question series.

| Four simultaneous requests at step 6 | Direct | VRAMShift |
| --- | ---: | ---: |
| [Earlier fixed worker](57-residency.md#a-video-render-is-a-different-workload) | 12.96 s | 59.93 s |
| New elastic worker | 13.05 s | 18.35 s |

All four measured answers matched across modes and all nine frame hashes agreed. Both modes answered while the render was running. Four direct replies and three managed replies differed from their own batched warmups. **Neither arm passed the full output check.** The lab returns a failure for each. The timings help diagnose the regression and do not qualify the build.

## What the clocks measure

Each launch starts a fresh llama.cpp server and a fresh ComfyUI. We first ask the LLM a coding question alone and render a short video without an interruption. We then submit the same workflow and send the same question at step 6 of 24. The two processes stay alive throughout.

- **First token** measures the wait from asking the question until the first streamed output.
- **Full reply** measures the wait for all 128 tokens, including that initial wait.
- **Both finished** measures the interrupted render from submission through completion. Every answer arrived while the job was still running. Adding the reply time again would double count it.

We used llama.cpp b4db4eb with one slot, three CPU threads and GPU offload. Muse Glimmer 1.5 30B Q4_K had 131,072 tokens of context. Qwen3 4B had 8,192. We used the [Wan workflow](../../workflows/wan.json) with Wan 2.1 14B FP8 at 320 × 192, nine frames, no custom nodes, previews disabled and no ComfyUI execution cache. Model loading in the workflow counts toward the render. Server startup and control runs are outside the timed interval. History polling can add up to about 0.2 seconds, so small differences need care.

**Direct** runs used the Windows NVIDIA driver without the VRAMShift worker. Each managed run used an isolated automatic session with the LLM at high priority and ComfyUI at normal priority. The probe checked the loaded modules and the identities of the CUDA workers. We compared the decoded RGB data and the complete replies against their own controls and across modes for each model. [Individual measurements and output hashes](../../evidence/residency/windows-elastic.json) are checked by `vramshift-lab evidence`.

## What changed

1. **Share the remaining space.** A small, stable process can surrender part of its reservation to a fresh second client. The new client probes the available range, acquires both complementary range locks and checks the rounded charge against the reservation and a fresh CUDA memory reading. The check includes reserved pool pages. Missing information or a failed check sends growth through the ordinary exclusive path.
2. **Leave short-lived work in CUDA.** Eligible allocations from the default stream-ordered pool can use CUDA's own reuse mechanism. The routing decision checks observed use plus the request against the smaller of 2 GiB and one twelfth of device memory. That threshold controls routing. CUDA can reserve a larger physical pool. A low-memory query can trim unused pages and then measure again.
3. **Move less on a handoff.** A returning small worker can advertise its demand. The outgoing process first charges mappings that must stay resident, then keeps whole eligible mappings within the remaining allowance. A recall saves only those optional mappings. The protected ones stay in place. A large interactive client can prepare transfer storage after releasing the GPU.
4. **Avoid two simultaneous pauses.** When both clients want to grow, only one can defer yielding, for at most one quantum. It still needs the other reservation to grow beyond its budget. When a regular waiter is present, the interactive client's extra idle delay after a restore is capped at 280 ms. The protected start and the checks for unfinished work still apply.

These rules use allocation sizes, CUDA state, observed demand and priority. There are no model names, model-specific memory budgets or ComfyUI changes in the worker.

## Check the policy

The [Lean model](../../VRAMShift/Elastic.lean) proves the reservation bound under compatible locks, the rounded debit and observed free-space margin, bounds on retained mappings and scratch routing, and the limit on pause deferral. The [generated decision table](../../experiment/Automatic.lean) feeds the Windows worker. The model assumes accurate driver observations and functioning locks. It cannot reserve memory against an unrelated application, guarantee a CUDA allocation or prove a wall-clock speedup.

Run `./check.sh` to check the proofs, generated tables, native tests and evidence. The [arithmetic fixture](../../tests/auto_elastic_stub.c) checks padded allocations against an independent calculation. The [lock](../../tests/pair_budget_stub.c), [return](../../tests/auto_credit_stub.c) and [retention](../../tests/auto_retention_stub.c) fixtures exercise collisions, revocation, protected mappings and host memory pressure.

## Run a local comparison

Use the v1 Windows source kit and an idle GPU. Supply absolute paths to the lab, kit, server, GGUF, ComfyUI interpreter, main script, model paths file and trusted Wan API graph. Use the interpreter that owns the CUDA process and listening port. The lab gives each mode a temporary profile.

```powershell
& $lab compare native  $kit $server $gguf 8192 --single $interpreter $main $paths $graph
& $lab compare elastic $kit $server $gguf 8192 --single $interpreter $main $paths $graph
```

Use `131072` for the Glimmer configuration. Use `--single-static` in both commands to isolate ComfyUI's allocator settings. Without a single-client flag the render comparison uses the original four clients. The Rust lab uses its own queue programming prompt and WebSocket timing. The recorded interactive series used a separate queue exercise and history polling. Compare like runs within each harness.

The lab enables `VRAMSHIFT_ELASTIC=1` only for the managed child processes in the elastic arm. The ordinary worker keeps its existing policy. No Linux performance claim follows from these Windows measurements.
