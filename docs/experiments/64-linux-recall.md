# How quickly can an interactive app return to a busy GPU?

> Archived v1 source experiment. The results below describe the build tested here. See the [release repeat at 32K context](65-release.md#large-context) for current timings.

**Native Linux · RTX 4070 Laptop · 8 GiB · Qwen3 4B and Wan 2.1 · 32K context · opt-in source build**

[Experiment 63](63-linux-scheduling.md) exposed two costs that can look identical in a chat client. A process parked by the NVIDIA checkpoint API must wait for its own restore and often for the other app to be saved. A resident process using CUDA Unified Memory can also stall when its next kernel touches pages outside VRAM. This experiment isolates the second cost. The checkpoint counter stayed at zero for both processes throughout.

## Results

With a **32,768-token reservation**, the first token arrived earlier in all six pairs. The largest improvement came on a short request after a render had been using the GPU. A long prefill still spent most of its time processing the prompt.

| Prompt length | Median first token | Median full reply | Median video time |
| --- | ---: | ---: | ---: |
| 96 tokens | 1.055 → 0.531 s | 2.743 → 2.180 s | 14.294 → 13.334 s |
| 7,577 tokens | 3.412 → 3.227 s | 5.785 → 5.540 s | 16.963 → 15.737 s |

Each arrow compares **pacing alone → pacing plus selective prefetch**. The following measurements show how much the result depends on when the question arrives.

| Prompt | Sampler step | First token | Full reply | Video time |
| --- | ---: | ---: | ---: | ---: |
| Short | 3 | 1.055 → 0.401 s | 2.743 → 2.086 s | 14.294 → 13.334 s |
| Short | 6 | 1.158 → 0.808 s | 2.909 → 2.479 s | 14.696 → 14.264 s |
| Short | 12 | 0.970 → 0.531 s | 2.623 → 2.180 s | 13.177 → 12.747 s |
| Code review | 3 | 3.814 → 3.093 s | 6.310 → 5.377 s | 18.155 → 15.737 s |
| Code review | 6 | 3.412 → 3.307 s | 5.785 → 5.587 s | 16.792 → 15.570 s |
| Code review | 12 | 3.265 → 3.227 s | 5.590 → 5.540 s | 16.963 → 15.838 s |

All twelve replies finished before the video. Each reply matched its warm-up and the other runs for that prompt. The nine decoded frames matched across all twelve launches. Each prefetch run issued exactly one successful request for the same allocation size. The six videos together took **87.49 s**, down from **94.08 s**.

Each pair used the same package, memory allocator, models and priorities. The single change was `VRAMSHIFT_RECALL=1` in the interactive process. Both apps ran with `VRAMSHIFT_PHASES=pressure`. The first two clocks start when the question is sent. Video time runs from submission to workflow success and includes the overlapping reply. The lab records the later history receipt separately.

We started fresh processes, warmed up the LLM, ran a control render and sent the question during a second render. We asked at sampler steps 3, 6 and 12 of 24. The arm with prefetch went first at step 3 for the short question and at steps 6 and 12 for the code review. We disabled prompt reuse, verified the evaluated token counts and required 128 generated tokens. Three pairs per prompt are enough to report the individual observations. They give a limited estimate of performance on another system.

### What changes if I use the default settings?

These are separate **single-run controls** at step 6, on the same package with the same prompt and outputs. The default path uses ordinary device memory and a full process checkpoint. In the other paths the LLM opts into NVIDIA managed memory. Only adjacent pacing rows isolate the effect of the hint.

| 7,577-token review | First token | Full reply | Video time |
| --- | ---: | ---: | ---: |
| Default automatic checkpointing | 5.239 s | 7.348 s | 26.233 s |
| Direct, CUDA Unified Memory | 4.699 s | 8.336 s | 16.669 s |
| Pacing, CUDA Unified Memory | 3.412 s | 5.785 s | 16.792 s |
| Pacing and prefetch, CUDA Unified Memory | 3.307 s | 5.587 s | 15.570 s |

In the [default run](../../evidence/residency/linux-recall.json), Qwen3 4B answered during the Wan 2.1 render. All nine frames matched the uninterrupted run. The [Linux worker](../../experiment/warm_linux.h) sampled the whole GPU on each turn (`controls[2].steps[1]`, `admission.peak_bytes`). Those readings include shared overhead and describe different times.

The model files used in this test totaled **12.3 GB on disk**. The [Wan workflow](../../workflows/wan-4070.json) loads the video model, text encoder and VAE at different stages. VRAM use also depends on context size, temporary buffers and what each engine keeps in RAM.

| Model file | Bytes |
| --- | ---: |
| Qwen3 4B GGUF | 2,497,280,256 |
| `wan2.1_t2v_1.3B_fp16.safetensors` | 2,838,303,560 |
| `umt5_xxl_fp8_e4m3fn_scaled.safetensors` | 6,735,906,897 |
| `wan_2.1_vae.safetensors` | 253,815,318 |
| **Total on disk** | **12,325,306,031** |

With the default, each worker’s turn counter advanced once. Process checkpointing remains useful when a peer must give up its memory. Prefetch cannot selectively restore an ordinary process checkpoint on this driver.

On the short prompt at step 6, direct CUDA Unified Memory delivered the first token in 1.069 s and the reply in 3.705 s. Its video finished in 12.826 s, sooner than either paced run. The best choice still depends on whether reply latency or render time matters more.

## How the worker chooses what to bring back

On this workload we observed a 4.5 GiB region cleared repeatedly and a separate 2.32 GiB region loaded through host-to-device copies. An exploratory strategy that brought both regions back shortened the reply but cost more render time. A large clear says little about how much of that memory the next launch will read.

The [Linux worker](../../experiment/recall_linux.h) uses CUDA activity only. It needs no model metadata, application names, parsed kernel arguments or prediction of the next prompt.

1. Record up to eight globally attached CUDA managed allocations per process. Keep addresses and CUDA buffer identities local. Only successful asynchronous host-to-device submissions of at least 8 MiB can add evidence. Gaps and transfers behind the high-water mark earn no credit.
2. At the first sampled compute launch after a gap of at least 750 ms, require a live lower-priority peer with recent compute activity. Require one visible GPU with concurrent managed access, the original context and a stream outside capture. Skip the legacy stream.
3. Consider regions from 256 MiB to 4 GiB that fit in half the GPU and have upload evidence for at least half their bytes. Pick the one with the most observed coverage. Recheck ownership, the managed flag and the CUDA buffer identity before queuing one [CUDA prefetch](https://docs.nvidia.com/cuda/cuda-driver-api/group__CUDA__UNIFIED.html) in the returning launch’s stream. CUDA controls actual residency. A request for 2,491,323,904 bytes does not measure physical PCIe traffic.
4. Retire records on free. An observed application placement policy or context teardown disables further hints. A rejected prefetch stops future attempts. The worker forwards the original launch and its return status. It never drops data, frees an app allocation or grants a memory lease.

[Lean proofs](../../VRAMShift/Recall.lean) cover upload credit across an arbitrary sequence of writes, repeated observations, size limits and the quiet interval. [C and Lean replay](../../tests/Pressure.lean) compares the arithmetic at boundary values. [Dispatch tests](../../tests/recall_stub.c) cover address reuse, captures, stale peers, busy locks, insufficient capacity, driver errors and explicit application placement. Driver behavior and end-to-end timing require hardware measurements.

## Windows

The Windows RTX 4090 reported managed memory support but returned zero for `CU_DEVICE_ATTRIBUTE_CONCURRENT_MANAGED_ACCESS`. The [CUDA API for GPU prefetch](https://docs.nvidia.com/cuda/cuda-driver-api/group__CUDA__UNIFIED.html) requires that capability. We kept the Windows placement policy unchanged.

We also tested a scheduling change that checks peer activity and priority a second time after a stream probe. The test ran Muse Glimmer 1.5 30B at 131,072 context with Wan 2.1 14B FP8 on Windows. The long review evaluated 7,439 tokens with this tokenizer. At steps 6 and 12 the change helped the review, but all three short-prompt videos took longer. A separate trial that increased the maximum priority wait from 4 to 16 ms on pending streams also delayed the short reply. Neither timing change is enabled.

| Review trigger | First token, release → experimental | Full reply, release → experimental | Video time, release → experimental |
| --- | ---: | ---: | ---: |
| 3, repeated pair | 8.527 → 9.994 s | 11.198 → 12.666 s | 27.811 → 28.658 s |
| 3, reversed order | 9.219 → 9.472 s | 11.881 → 12.072 s | 28.025 → 28.378 s |
| 6 | 5.695 → 2.618 s | 8.380 → 5.344 s | 25.339 → 22.575 s |
| 12 | 4.346 → 2.541 s | 7.010 → 5.255 s | 24.327 → 22.447 s |

We excluded an entire step 3 pair after video playback overlapped a trial. During the repeat, decoder utilization sampled about every three seconds stayed at zero. A second repeat reversed launch order and omitted the sampler. In both repeats the experimental policy was slower at step 3. The spread in these runs makes the Windows effect uncertain. For example, the same release worker delivered a first token after 3.249 s in the original step 3 control, 8.527 s on repeat and 9.219 s in the reversed pair. These measurements cannot identify a single cause for that variation.

## Reproduce

Use a trusted Linux source kit, one idle GPU, and the inputs from [the Linux comparison](63-linux-scheduling.md#repeat-the-comparison). llama.cpp b13533 used Qwen3 4B Q4_K_M, one slot, three CPU threads and all layers on the GPU. ComfyUI used the [Wan 2.1 1.3B workflow](../../workflows/wan-4070.json) at 320 × 192, nine frames, 24 steps and seed 42. The laptop ran Linux Mint 22.3 with kernel 7.0.0-44 and NVIDIA 595.112.07.

```bash
set -e
lab=maintainer/target/release/vramshift-lab
graph=(--single "$COMFY_PYTHON" "$COMFY_MAIN" "$MODEL_PATHS" "$PWD/workflows/wan-4070.json")
for pair in '6 regular' '6 review' '3 review' '3 regular' '12 regular' '12 review'; do
  read -r step task <<< "$pair"
  question=()
  if [[ $task == review ]]; then question=(--review); fi
  arms=(paced recall)
  case "$pair" in '6 review'|'3 regular'|'12 review') arms=(recall paced);; esac
  for arm in "${arms[@]}"; do
    hint=()
    if [[ $arm == recall ]]; then hint=(--recall); fi
    "$lab" compare pressure "$KIT" "$SERVER" "$GGUF" 32768 --uvm \
      "${hint[@]}" "${question[@]}" --step "$step" "${graph[@]}" > "$task-$step-$arm.json"
  done
done

# Separate reference runs at step 6
for mode in short review standard; do
  case "$mode" in
    short)    arm=native; options=(--uvm) ;;
    review)   arm=native; options=(--uvm --review) ;;
    standard) arm=current; options=(--review) ;;
  esac
  "$lab" compare "$arm" "$KIT" "$SERVER" "$GGUF" 32768 \
    "${options[@]}" --step 6 "${graph[@]}" > "ref-$mode.json"
done
```

`--uvm` enables llama.cpp’s own managed allocator for the LLM. `--review` sends a fixed code review from public project sources embedded in the lab executable. The [saved measurements](../../evidence/residency/linux-recall.json) group the pairs by prompt and step in ascending order, with the pacing control first in each pair. Run `vramshift-lab evidence` from the checkout root to verify the samples and recompute the medians.
