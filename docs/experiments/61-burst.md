# When does giving the LLM a longer turn also help the renderer?

**Windows source experiment · RTX 4090, 24 GiB · Windows 11 build 26300.10251 · driver 621.47**

**All eight replies finished sooner. Four also started sooner.** The eight interrupted renders took **142.83 → 134.17 s** in total, a 6.07% reduction. Glimmer accounted for most of the gain. This is a lab result on one PC. It leaves the installed policy unchanged.

## The change

A GPU can be busy while making little progress. In one direct run, Wan advanced nine sampler steps while Glimmer answered. With pacing, the next step came just after the reply. The answer took 3.77 seconds instead of 11.76 seconds. Even after Wan caught up, the client saw the completed video 3.62 seconds sooner.

The [previous policy](59-windows-scheduling.md) charged small delays against a short window. In this test the worker allows a longer period of preferential service when an independent, higher-priority process keeps submitting compute. It checks for a live peer and recent activity at eligible CUDA boundaries. Each wait can end early. Work already on the GPU continues. [NVIDIA documents stream priorities as hints](https://docs.nvidia.com/cuda/cuda-programming-guide/02-basics/asynchronous-execution.html) that cannot preempt work already executing. Windows manages memory in both arms.

| Parameter | Experiment 59 | This test |
| --- | ---: | ---: |
| Maximum requested delay per compute decision | 16 ms | 4 ms |
| Usual lifetime of an activity signal | 35 ms | 60 ms |
| Accounting period | 250 ms | 4 s |
| Maximum requested delay in one period | 218 ms | 3.488 s |

Both budgets allow 87.2% of a full period. The longer period can concentrate much more of the delay in one stretch. This matters for workloads that need regular background progress. A budget limits requested waits. Neither actual GPU time nor the time a Windows thread takes to wake is guaranteed. We changed three settings together, so the results do not isolate any one of them.

## Direct Windows → paced CUDA submissions

Times are in seconds except for the first token. Each row compares two independent launches at the same sampler step. The fourth block repeats step 6 with the order reversed.

| LLM | Step | First token (ms) | Complete answer | Video available in history | ComfyUI success event |
| --- | ---: | ---: | ---: | ---: | ---: |
| Glimmer | 6 | 532.6 → 518.0 | 11.757 → 3.769 | 23.724 → 20.108 | 23.038 → 19.347 |
| Glimmer | 3 | 955.6 → 339.3 | 6.854 → 3.929 | 20.116 → 20.343 | 19.440 → 19.633 |
| Glimmer | 12 | 391.7 → 514.5 | 10.519 → 3.110 | 23.053 → 19.321 | 22.315 → 18.627 |
| Glimmer | 6 (repeat) | 527.3 → 3930.8 | 11.991 → 6.647 | 23.780 → 22.322 | 23.079 → 21.617 |
| Qwen | 6 | 49.5 → 47.3 | 1.196 → 0.700 | 12.947 → 13.000 | 12.855 → 12.791 |
| Qwen | 3 | 47.7 → 69.5 | 1.190 → 0.682 | 13.093 → 13.078 | 12.889 → 12.804 |
| Qwen | 12 | 48.6 → 46.1 | 1.199 → 0.689 | 13.040 → 12.985 | 12.832 → 12.783 |
| Qwen | 6 (repeat) | 44.7 → 65.6 | 1.190 → 0.692 | 13.081 → 13.012 | 12.877 → 12.804 |

* **Glimmer 30B** · Median complete answer **11.14 → 3.85 s**. In the reverse-order repeat, the first token took **3.93 s** with pacing and **0.53 s** directly. This regression matters even though the answer finished sooner. The four interrupted videos took 90.67 → 82.09 s in total. Changing the arrival point mattered. At step 3 the faster answer left enough work for the video to finish 0.23 s later.
* **Qwen3 4B** · Median answer **1.193 → 0.690 s**. The four videos took 52.16 → 52.07 s in total. An 86 ms difference over four videos is too small to claim a throughput gain.
* **Cross-check** · Time to the success event across all eight interrupted renders was 139.325 → 130.406 s. Each 128-token reply matched the solo reference. All nine decoded RGB frames per video matched the uninterrupted control in order. All 16 launches finished with both original workers still present.

### Where Glimmer saved time

Across four answers, llama.cpp reported **38.71 → 12.15 s** of token generation. Prompt evaluation rose from **2.33 to 5.26 s**. On the last paced run, prompt evaluation alone took 3.923 s of the 3.931 s before the first token. Wan reported its next step at 4.005 s. The worker charged zero waits to the LLM. The logs locate the stall in prompt processing but cannot distinguish queueing, memory movement and compute inside that stage.

Across the four videos, Glimmer’s answers saved 23.67 s. Wan needed 16.00 s more after the answers, and the questions arrived a combined 0.91 s earlier in the renders. That leaves 8.58 s saved on the complete jobs. Count the extra time after an answer even when the LLM looks faster in isolation.

The interactive clock starts when the question is sent. Both endpoints must improve on the **same request**. For background work, sum the time from render submission to success in history across these independent runs. The LLM finished first every time. For a concurrent batch use elapsed time until its last background result. Include any wait before admission.

The harness tracked all 24 sampler steps and ComfyUI’s WebSocket success event, including progress during the reply. History availability can lag behind that event. The history measurement includes polling and client overhead. Success events use a millisecond wall clock. The monotonic history clock is the primary measure here. Event timings are a cross-check. Neither measures GPU time directly.

## Does waiting for a pattern help?

After seeing the first-token outlier, we tested a second timing signal. The high-priority worker publishes compute activity only after two observations of completed graph launches less than 100 ms apart. It clears that history when the peer changes. A pending event gives no signal. The rule does not inspect model names or prompt content, and two observed completions do not identify a token boundary.

We ran a fresh direct control for each comparison. The two blocks used the first and second launch orders above. Step 9 was new. These four pairs are separate from the original eight.

| LLM | Step | First token (ms) | Complete answer | Video available in history | ComfyUI success event |
| --- | ---: | ---: | ---: | ---: | ---: |
| Glimmer | 6 | 1242.3 → 1261.9 | 9.237 → 8.217 | 22.684 → 22.457 | 22.000 → 21.757 |
| Glimmer | 9 | 1109.2 → 349.5 | 12.435 → 4.125 | 24.583 → 20.773 | 23.812 → 20.082 |
| Qwen | 6 | 47.3 → 60.2 | 1.189 → 0.692 | 13.244 → 13.017 | 13.037 → 12.812 |
| Qwen | 9 | 61.0 → 62.5 | 1.182 → 0.690 | 13.021 → 13.218 | 12.814 → 12.968 |

All four replies finished sooner. Only the step 9 Glimmer reply also started sooner. The four videos took 73.53 → 69.47 s to appear in history and 71.66 → 67.62 s to signal success. These runs used different arrival points and fresh controls, so they cannot isolate the effect of the signal alone.

The next comparison should keep the immediate signal and measure the time from request arrival to the first CUDA submission and its completion. Both variants sometimes took longer to deliver the first token. A shorter queue **before** the request arrives could help here, provided it preserves background throughput. Test that separately from the policy used while the answer streams.

## A general rule for sharing

Value a second of work by how long the same useful progress would have taken in isolation. For example, in a 100 ms interval the LLM and renderer might do 40 and 45 ms of solo work. Giving the LLM all 100 ms can save up to 15 ms on the combined finish. Switching must cost less than that to help. If they accomplish 70 and 60 ms together, protecting the LLM sacrifices 30 ms of aggregate progress before any switching costs.

[The Lean model](../../VRAMShift/ReadyWindow.lean) proves this comparison for independent jobs with additive remaining service times and explicit transition costs. It also proves the minimum outstanding work needed to keep one ideal ordered resource busy. Neither theorem establishes fixed GPU service rates. In particular, two active streams can contend for bandwidth, and the [Windows residency budget](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/process-residency-budgets) can change under pressure.

A controller could measure repeated intervals between completed operations of the same shape, separately and with a peer. Prefer a protected turn when the loss from interference exceeds the full cost of switching **and** measured response times improve. Let complementary operations overlap when that preserves throughput. Drop stale estimates on a change of context, peer or work shape. Without comparable samples, retain the ordinary scheduling and memory checks. An app-level first token can only be confirmed by an end-to-end probe. The CUDA layer sees the work after the host submits it.

This test used fixed timing parameters. A controller that learns those choices online remains future work. [Orion](https://anakli.inf.ethz.ch/papers/orion_eurosys24.pdf) explores co-scheduling with kernel profiles. Here the timing path has no model names, application callbacks or knowledge of the sampling steps.

## Reproduce and inspect

Run `bash maintainer/examples/windows_burst.sh` in a checkout containing the measured revision. This [lab script](../../maintainer/examples/windows_burst.sh) reconstructs both source variants under a fresh build directory, checks their input digests and runs the host fixtures without a GPU. The lab ID covers `live_windows.c` followed by the headers in C locale order. A kit built separately has its own package identity.

* Start at revision `4916fa4ca1e6a7267f8d7737e7258bc888d30490` in a disposable checkout. In [phase_policy.h](../../experiment/phase_policy.h) set `PH_SLICE = 4000`, `PH_PERIOD = 4000000` and `PH_LIMIT = 3488000`. In [phase_windows.h](../../experiment/phase_windows.h) change only `PH_QUIET : 35000` to `PH_QUIET : 60000`. Keep the separate sampling threshold and slow-path lifetime unchanged. These are lab settings. The shipped worker is unchanged.
* Use the [experiment 59 comparison](59-windows-scheduling.md#repeat-the-comparison) with a private source kit. For both arms, launch llama.cpp b4db4eb first, one slot, three CPU threads and GPU offload. Use Muse Glimmer 1.5 30B Q4_K at 131,072 context or Qwen3 4B at 8,192. Start a fresh ComfyUI 0.49.0 with its default allocator. Run Wan 2.1 14B FP8 at 320 × 192, nine frames and 24 steps. Each launch includes a solo 128-token coding answer, an uninterrupted control render and a second render with the same question. The comparison uses warmed servers.
* Use direct processes with the system CUDA driver and verify that neither process loaded the VRAMShift library. In the paced arm use the isolated `driver` worker in both processes with high LLM priority and normal renderer priority. Verify both module paths and worker IDs. In blocks 1 and 3 run paced Glimmer, direct Qwen, paced Qwen, direct Glimmer. In blocks 2 and 4 reverse each model’s arm order. Use steps 6, 3, 12 and 6 respectively.
* The recorded trials used the separate streaming harness from experiment 59. The [Rust comparison tool](../../maintainer/src/compare.rs) can run a similar experiment with its own prompt and clocks. It records sampler progress while requests run and reports successful execution and the history receipt separately. Compare paired runs within the same harness.
* [Sanitized samples](../../evidence/residency/windows-burst.json) contain timings, digests, steps and worker counters. Run `vramshift-lab evidence` from the repository root. The [replay](../../maintainer/src/evidence/residency/burst.rs) checks launch order, matching workloads and outputs, observed intervention, both clocks and completion during the render. See `windows_burst` for the separate scores. Prefix, answer and tail arrays are in microseconds, direct first.
