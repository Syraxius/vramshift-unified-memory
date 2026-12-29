# Can a renderer leave room for a question before it arrives?

> Archived v1 source experiment. The results below describe the build tested here. See the [release repeat of the Glimmer and Qwen3 comparisons](65-release.md#windows-on-24-gb) for current timings.

**Windows source experiment · RTX 4090, 24 GiB · Windows 11 Pro build 26300.10251 · NVIDIA driver 621.47**

When a question arrived during a Wan render, **Glimmer started and finished all four replies sooner** with the revised scheduler. Its median first token took **122 ms**, down from 842 ms on direct Windows and 969 ms with [our previous scheduling experiment](61-burst.md). The four interrupted videos finished in **84.71 seconds** combined, 12.9% less time than direct execution and 7.2% less than the previous policy.

**Qwen also answered sooner. Its two videos took about the same total time as direct Windows.** These measurements cover six question timings across two models on one PC. The new mode is opt-in. Windows managed GPU memory throughout.

[Glimmer timing chart](../media/glimmer-wan.svg) · [Compact chart](../media/glimmer-wan-compact.svg) · [All 21 launches](../../evidence/residency/windows-pressure.json)

## What the user saw

Each row gives **direct Windows → previous policy → revised policy**, with the same question sent at the indicated sampler step. The reply clock starts at the question. The video clock starts when the job is submitted and includes waiting for the result in ComfyUI history. All 128 tokens arrived before ComfyUI signalled success.

| LLM | Step of 24 | First token (ms) | Complete reply (s) | Video available (s) |
| --- | ---: | ---: | ---: | ---: |
| Glimmer | 3 | 643 → 592 → 297 | 9.89 → 4.80 → 2.91 | 23.77 → 21.63 → 20.40 |
| Glimmer | 6 | 6,312 → 730 → 121 | 14.85 → 7.46 → 2.73 | 28.04 → 24.65 → 20.07 |
| Glimmer | 9 | 302 → 1,659 → 104 | 7.58 → 4.25 → 3.01 | 21.13 → 20.96 → 20.75 |
| Glimmer | 12 | 1,041 → 1,209 → 124 | 10.40 → 7.72 → 5.63 | 24.35 → 24.08 → 23.49 |
| Qwen | 6 | 88 → 73 → 38 | 1.47 → 0.80 → 0.60 | 14.45 → 15.49 → 14.27 |
| Qwen | 12 | 81 → 55 → 39 | 1.67 → 0.78 → 0.61 | 13.90 → 13.60 → 14.02 |

**Where time still went.** Glimmer’s longest reply began in 124 ms, then spent 5.50 s decoding. Its longest gap between output chunks was 72 ms. A quick first token does not guarantee fast decoding. At step 12, Qwen’s video appeared 121 ms later than direct Windows even as the answer finished 1.06 s sooner.

## Did the renderer lose throughput?

We sum the elapsed time of independent video jobs. The success event is a separate cross-check on the effect of history polling. Each launch also runs an uninterrupted control video before the question trial.

| LLM and clock | Direct Windows | Previous | Revised |
| --- | ---: | ---: | ---: |
| Glimmer · 4 videos with questions | 97.30 s | 91.31 s | 84.71 s |
| Glimmer · same videos to success event | 94.24 s | 88.06 s | 81.78 s |
| Glimmer · 4 uninterrupted controls | 75.52 s | 75.83 s | 75.77 s |
| Qwen · 2 videos with questions | 28.35 s | 29.09 s | 28.29 s |
| Qwen · same videos to success event | 27.78 s | 28.61 s | 27.80 s |
| Qwen · 2 uninterrupted controls | 29.50 s | 29.49 s | 29.46 s |

For Qwen the two clocks disagree on the direction of the tiny change against direct Windows. The history clock saved 59 ms across both videos. The success clock added 18 ms. We count this as a tie.

## How much work is ready?

A task is **ready** once its dependencies are satisfied and before it starts executing. In a population of issued operations, the count with no observed completion includes four groups.

1. Waiting for dependencies.
2. Ready to start.
3. Already running.
4. Finished since the last observation.

Even when a monitor knows exactly how many operations are running and finished, it still needs to distinguish the first two groups. The [Lean proof](../../VRAMShift/ReadyWindow.lean) constructs examples with the same outstanding and running counts for every possible split between those two groups.

[CUDA stream queries](https://docs.nvidia.com/cuda/cuda-driver-api/cuda_driver_api/group__CUDA__STREAM.html) tell us whether earlier work on a stream has finished. A pending result alone cannot identify those groups. The worker therefore treats a pending stream as a reason to **briefly slow new submissions**. It never assumes one launch equals one free or busy GPU core.

### Before and during a request

* **Before.** The [Windows worker](../../experiment/phase_windows.h) samples compute calls from a lower-priority process while the higher-priority peer is present and quiet. After seven successful samples on the same stream it queries that stream, including the explicit legacy stream. A clear stream proceeds immediately. For unfinished work, it can request up to 2.8 ms of delay per decision in slices of at most 170 µs. This avoids waiting indefinitely for work that might depend on the very next submission. Seven samples trigger a check. The GPU can still have more than seven kernels outstanding.
* **During.** Once the higher-priority peer publishes activity, the early checks give way to the priority rule. A recent compute signal lasts 100 ms. A competing compute submission can request up to 4 ms of delay at a time. An upload conflict has its own 24 ms limit. The worker checks for a live peer, stream capture and context changes. It never requires a GPU-wide synchronization for this decision.
* **Across both.** The [delay budget](../../experiment/phase_policy.h) replenishes by 109 µs per 125 µs elapsed, up to a balance of 446,464 µs. Quiet checks can spend only the top 12,000 µs. That leaves 434,464 µs protected from quiet checks. An interactive request can use the remaining balance without waiting for the start of a new accounting window.

The [proofs](../../VRAMShift/ReadyWindow.lean) cover the probe rule, the reserve and the bound on total delay requested from a full balance, `446,464 µs + 109/125 × elapsed µs`. Actual host wake times, CUDA service rates and response times still require measurement. [The host tests](../../tests/phase_windows_stub.c) simulate a stalled stream, replacement of a peer, capture during a probe, early timer returns and an interactive arrival during a wait. [The parity test](../../tests/Pressure.lean) compares 110 successive budget decisions between Lean and C.

## Why change the budget?

The first variant used the same probes and 100 ms activity signal with a shared 3.488 s allowance in each four-second period. Early probes could spend the allowance before an interactive arrival. Here are all three comparisons against that variant, in **fixed → replenishing** order.

| Glimmer step | First token (ms) | Complete reply (s) | Video available (s) |
| --- | ---: | ---: | ---: |
| 3 | 2,356 → 297 | 8.71 → 2.91 | 27.08 → 20.40 |
| 6 | 4,341 → 121 | 7.00 → 2.73 | 26.11 → 20.07 |
| 12 | 197 → 124 | 6.20 → 5.63 | 24.18 → 23.49 |

The fixed variant’s two slow starts spent 2.34 and 4.34 seconds in prompt evaluation. The samples locate the delay within the request. They cannot isolate how much time went to GPU scheduling, memory movement or computation. This comparison changed the accounting rule. The comparison with experiment 61 also changed sampling and signal duration.

## Repeat and audit

* **Build.** Use commit `62fa737fc725626825eddcb31642b673b3f8d62b` for the measured scheduler. The records identify its parent `6be6e86cc3661898cefe7514052f4d78c04d2fc4` as the base. Use isolated Windows workers and a fresh session per launch. Keep the installed policy unchanged. The lab source identity hashes the concatenation of `experiment/live_windows.c` and `experiment/*.h` in C locale. The [records](../../evidence/residency/windows-pressure.json) include the lab DLL digests separately.
* **Workload.** Use the [experiment 61 inputs](../../evidence/residency/windows-burst.json). Start llama.cpp b4db4eb first with one slot, three CPU threads and GPU offload. Use Muse Glimmer 1.5 30B Q4_K with a 131,072-token context or Qwen3 4B with 8,192. Start ComfyUI 0.49.0 second with its default allocator. Render Wan 2.1 14B FP8 at 320 × 192, nine frames and 24 sampler steps. Warm with a solo 128-token coding answer and an uninterrupted render. Send the same question during a second render at the specified step. Keep the LLM at high priority and the renderer at normal priority in the scheduled arms.
* **Modes.** Direct uses the system CUDA driver with no VRAMShift worker loaded in either process. Previous uses the [immediate worker](../../maintainer/examples/windows_burst.sh) from experiment 61 in `driver` mode with a 60 ms compute signal and a four-second window. The revised worker uses `pressure`. For the fixed pilot, keep the same probe and compute settings as the revised worker and charge all waits to a shared four-second window, capped at 3,488,000 µs and the time remaining in the window. The stock `driver` mode has different parameters from the previous lab build.
* **Order.** The first three Glimmer blocks used steps 6, 3 and 12. They cycled previous/direct/fixed, fixed/previous/direct, then direct/fixed/previous. All four Glimmer step 12 launches had Windows counters enabled. We then ran the revised worker at 6, 3 and 12, followed by a new step 9 block in revised/previous/direct order. Qwen step 6 ran direct/previous/revised, then step 12 ran revised/direct/previous. The machine was released for other use after the first two Qwen runs. The interrupted trial was restarted with fresh workers. A low-priority CPU build overlapped the resumed trials. Single launches per configuration and order effects limit repeatability.
* **Verification.** Each of the 21 completed launches kept both workers alive. Each streamed reply matched its solo reference. All nine decoded frames in each video matched in order. Run `vramshift-lab evidence` at the repository root. The [replay](../../maintainer/src/evidence/residency/pressure.rs) checks the matrix, timing, output digests, worker identities and interventions. Under `windows_pressure` each time pair is in microseconds, baseline first. The two `pressure` rows per trial give counts of clear results, probes that encountered pending work, waits and elapsed wait in microseconds, LLM first. A probe can encounter pending work and then finish clear.
* **Try another workload.** The measurements used the streaming harness from [experiment 59](59-windows-scheduling.md#repeat-the-comparison). To run a similar comparison with the maintained Rust tool, select `native` and `pressure` in that example and use the same client for both. Its prompts and clocks differ from the original harness. The Diagnostics page lists background pacing separately from waits for an active peer.
