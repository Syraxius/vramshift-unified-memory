# When can two CUDA applications stay on the GPU together?

> Archived v1 source experiment. The results below describe the build tested here. For current measurements see [two resident servers on Linux](65-release.md#two-simultaneous-servers) and [one or two servers on Windows](65-release.md#warm-llm-servers).

**27 December 2026 · v1 experiment · opt-in.** The default worker gives each process up to half the sharing budget. A server with a large context can exceed its half even when the other server needs very little. The experimental worker lets their reservations differ in size. In all 20 warm two-server comparisons, both workers were active with reservations before and after the timed requests. Neither turn counter changed.

![Two Qwen3 4B processes answering one prompt each, compared with direct llama.cpp and fixed shares](../media/resident-pair.svg)

## What the timings mean

Two separate llama.cpp servers each generated 128 tokens. We launched both requests together and timed the slower completion from the common start. The solo control generated the same first reply with one 8,192-token server. On the shared runs, the Windows contexts were 81,920 and 8,192 tokens. The Linux contexts were 8,192 and 512 tokens. Compare **within each row**. The machines, drivers and context sizes differ.

| Machine and workload | Native median | Adaptive median | Median paired ratio | 95% upper bound | Later first token, native → adaptive |
|---|---:|---:|---:|---:|---:|
| [Linux, solo](../../evidence/residency/linux-solo.json) | 1.585 s | 1.584 s | 0.9994 | 1.0026 | 44.2 → 44.2 ms |
| [Linux, two servers](../../evidence/residency/linux-pair.json) | 3.285 s | 3.101 s | 0.9438 | 0.9446 | 73.7 → 70.7 ms |
| [Windows, solo](../../evidence/residency/windows-solo.json) | 0.528 s | 0.528 s | 1.0032 | 1.0162 | 26.4 → 26.8 ms |
| [Windows, two servers](../../evidence/residency/windows-pair.json) | 1.521 s | 1.508 s | 0.9926 | 1.0002 | 41.1 → 42.3 ms |

**Single-server performance was close to native.** The clearest gain came from avoiding an unnecessary handoff on the Linux laptop. Its fixed-share control took 6.136 s, with both workers taking a new turn. Windows took 1.807 s with fixed shares. Each fixed number is a median of three additional launches, useful for isolating the change. The ten matched pairs compare with **direct llama.cpp**.

These are warm timings. Two servers get an initial reply each and two alternating rounds before the timed burst. Including all initialization, warmup, process inspection and teardown, the median Windows managed/native ratio was 1.336 for a pair and 1.018 for solo. That whole-process clock includes the benchmark harness. We did not collect the equivalent clock on Linux. Short-lived jobs can spend more time getting ready than they save during inference.

The [Linux boundary probe](../../evidence/residency/linux-boundary.json) increased the first context to 10,240 tokens. The worker refused an overlapping reservation, switched turns and took 6.27 s versus 3.27 s direct. The reserve includes headroom, and both peak readings can include other users of the device. This makes the estimate conservative.

## A video render is a different workload

[Experiment 58](58-elastic.md) follows up on Windows with a new policy, a single interactive client and two different LLMs. The timings below use the earlier worker and four simultaneous clients.

Four clients each asked for 128 tokens at step 6 of a 24-step Wan 2.1 render. Each launch also rendered the same graph without interruption. The nine decoded frames matched the control. All four **measured** replies matched across modes on each GPU. Some differed from the same launch’s initial LLM warmup, including with native Windows. Repeated batched requests can produce different text, and these data do not establish the cause. The strict output gate failed. These single probes are diagnostics, excluded from the paired series.

| Time to finish both jobs | Native | Fixed shares | Adaptive shares | Guarded CUDA pool |
|---|---:|---:|---:|---:|
| [Linux, Wan 1.3B](../../evidence/residency/linux-render.json) | 12.51 s | 17.87 s | 17.82 s | Windows experiment |
| [Windows, Wan 14B](../../evidence/residency/windows-render.json) | 12.96 s | 59.93 s | 57.01 s | 24.09 s |

The 8,192-token context was split into four slots. At 32,768 tokens on Linux, the native render failed and the adaptive run finished in 22.95 s. The first harness recorded the failure without a driver error. We cannot attribute it to a particular cause.

The two Windows peaks exceeded the joint budget. Both policies switched turns. The Windows response to memory pressure moved 11 eligible buffers totaling 54 MiB into RAM during a diagnostic run. Suppressing partial moves when the complete target was unreachable gave 56.97 s versus 56.55 s with tracing alone. We discarded that change.

A more useful experiment left some temporary allocations in CUDA’s default stream-ordered pool. Simply raising the size cutoff gave 24.24 s. The guarded version took **24.09 s** and routed 48,959 allocations during the timed interval. The later [packaged probe](../../evidence/residency/windows-staged.json) took **24.96 s**. Direct execution remained faster. In the first guarded probe the last client began receiving text at 2.06 s versus 0.17 s native. The measured frames and replies agreed, but the warmup mismatch remained. Keep this route experimental.

## What the worker can establish

- [Admission](../../experiment/auto_native.h) requires stable samples, the submission gate, a live lease, a free slot and the existing restore checks. A high-priority applicant skips the speculative invitation delay. A waiting writer takes precedence over a new speculative reader. Failed speculative reservations defer retries for one, two, then four successful exclusive grants. The counter saturates for that process.
- [Two mirrored byte ranges](../../experiment/pair_budget.h) represent each worker’s peak memory plus its scratch allowance. The first worker reserves a prefix on one file and a suffix on the other. The second reverses those positions. Both locks must succeed. This arrangement protects the smaller budget when the two capacity readings differ. The fixed-policy locks stay held in shared mode, excluding incompatible readers. A failed lock or unsupported operation gives no permission to share.
- [Lean](../../VRAMShift/PairBudget.lean) proves exact packing for two positive reservations and composes it with the scratch and active-memory ledgers. It proves an arithmetic bound for an individual pool routing decision given a valid observation. The proofs assume lock exclusion, valid measurements and completed driver operations. They do not establish future memory use, coverage of unknown CUDA calls or wall-clock latency.
- The [Windows pool experiment](../../experiment/auto_async.h) applies after growth admission on one device, with an ordinary default pool, matching stream context and no capture. Requests from 2 MiB up to but excluding 128 MiB can use this path if the [CUDA pool usage reading](https://docs.nvidia.com/cuda/cuda-driver-api/cuda_driver_api/group__CUDA__MALLOC__ASYNC.html) plus the request is at most 512 MiB. This bounds the decision on the sample. CUDA can reserve more physical memory and other allocations can change the measurement. CUDA owns the allocation through free. The worker never replays a failed submission.

## Single-model research

We reran the integer part of a Q4_K product on Qwen3 4B weights. Each graph includes the layout conversion, if any, and 128 products. Each variant had 12 timed samples. The [Rust reference](../../maintainer/src/blocks.rs) compares both integer terms for every block on eight signed inputs, covering 778,240 results per matrix. CPU reference hashes agreed between machines. These times exclude floating-point scaling, final accumulation and token generation.

| Median per product | Original layout | Striped | Striped with prepared inputs |
|---|---:|---:|---:|
| [Linux, one matrix](../../evidence/residency/linux-blocks.json) | 23.30 µs | 16.88 µs | 16.58 µs |
| Linux, eight matrices | 480.72 µs | 492.30 µs | 492.27 µs |
| [Windows, one matrix](../../evidence/residency/windows-blocks.json) | 7.65 µs | 7.01 µs | 6.98 µs |
| Windows, eight matrices | 130.61 µs | 133.74 µs | 133.69 µs |

The advantage disappeared when cycling through eight matrices. Transparent CUDA interception cannot infer a kernel’s full arithmetic or the lifetime of its inputs from a launch address. We left application kernels unchanged.

We also [replayed the archived measurements](../../maintainer/src/evidence/optimization.rs) for four other approaches. These are checks of earlier data, separate from this run.

| Approach | Finding and decision |
|---|---|
| [Pin a fixed input](39-fixed-input.md) | Both 12-reply batches took about 26.6 s with registration versus 31–32 s direct. The host must own and release the region. The worker does not pin arbitrary mappings. |
| [Size a cache under pressure](43-pressure.md) | The validation batch took 5.40 s versus 5.42 s with the same setting applied directly. Use the engine’s supported sizing controls. |
| [CPU placement](32-inference-placement.md) | With seven workers the spread placement cut 17.35 s to 15.44 s and 11.91 s to 10.37 s in the replayed comparisons. Keep topology tuning explicit. |
| [Avoid repeated uploads](41-routes.md) | The boundary plan took 43.54 s versus 43.91 s direct. Filling the cache cost 1.47 s. Count setup before choosing a cache. |

## Reproduce and check

The Windows RTX 4090 used driver 621.47 and llama.cpp b13468. The Linux Mint 22.3 RTX 4070 Laptop used driver 595.112.07 and b13533. [Recorded launches](../../evidence/residency/) include the model and engine hashes, worker manifests, response digests and timings. The early series binds the input hashes once per file. The development snapshots share base commit `eb1edeb` and have different manifests from the subsequently packaged workers. In the Windows timing build, the pair and explicit transfer experiments shared a C flag. We separated them before packaging. The Windows timings describe the earlier build. We rechecked one native and one adaptive two-server launch on each [Linux](../../evidence/residency/linux-staged.json) and [Windows](../../evidence/residency/windows-staged.json) package. Both kits passed three-worker GPU diagnostics with 11 switches. Those smoke checks do not extend the original sample size.

From the repository root, run the following commands to replay the results without a GPU.

~~~sh
cargo run --locked --manifest-path maintainer/Cargo.toml -- evidence
cargo run --locked --manifest-path maintainer/Cargo.toml -- paired evidence/residency/linux-pair.json
~~~

For new measurements, use a complete verified v1 kit, absolute paths, an idle GPU and a clean shell. The lab launches its own servers in a disposable profile, verifies local endpoint ownership, inspects CUDA mappings and checks worker enrollment. A command produces one JSON record. Preserve exit status as well as output, since output mismatches produce a diagnostic record and return failure. Use `current` for the fixed control. On Windows `pool` opts into both adaptive reservations and the guarded stream allocator. None of these commands changes sign-in settings.

~~~sh
lab=maintainer/target/release/vramshift-lab
"$lab" compare native "$KIT" "$SERVER" "$GGUF" 8192 512
"$lab" compare adaptive "$KIT" "$SERVER" "$GGUF" 8192 512
"$lab" compare adaptive "$KIT" "$SERVER" "$GGUF" 8192
"$lab" compare adaptive "$KIT" "$SERVER" "$GGUF" 8192 "$INTERPRETER" "$MAIN" "$PATHS" workflows/wan-4070.json
~~~

The render command requires an existing ComfyUI environment and a trusted local model paths file. Windows used a copy of the graph with `wan2.1_t2v_14B_fp8_scaled.safetensors` as the diffusion weights. The separate `blocks VERIFIED_PTX GGUF 1|8` command requires the exact private [experiment 42](42-affine.md) PTX artifact and weights identified in the records.

Choose 10, 20 or 30 pairs before collecting. Alternate native–candidate and candidate–native in a JSON `launches` array. The [paired analysis](../../maintainer/src/paired.rs) uses a one-sided distribution-free sign bound for the median managed/direct ratio assuming independent pairs. Its upper order statistic is 9, 15 or 20 respectively. The warm gate requires an upper bound at most 1.03 and, for the worst client in each pair, first output within the larger of 5% or 50 ms of native by the same bound. Two-server trials also require both workers to be active with reservations and unchanged turn counts across the measured burst. A passing warm result alone cannot qualify the renderer, cold startup or a different worker build.
