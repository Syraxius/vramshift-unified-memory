# Archived 1.0 developer preview checks

For tests of the downloaded v1.0.0-alpha.2 kits, see the [release records](../alpha2/).

The kit revision is `ab58f1e02276608468e149256d1cd70b32c253c6`. The [graph](../../maintainer/src/stack.rs) and [server pair](../../maintainer/src/pair.rs) clients include later changes to how measurements are collected. These are local qualification runs on 27 December 2026. The published 0.1 installers are separate builds.

All server pairs used the same Qwen3 4B GGUF on both machines (SHA-256 `7485fe6f11af29433bc51cab58009521f205840f5b4ae3a32fa7f92e8534fdf5`). Run `vramshift-lab evidence` at the repository root to check the receipts. See [test your stack](../../docs/test-your-stack.md) for the live procedure.

## Windows

Windows on a 24 GiB RTX 4090, driver 621.47. The [three-worker check](windows-check.json) compared 72 MiB across 11 switches. The [two-worker check](windows-rounds.json) verified six restores over three rounds with zero retries. All workload tests used separate profiles. Only after the portable kit passed did we install and recheck the Windows build.

| Workload | Observed behavior |
| --- | --- |
| [Allocation larger than the card](windows-pressure.json) | Two complete readbacks of 25,823,805,453 bytes at the original address, one before and one after a second CUDA client took the GPU. The allocation exceeded the driver's reported capacity by 64 MiB plus 13 bytes. |
| [Glimmer + ComfyUI](windows-vision.json) | Three renders, five correct color identifications and four correct text answers. Both workers kept their original process IDs and loaded the staged DLL. |
| Qwen3 4B at 98,304 context per server | Six alternating replies matched the direct launch with both the [portable kit](windows-pair.json) and [installed kit](windows-installed.json). Each original process took three GPU turns per test. |
| Qwen3 4B at 32,768 context per server | Both servers stayed active over the last two request cycles in [run 1](windows-together-1.json), [run 2](windows-together-2.json) and [run 3](windows-together-3.json). All 30 replies matched the direct launches. |

**Vision and memory pressure.** The external test harness used Muse Glimmer 1.5 on Basalt with a 131,072-token context, verification window of 16 and 1,536 MiB reserved. The ComfyUI instance used `cudaMallocAsync` and Qwen Image 2.1 with three steps at 896 × 1536. The graph rendered a ceramic bowl, decoded the result and encoded it again. Independent solid-color inputs exercised Glimmer’s vision path. Glimmer correctly identified blue in 10.52 seconds while the second job was in progress. That job resumed, and the third job repeated the first input. The first and third latent hashes matched and the second differed. These are latent comparisons. The test did not fill the entire context or reproduce an editor conversation.

The [pressure probe](../../runtime/examples/pressure.rs) compares every byte, including the partial last tile. Its receipt summarizes both client readings. The vision receipt records timings and hashes of the raw latent tensors. Both summaries omit local paths, identifiers and model outputs.

**Sharing when both servers fit.** Both sizes used llama.cpp b13468, Qwen3 4B Q4_K_M, one slot and 16 output tokens. The initial 32K check expected a switch on every request. The next check expected immediate joint residency. Both assumptions failed. One warmup cycle also proved insufficient on a repeat. We fixed the observation period before the three reported runs. Each includes three startup cycles and two measured cycles. The turn counters settled at [3, 2], [2, 1] and [3, 2]. The last four replies in each run took 74–79 ms apiece. This measures alternating requests. It does not measure parallel throughput.

The optional explicit Basalt launcher has a separate Windows pipe delegation check. A child exchanged messages over both handles. The bridge rejected a different engine and a repeated delegation. The real Glimmer test used automatic sharing.

## Linux

Linux Mint on an 8 GiB RTX 4070 Laptop, driver 595.112.07. We extracted the source-built kit under a separate account configuration directory and enabled session-only sharing. No login changes were needed.

- [Three-worker check](linux-check.json) and [three rounds](linux-rounds.json) both verified 72 MiB with 11 switches. The additional device round-trip and sparse readback tests also passed.
- [Two llama.cpp processes](linux-pair.json) used Qwen3 4B Q4_K_M, b13533, context 24,576. Six alternating 16-token completions matched a separate direct launch. Both original servers completed three GPU turns. The linked run took 226 ms for the first managed response and 2.87–3.05 seconds for replies requiring a switch. Two launch attempts without the required CUDA 12 runtime were rejected before any comparison. Only the test shell used the existing CUDA 12 library path.
- [Image sequence under interruption](linux-wan.json) used the [Wan 2.1 1.3B graph](../../workflows/wan-4070.json) on a separate ComfyUI instance and the same llama.cpp build at 2,048 context. The LLM had high priority. We disabled custom nodes and graph caching. The first test client incorrectly read history once as soon as success was signaled. It exited before the comparison and produced no result. The fixed client waits for the exact ID. It ran the control first, then the interruption test in the same processes.

| When did the LLM answer? | First reply completed | All work finished | Matching frames |
| --- | ---: | ---: | ---: |
| After the render | 20.07 s | 20.88 s | 9 |
| During the render at steps 5, 20 and 35 | 10.04 s | 31.26 s | 9 |

Times start at graph submission, after LLM warmup. The interrupt run returned to the renderer three times and preserved every decoded frame. This is a functional check. The fixed run order and warm caches preclude a general speed claim.

### Optional host extension

A [separate comparison](linux-wan-extension.json) enabled only the external Wan node in a temporary custom-node folder with two offload streams. The dynamic lookahead path ran in both generations. Each of the nine decoded frame hashes and the reply digest matched the core-only test, including all three round trips. The extension is optional and distributed separately from the core.
