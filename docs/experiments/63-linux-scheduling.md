# When should Linux pace a render or park a process?

> Archived v1 source experiment. The results below describe the build tested here. See the [release repeat on the 8 GB laptop](65-release.md#linux-on-8-gb) for current timings.

**RTX 4070 Laptop · 8 GiB · native Linux · single GPU · source builds based on v1.0.0-alpha.1**

If both apps can already run together, a renderer can submit enough work to delay an interactive reply. On this laptop, pacing ComfyUI during sampling let Qwen3 4B finish a 128-token reply in **1.73 s instead of 3.53 s** at 2K context. All four videos also finished sooner. At 32K, the memory backend mattered more than the timing policy.

[Measurement records](../../evidence/residency/linux-pressure.json) · [Replay checks](../../maintainer/src/evidence/residency/linux_pressure.rs) · [Linux setup](../linux.md#linux-scheduling-options)

## The same question at step 6

We started a fresh llama.cpp and ComfyUI pair for each run. One control video warmed the renderer. The measured video received a simultaneous coding request at step 6 of 24. First token and reply time start at request submission. Total video time starts at submission of the measured workflow and includes the overlapping reply. The nine decoded frames matched the control. The answer matched the server's warm-up answer and finished before the video did.

| LLM context and allocator | Scheduling | Median first token | Median full reply | Combined video time |
| --- | --- | ---: | ---: | ---: |
| 2K, standard · 4 runs | Direct | 85 ms | 3.53 s | 50.62 s |
| 2K, standard · 4 runs | VRAMShift pacing | 64 ms | 1.73 s | 47.09 s |
| 32K, CUDA Unified Memory · 3 runs | Direct | 1.39 s | 4.05 s | 43.58 s |
| 32K, CUDA Unified Memory · 3 runs | VRAMShift pacing | 1.84 s | 3.61 s | 43.55 s |

Compare rows with the same context and allocator. These are **reservations**, with a short prompt and one slot. The 32K runs did not process a 32K prompt. The direct arm had no VRAMShift worker. The paced arm set a high priority rule for the LLM and used `VRAMSHIFT_PHASES=pressure` for both processes. NVIDIA owned memory in both arms.

At 32K, only the LLM used the llama.cpp option `GGML_CUDA_ENABLE_UNIFIED_MEMORY=1`. We counted three successful managed allocations in each instrumented LLM and none in ComfyUI. The third pair took 4.90 s to reply with pacing and 3.94 s directly. First-token delays varied considerably. We kept this mode opt-in. An earlier feasibility pair set the flag in the shell and lacked allocation counters. It appears separately as `uvm_pilot`.

The table measures warmed requests. The service launch, warm-up and control render together took a median 22.51 s directly and 24.62 s with pacing at 2K. The records include this preparation time in `setup_us`. For a one-off job, include those costs when you compare settings.

## When the driver needs more room

With ordinary device allocations, the same 32K reservation includes a 4,608 MiB KV cache. The [earlier four-slot test](52-agent-render.md) also exposed a text-encoder allocation failure. When the apps cannot coexist, the default path checkpoints one process, restores its peer, and confirms the state before reopening CUDA submissions. A time estimate never authorizes a restore.

All seven single-slot 32K checkpoint runs answered during sampling, then completed the video. In every run each worker's turn counter advanced once, from 1 to 2. No request paid for an extra round trip. First tokens still took 3.38–4.55 s. The videos took 20.48–24.06 s. The final default run took 21.89 s, including a 5.16 s reply. These transfers remain the largest source of latency.

At 2K, a separate managed run also checkpointed both processes and took 18.42 s. A temporary allocation while loading the video model can end co-residency even when the eventual working sets would fit. The faster paced results above apply to the driver-backed mode. The settings are explicit because making that mode the default would give up process-level eviction for ordinary CUDA allocations.

[Experiment 64](64-linux-recall.md) follows up on the 32K driver-managed runs. It tests a prefetch decision separately from the scheduling and checkpoint decisions, including a 7,577-token prefill.

## Two resident servers

> **Updated for v1.0.0-alpha.2.** The [release repeat with opt-in managed reservations](65-release.md#two-simultaneous-servers) finished both warm replies in 3.10 s on each launch. The 6.14 s observation below used the v1.0.0-alpha.1 default.

Two Qwen3 4B servers reserved 8,192 and 512 context tokens. After warm-up and alternating requests, both answered simultaneously with 128 tokens. All replies matched. The timed interval ends when the slower server finishes.

| Path | Preparation | Both replies | GPU turns before → after |
| --- | ---: | ---: | --- |
| Direct | 11.68 s | 3.28 s | Driver managed |
| Published v1.0.0-alpha.1 | 18.72 s | 6.14 s | (3, 3) → (4, 4) |
| Managed source build | 17.95 s | 3.10 s | (3, 3) → (3, 3) |
| Managed final repeat | 18.07 s | 3.10 s | (3, 3) → (3, 3) |

The new scheduler held both measured reservations through the timed requests. Preparation includes all earlier requests. Direct execution had the shortest preparation time. The small difference between warm native and managed times needs more repetitions before claiming a throughput advantage over native.

## Architecture and API choices

* **One timing policy.** The [shared engine](../../experiment/phase_engine.h) samples completed events and uses [CUDA stream queries](https://docs.nvidia.com/cuda/cuda-driver-api/group__CUDA__STREAM.html) on the submitting stream. Pending work can be executing or waiting on dependencies. A bounded delay gives the interactive process a chance to submit. No event or timing observation can release memory.
* **Separate platform backends.** The [Linux adapter](../../experiment/phase_linux.h) uses a private shared mapping and open-file-description locks for two peers on one device. It preserves legacy and per-thread stream semantics and skips capture. The [Windows adapter](../../experiment/phase_windows.h) uses a file mapping and waitable timers.
* **Capacity first.** The [Linux reservation path](../../experiment/elastic_linux.h) checks opposing range locks before a second worker can join. A known-size debit also needs a fresh device reading and rounds up to the allocation unit. Uncertain growth asks for exclusive space. Initial admission and restoring a saved process use different idle thresholds.
* **Driver boundaries.** This driver reports CUDA 13.2, concurrent managed access, VMM and two asynchronous copy engines. It exposes batch prefetch but lacks `cuCheckpointOperationComplete`. [CUDA managed memory](https://docs.nvidia.com/cuda/cuda-driver-api/group__CUDA__UNIFIED.html) is useful when the application owns suitable allocations. [Custom checkpoint storage](https://docs.nvidia.com/cuda/cuda-driver-api/group__CUDA__CHECKPOINT.html) needs a compatible driver and a separate controlling process. Ordinary checkpoints on this machine save the whole process. The Linux port does not selectively retain or stage arbitrary application mappings as the Windows worker can.
* **Proof boundary.** [Lean](../../VRAMShift/Elastic.lean) checks the remaining reservation after a debit, the initial idle rule, the protected start and the idle release threshold. The timing policy is replayed against the C implementation. These checks assume working OS locks and CUDA observations. They do not prove hardware latency, kernel execution order or general application compatibility.

## Repeat the comparison

Use an idle, single-GPU test account and a trusted Linux kit built from this checkout. Run the lab from the repository root. The comparison uses temporary profiles and checks process identity, mapped worker libraries, output hashes and overlap.

```bash
lab=maintainer/target/release/vramshift-lab
graph=(--step 6 --single "$COMFY_PYTHON" "$COMFY_MAIN" "$MODEL_PATHS" "$PWD/workflows/wan-4070.json")
for mode in native pressure; do
  "$lab" compare "$mode" "$KIT" "$SERVER" "$GGUF" 2048 "${graph[@]}"
  "$lab" compare "$mode" "$KIT" "$SERVER" "$GGUF" 32768 --uvm "${graph[@]}"
done
"$lab" compare current "$KIT" "$SERVER" "$GGUF" 32768 "${graph[@]}"
"$lab" compare managed "$KIT" "$SERVER" "$GGUF" 8192 512
"$lab" evidence
```

Linux Mint 22.3, kernel 7.0.0-44, NVIDIA 595.112.07, llama.cpp b13533, Qwen3 4B Q4_K_M, all layers on GPU, three CPU threads. ComfyUI ran the [Wan 2.1 1.3B FP16 workflow](../../workflows/wan-4070.json) at 320 × 192, nine frames, 24 steps and seed 42. The lab overrides the step count in the file. The Windows comparison used different hardware and a different video model. Compare each system with its own direct baseline.

The order was paced first for pairs 1, 3 and 4 at 2K and pairs 1 and 3 at 32K. The records identify successive development builds by their worker and package hashes. Each frame digest covers the concatenation of the nine lowercase frame hashes in order. Pressure counters record empty probes, pending probes, probe waits, probe delay in microseconds, priority yields and priority delay in microseconds.
