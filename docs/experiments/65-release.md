# What fits and what runs faster with v1.0.0-alpha.2?

**29 December 2026** · [Published Windows and Linux kits](https://github.com/Syraxius/vramshift-unified-memory/releases/tag/v1.0.0-alpha.2) · [Measurements](../../evidence/alpha2/) · [Replay checks](../../maintainer/src/evidence/alpha2.rs)

We tested the downloaded workers from [154cbd1](https://github.com/Syraxius/vramshift-unified-memory/commit/154cbd1a5e7ac91eb01d0042126b63c1f0c1ed3a). We used isolated sessions and left the installed apps and saved profiles unchanged. Use this report for these workloads in place of earlier source-build timings.

- **When the second app fails to load**, compare the same settings with automatic sharing. Record whether both processes can keep answering.
- **When both apps can run together**, time the interactive reply and the entire background job. Opt-in pacing can shorten the reply by delaying some CUDA submissions from the renderer.
- **When an engine can change its own placement**, try that too. Our smallest requests finished quickest when llama.cpp could pick its own offload settings.

## Which setting should I use?

**For extra capacity**, leave automatic sharing enabled. The worker can give up GPU memory when another app needs it. Check that the processes are taking turns in [Applications](../automatic.md#verify-your-apps).

**For faster replies when both apps can run together**, try the optional pacing mode in a separate session. Set the [LLM to high priority](../automatic.md#prioritize-an-interactive-app) and keep the renderer at normal priority. Launch both with `VRAMSHIFT_PHASES=pressure` in their process environments. In `auto status`, look for `memory_owner: driver` and a rising `scheduling.pressure.waits` count on the renderer. Zero GPU turns are expected in this mode. Relaunch without the override to use default sharing again.

**For independent requests that already fit together**, try [starting both at once](#image-generation-and-an-independent-reply) with `VRAMSHIFT_PHASES=pressure` and both apps at normal priority. Time the last output to finish. Giving the LLM priority can deliver the reply sooner while delaying the image.

**For two warm servers**, try `VRAMSHIFT_PHASES=managed` on both processes in a separate session. This lets VRAMShift use measured reservations. It can keep both workloads on the GPU when there is room or switch between them. Compare both preparation time and warm requests with direct execution. See [Linux mode details](../linux.md#linux-scheduling-options).

## Linux on 8 GB

RTX 4070 Laptop GPU · Linux Mint 22.3 · kernel 7.0.0-44 · NVIDIA 595.112.07 · llama.cpp b13533 · ComfyUI d165b10

### Two live model servers

Basalt RTX40 v0.3.10 ran Qwen4 35B A3B. Once it answered, we launched llama.cpp with Qwen3 4B, then asked the servers to take turns. The [two files total 36.9 GB on disk](../linux.md#native-basalt-pilot). Basalt handled streaming within its model. Its log placed 5.5 GiB on the GPU, 4.5 GiB in RAM and 9.7 GiB of experts on SSD. VRAMShift handled switching between processes.

| Same 8 GB GPU | Second server ready | What happened |
| --- | ---: | --- |
| Direct, full GPU offload | 0 of 3 | llama.cpp failed to allocate a 2,491,323,904-byte CUDA buffer on every launch. |
| Automatic sharing, full GPU offload | 3 of 3 | All 21 replies matched across launches. Both servers kept their original process IDs and start times within each launch. |
| Direct, llama.cpp auto-fit | 1 of 1 | Both servers worked with the layer count left to llama.cpp. All seven replies matched. |

We varied which mode ran first in each pair. Within every launch, Basalt started before llama.cpp. The seven requests were one Basalt greeting followed by three rounds of llama.cpp then Basalt. The median of **nine returns to Basalt was 2.66 s** from request to completed greeting, including the handoff. The [earlier 1.241 s measurement](../linux.md#native-basalt-pilot) timed only a restore.

The separate auto-fit control removed `-ngl 99`. It took 0.10–0.19 s to return each Basalt greeting and 0.32–0.35 s for six llama.cpp tokens. These tiny prompts measure availability and switching. They cannot tell us which configuration decodes a long answer fastest. [All requests and allocation failures](../../evidence/alpha2/linux-capacity.json)

### A question during video generation

Qwen3 4B used a single 2,048-token slot. Wan 2.1 1.3B rendered nine frames at 320 × 192. Each launch asked the same 96-token question at step 6 of 24. All replies finished before the video and every decoded frame matched its control.

| Mode | Runs | Median first token | Median 128-token reply | Video time, total |
| --- | ---: | ---: | ---: | ---: |
| Direct | 4 | 82 ms | 3.511 s | 48.254 s |
| Opt-in pacing | 4 | 53 ms | 1.735 s | 48.308 s |
| Automatic sharing, separate control | 1 | 3,655 ms | 5.285 s | 18.648 s |

Pacing finished the reply sooner in all four pairs. Combined video time changed by 0.11%. The automatic control moved the processes out of each other’s way using driver checkpoints. Both turn counters went from one to two. [All nine launches](../../evidence/alpha2/linux-short.json)

### Large context

We reserved a **32,768-token context** for one slot. llama.cpp used CUDA Unified Memory. ComfyUI kept its usual allocator. Each cell shows **pacing alone → pacing plus selective prefetch**. We sent one request at step 3, 6 or 12 and kept the order from [the source experiment](64-linux-recall.md#reproduce).

| Prompt | Step | First token (s) | Reply (s) | Video (s) |
| --- | ---: | ---: | ---: | ---: |
| 96 tokens | 3 | 1.027 → 0.782 | 2.688 → 2.430 | 13.453 → 13.075 |
| 96 tokens | 6 | 1.380 → 0.932 | 3.169 → 2.599 | 14.018 → 13.337 |
| 96 tokens | 12 | 0.748 → 0.496 | 2.432 → 2.159 | 13.707 → 13.066 |
| 7,577 tokens | 3 | 3.885 → 3.205 | 6.265 → 5.551 | 16.716 → 17.285 |
| 7,577 tokens | 6 | 3.711 → 3.371 | 6.060 → 5.704 | 16.698 → 17.272 |
| 7,577 tokens | 12 | 3.647 → 3.160 | 5.999 → 5.494 | 16.231 → 15.883 |

Prefetch delivered the first token and the full answer sooner in all six pairs. Four videos finished sooner. Together the six videos took 89.92 s with prefetch and 90.82 s with pacing alone. [Short questions](../../evidence/alpha2/linux-32k-regular.json) · [Code reviews](../../evidence/alpha2/linux-32k-review.json)

**Direct comparison with the same managed-memory allocator.** Three additional direct runs per prompt used the same steps. All six prefetch replies finished sooner than their direct counterpart. At step 12 the direct code review ended 0.77 s after the render. Its reply text and frames matched, so the table includes this late answer. The client returned a nonzero exit status for missing the overlap target.

| 32K context · three launches per row | Median first token | Median reply | Total video time | Answered mid-render |
| --- | ---: | ---: | ---: | ---: |
| Short · direct | 1.318 s | 4.122 s | 41.12 s | 3 of 3 |
| Short · pacing and prefetch | 0.782 s | 2.430 s | 39.48 s | 3 of 3 |
| Review · direct | 4.718 s | 7.867 s | 47.79 s | 2 of 3 |
| Review · pacing and prefetch | 3.205 s | 5.551 s | 50.44 s | 3 of 3 |

With ordinary device allocations and automatic checkpointing, a separate step 6 control finished the review in 7.38 s and the video in 24.23 s.

### Two simultaneous servers

Two Qwen3 4B servers reserved 8,192 and 512 context tokens. Both stayed active for two measured batches. Their turn counters stayed at three. After preparation, both replies finished in **3.098 and 3.099 s** with the released worker's **opt-in managed reservations**, versus **3.278 and 3.282 s** directly. Preparation, including warm-up and alternating requests, took about 18.0 s with sharing and 11.3 s directly. The [6.14 s alpha.1 result](63-linux-scheduling.md#two-resident-servers) used the default policy and required another handoff. This test changes both version and policy. It reproduces the 3.10 s result from the managed source build. [All four launches](../../evidence/alpha2/linux-resident.json)

With much larger reservations, two servers can also [alternate GPU turns](../../evidence/alpha2/linux-pair.json). We reserved 24,576 tokens per server and verified six 16-token replies against a direct launch.

### Four simultaneous requests

The [four-client follow-up](../../evidence/alpha2/linux-four-clients.json) reserved four slots of 8,192 tokens on a single server. All three direct launches failed in ComfyUI’s text encoder. The instrumented third launch reported `VRAM grow failed: 2100297728 bytes`. Two automatic launches completed all eight replies during sampling and both videos matched their controls.

**Excluded from speed comparisons.** Both four-reply batches differed from their own warm-ups. The measured batches matched each other. In a separate direct llama.cpp process with no renderer and no VRAMShift, three of four batches returned the same four answers and one varied. This shows that reply variation is possible even without a handoff. The [earlier study](52-agent-render.md) used a different client and priority policy.

## Windows on 24 GB

RTX 4090 · Windows 11 Pro build 26300.10251 · NVIDIA 621.47 · llama.cpp b4db4eb for image and video tests and b13468 for warm LLM tests · ComfyUI 0.49.0

### A question during video generation

Muse Glimmer 1.5 30B Q4_K ran with a 131,072-token context. ComfyUI rendered nine frames of Wan 2.1 14B at 320 × 192. We asked the same 97-token question at four points during sampling. Each cell shows **direct Windows → opt-in pacing** in seconds.

| Step of 24 | First token | Complete 128-token reply | Video |
| ---: | ---: | ---: | ---: |
| 3 | 7.699 → 0.159 | 13.654 → 9.651 | 26.889 → 26.608 |
| 6 | 6.130 → 4.557 | 11.806 → 7.435 | 24.591 → 24.666 |
| 9 | 0.554 → 3.484 | 12.658 → 6.490 | 25.208 → 24.088 |
| 12 | 5.326 → 1.538 | 13.921 → 4.318 | 26.203 → 22.385 |

Pacing shortened all four replies and three videos. At step 9 the first token came later even though the full reply finished **6.17 s earlier**. The median first token took 5.728 → 2.511 s. The median full reply took **13.16 → 6.96 s**. The four videos took **102.89 → 97.75 s** combined. All replies arrived before the video finished. [All Glimmer launches](../../evidence/alpha2/windows-glimmer.json)

**Automatic sharing** used the same priority rule in a separate step 6 test. It switched GPU ownership, delivered the first token in 5.12 s and the reply in 7.42 s. The video took 61.75 s. Opt-in pacing let the driver manage residency and avoided those switches. Use the pacing results for that configuration only.

For those four pairs, [Experiment 62](62-pressure.md) reported 97.30 → 84.71 s to see all videos in ComfyUI history on a source build. The same history clock on the released kit read 105.99 → 100.80 s. The earlier timings were faster. The new runs replace them for evaluating this download.

### A smaller LLM with the same renderer

Qwen3 4B replaced Glimmer. We used one 8,192-token slot, the same Wan 14B graph and a 96-token question. Each cell shows **direct Windows → opt-in pacing**.

| Step of 24 | First token (ms) | Complete 128-token reply (s) | Video (s) |
| ---: | ---: | ---: | ---: |
| 6 | 49 → 29 | 1.734 → 0.574 | 14.324 → 13.511 |
| 12 | 48 → 31 | 1.158 → 0.623 | 12.996 → 14.675 |

Both replies finished sooner. Across the two pairs the median reply time was **1.446 → 0.598 s** and total video time was **27.32 → 28.19 s**. The uninterrupted control also took longer in the second paced launch. Four launches cannot tell us how much of that difference is normal variation. [Qwen3 measurements](../../evidence/alpha2/windows-qwen.json)

### Image generation and an independent reply

We paired Qwen Image 2.1 in ComfyUI with Qwen3.5 35B A3B in llama.cpp. The LLM could start immediately because its question was independent of the image. We ran eight pairs twice on the same warm servers, asking after each image finished in one schedule and as each render started in the other. The clock stopped when **both** the saved image and the 64-token reply were ready.

| Windows RTX 4090 | Image then reply, total | Start together, total | Pairs faster with overlap | Median reply with overlap |
| --- | ---: | ---: | ---: | ---: |
| Direct Windows | 40.20 s | 32.03 s | 8 of 8 | 3.47 s |
| VRAMShift, equal priority | **39.16 s** | **30.33 s** | 8 of 8 | 3.75 s |
| VRAMShift, LLM priority | 43.09 s | 43.15 s | 4 of 8 | **2.14 s** |
| VRAMShift, managed reservations | 129.64 s | 55.90 s | 5 of 8 | 2.56 s |

**For independent jobs**, starting both together saved **22.5%** with equal priority and **20.3%** on direct Windows. In both runs, every pair finished sooner and ComfyUI reported sampling progress during every reply. All four configurations produced matching decoded pixels, reply text and token IDs for each input.

We used one fresh launch per configuration with the schedule order reversed halfway through. At equal priority, the opt-in worker left memory management to Windows and recorded no pacing waits. The comparison measures the value of overlap within each configuration. The 1.70 s difference between the two overlapping totals needs more launches to separate it from run-to-run variation.

**When the answer matters first**, giving llama.cpp priority brought the median reply down to 2.14 s. The renderer reported its first sampling step after the reply in all eight pairs, and overall time stayed about the same as the sequential control.

**Managed reservations** produced the widest spread. One image in the sequential run took 67.97 s. During that job we observed the renderer reporting memory recovery while the LLM was parked. The median pair took 7.19 s sequentially and 6.28 s with overlap. The totals include that slow image. The workers switched GPU turns. Only one of the eight overlapping requests showed sampling progress during the reply.

[Per-pair measurements](../../evidence/alpha2/windows-overlap.json) · [Repeat the experiment](#image-and-reply-pairs) · [Earlier v0.1.0-alpha.4 comparison](35-release.md#llamacpp-and-comfyui)

### Warm LLM servers

On Windows we also timed plain llama.cpp b13468 with Qwen3 4B and no renderer. With [one server](../../evidence/alpha2/windows-solo.json) and 8,192 context tokens, the two warm 128-token replies took 0.548 and 0.537 s directly. Both automatic launches took 0.526 s. With only two repeats per mode, these small differences do not establish a general speedup.

**Two requests submitted together.** We repeated [Experiment 57’s two-server workload](57-residency.md) with the same launcher and model. One server reserved 81,920 tokens and the other 8,192. Each returned a 128-token reply. Both replies matched their own warm-ups in every launch. [All ten launches](../../evidence/alpha2/windows-batch.json)

| Windows · warm servers | Launches | Median preparation | Median time until both replies finished |
| --- | ---: | ---: | ---: |
| Direct | 4 | 6.74 s | 1.516 s |
| Automatic sharing | 2 | 10.16 s | 1.802 s |
| Managed reservations, opt-in | 4 | 8.44 s | **1.097 s** |

**Managed reservations cut the warm batch time by 28% versus direct.** In both launch orders the short-context server finished in about 0.52 s. The other server took a new GPU turn and began streaming at about 0.60 s. With direct execution both servers began streaming within 48 ms, then finished together around 1.52 s. Managed reservations gave the shortest time to both answers. Direct execution gave the shortest wait for both streams to start. Direct launches also had the shortest preparation, which includes model startup, warm-up and alternating requests.

The older adaptive build took [1.51 s](57-residency.md#what-the-timings-mean) with both servers resident. The release worker switched between them during the timed batch. Both versions and policies differ.

In a separate [large-context handoff](../../evidence/alpha2/windows-pair.json), two Qwen3 4B servers reserved 98,304 tokens each. Six alternating 16-token replies matched a direct reference. Each server completed three GPU turns.

### The 33-frame video

This is the larger test from [Experiment 54](54-alpha5.md#the-full-wan-workflow). The **72.71 s first-token wait** belongs to **v0.1.0-alpha.5**. We reconstructed the **7,223-token source review** and used the 832 × 480, 33-frame graph. Glimmer had the same 131,072-token slot as in the short-video tests. We kept the older ComfyUI allocator settings for this graph.

| Configuration | Uninterrupted control | Second render, question due at step 6 of 20 |
| --- | ---: | --- |
| Direct Windows | 164.09 s | Reached the 600 s limit before the first sampling update. The question was never sent. |
| Automatic sharing, first launch | Completed | Glimmer answered and the video finished. The decoded frames differed from the control. The client rejected the result before writing per-frame hashes. |
| Automatic sharing, second launch | 158.98 s | Submitted the question at 51.04 s. Glimmer finished its answer. The video reached step 12 before the 600 s limit. |

In a separate automatic sharing run with **8.5 GiB reserved in ComfyUI** for both renders, the control took 163.80 s and the interrupted video finished in 175.77 s. Glimmer produced its first token at 4.82 s and finished in 7.44 s from the question. Its text and all 128 token IDs matched warm-up. ComfyUI offloaded about 2 GiB of Wan weights and sampling returned to about 7–8 s per step. **None of the 33 decoded frame hashes matched the control.** Hashes establish a difference but cannot measure its visual impact. These timings document the failure and are excluded from performance claims.

The sampler log in the second automatic run reached step 6 in 41 s. Steps 8–12 each took 84–86 s. The LLM had already returned its answer.

An exploratory pacing run reached the original 180 s socket read timeout. We extended the deadline for this graph to 600 s and recorded the last sampling update on failure. A timeout does not establish an out-of-memory error. The nine-frame comparison uses a shorter prompt, a different allocator configuration and a different graph size.

**No speed ratio for this workload.** We do not have a completed, output-matched direct comparison. [Previous reproductions](10-wan-pixels.md#how-we-isolated-the-cause) showed that changes to ComfyUI's guidance batching can change the decoded output. The new runs did not trace those decisions, so the cause of this mismatch remains open. [Diagnostic records](../../evidence/alpha2/windows-480p.json)

## How to repeat the tests

1. Use the published [v1.0.0-alpha.2 assets](https://github.com/Syraxius/vramshift-unified-memory/releases/tag/v1.0.0-alpha.2) and [verify the kit](../agents.md#check-a-package). Use a checkout that contains this report to build the measurement client with `cargo build --release --locked --manifest-path maintainer/Cargo.toml`. The comparison runs the kit's binaries. The short runs used the client at the tag. The new client adds the image overlap test and the 480p video workload. It preserves both sets of video frame hashes when a comparison fails.
2. Use an idle GPU. Check for existing CUDA workers before each launch. Set `KIT` to the extracted directory, `SERVER` to llama-server, `GGUF` to the model, `COMFY_PYTHON` to ComfyUI's interpreter, `COMFY_MAIN` to main.py and `MODEL_PATHS` to its model paths file. Use absolute paths. Shell examples use Bash from the checkout root. On Windows use native Windows executables and the corresponding paths.
3. Run each command in a fresh process. Save standard output separately for every invocation and retain any nonzero exit code. Each comparison uses a disposable profile. The client clears inherited sharing settings, checks the loaded worker and uses loopback connections. No prompt, model file or user profile is in the results.

### Short videos

```bash
lab=maintainer/target/release/vramshift-lab
model=("$KIT" "$SERVER" "$GGUF")
comfy=("$COMFY_PYTHON" "$COMFY_MAIN" "$MODEL_PATHS")
"$lab" compare native "${model[@]}" 2048 --step 6 --single "${comfy[@]}" "$PWD/workflows/wan-4070.json"
"$lab" compare pressure "${model[@]}" 2048 --step 6 --single "${comfy[@]}" "$PWD/workflows/wan-4070.json"
```

- `native` launches the same applications directly. `current` runs automatic sharing. `pressure` opts into pacing with driver-managed memory. The single-request video tests give llama.cpp high priority in both VRAMShift modes. Use `current` at step 6 for the separate automatic controls.
- On Linux run four pairs, starting with native, pacing, pacing and native respectively. For the 32K test use [the prefetch sequence](64-linux-recall.md#reproduce) and include native `--uvm` controls for both prompt lengths at steps 3, 6 and 12. Only llama.cpp requests CUDA Unified Memory. For the four-client control use 32768 with no optional flags before the four ComfyUI arguments. That uses four normal-priority slots.
- On Windows use [wan.json](../../workflows/wan.json) and context 131072 for Glimmer. The short test sets the graph to nine frames and 24 steps. Ask at steps 3, 6, 9 and 12 respectively. Start with native at steps 3 and 12, pacing at 6 and 9. Use 8192 for Qwen3 and steps 6 and 12, native first then pacing first.

Each launch warms the server and runs an uninterrupted control video, then starts a second job and checks that the job is still running at the requested step. The reply clock starts at the question. It includes the local streaming client. The video clock starts at job submission and ends at the WebSocket success event. The client also checks the job ID in ComfyUI history, measures that wait separately and hashes decoded frames. Compute medians within each mode, sum independent video durations and calculate percentages before rounding. The comparisons describe these particular prompts, arrival times and machines.

### Image and reply pairs

Use the Qwen3.5-35B-A3B Q6_K GGUF and point `QWEN_MODELS` to the directory containing the [four pinned ComfyUI files](../../workflows/qwen-models.json). The [benchmark client](../../maintainer/src/compare/overlap.rs) checks the model hashes and submits a [640 × 512 still life](../../workflows/qwen.json) to its own local ComfyUI process. It disables custom nodes, CUDA malloc, dynamic VRAM, pinned memory and asynchronous offload. It leaves conditioning cached and requires all eight sampling steps for each new seed.

```bash
for mode in native pressure managed pressure-equal; do
    "$lab" overlap "$mode" "$KIT" "$SERVER" "$GGUF" "$COMFY_PYTHON" "$COMFY_MAIN" "$QWEN_MODELS" > "image-$mode.json" || exit 1
done
```

llama.cpp uses six CPU threads, 39 host expert layers, one 4,096-token slot and 256-token batches and microbatches. Each completion uses temperature zero, seed 42 and no prompt cache. The `pressure` run gives llama.cpp high priority. The `pressure-equal` run loads the same worker and leaves both apps at normal priority. The `managed` run uses the reservation policy. All three modes are opt-in.

Each launch excludes one warm-up pair. Run seeds 710–713 sequentially, repeat them with overlap, then run 720–723 with overlap first and sequentially second. Use the same question for both runs of each seed. For the sequential control, wait for ComfyUI’s success event before asking. For overlap, send the question on that job’s execution-start event. Time each pair from image submission until **both** outputs finish. Check the job history and hash the decoded pixels, reply text and token IDs outside the timed interval.

### Full video and review

```bash
review=$(mktemp)
bash maintainer/examples/wan-review.sh > "$review"
"$lab" compare current "${model[@]}" 131072 --wan-480p "$review" \
  --step 6 --single-static "${comfy[@]}" "$PWD/workflows/wan.json"
```

The [input builder](../../maintainer/examples/wan-review.sh) reads three public source files from the commit tagged `v0.1.0-alpha.6` without executing them. Use a full checkout or fetch that tag. The client checks the input hash and the original 20-step graph. It switches ComfyUI to the native allocator, disables dynamic VRAM, pinned memory and asynchronous offload, compares the 128 generated token IDs and checks a 16-token probe before ComfyUI starts and after each video. Use `native` for direct Windows. For the separate headroom test add `--reserve-vram 8.5` just before `--step` in the command above. Keep the same reserve for the uninterrupted control and the second video.

### Two servers

- **Basalt capacity.** Start the Basalt distribution's local server with `--resident-budget-gib 4 --max-context 1024 --vram-reserve-mib 768` and Qwen4 35B A3B NVFP4. Request “Say only hello.” with thinking disabled, temperature zero and a cap of 24 tokens. Launch Qwen3 4B Q4_K_M with `-ngl 99 -c 2048 -np 1 --slots`. Ask for six tokens from “Hello!” at temperature zero without a prompt cache, then repeat the Basalt greeting. Do that round trip three times. Compare direct launches with a [session](../automatic.md) using `auto rule llama-server high`. For auto-fit omit `-ngl 99` from the direct launch. Check process identities, turn counts and replies after every request.
- **Warm Linux replies.** With the Qwen3 model and no renderer, run `"$lab" compare native "${model[@]}" 8192 512`, then twice with `managed`, then once more with `native`.
- **Warm Windows replies.** Use llama.cpp b13468 and the same Qwen3 4B model. Run `compare` with context `8192` for solo or `81920 8192` for two servers. With no renderer, run the solo test in native and current modes. Then run both servers in native, current, managed, managed, current and native order. Finish with solo current and native. In a second block repeat the two-server test in managed, native, native and managed order. Here `current` is automatic sharing and `managed` uses the optional reservation policy.
- **Alternating turns.** Run `"$lab" pair "${model[@]}" 24576` on Linux or change the context to 98304 on Windows. The test compares alternating replies to a separate direct reference.

[Replay all recorded checks without starting any models](../../evidence/alpha2/README.md#replay-the-checks)
