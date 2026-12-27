# 1.0 developer preview checks

The kit revision is `ab58f1e02276608468e149256d1cd70b32c253c6`. The test client in [maintainer](../../maintainer/src/stack.rs) includes the subsequent history polling fix. These are local qualification runs on 27 December 2026. The published 0.1 installers are separate builds.

## Linux

Linux Mint on an 8 GiB RTX 4070 Laptop, driver 595.112.07. We extracted the source-built kit under a separate account configuration directory and enabled session-only sharing. No login changes were needed.

- [Three-worker check](linux-check.json) and [three rounds](linux-rounds.json) both verified 72 MiB with 11 switches. The additional device round-trip and sparse readback tests also passed.
- [Two llama.cpp processes](linux-pair.json) used Qwen3 4B Q4_K_M, b13533, context 24,576. Six alternating 16-token completions matched a separate direct launch. Both original servers completed three GPU turns. The first managed response took 230 ms. Replies requiring a switch took 2.86–3.04 seconds.
- [Image sequence under interruption](linux-wan.json) used the [Wan 2.1 1.3B graph](../../workflows/wan-4070.json) on a separate ComfyUI instance and the same llama.cpp build at 2,048 context. The LLM had high priority. We disabled custom nodes and graph caching. The first test client incorrectly read history once as soon as success was signaled. It exited before the comparison and produced no result. The fixed client waits for the exact ID. It ran the control first, then the interruption test in the same processes.

| When did the LLM answer? | First reply completed | All work finished | Matching frames |
| --- | ---: | ---: | ---: |
| After the render | 20.07 s | 20.88 s | 9 |
| During the render at steps 5, 20 and 35 | 10.04 s | 31.26 s | 9 |

Times start at graph submission, after LLM warmup. The interrupt run returned to the renderer three times and preserved every decoded frame. This is a functional check. The fixed run order and warm caches preclude a general speed claim.

Use `vramshift-lab evidence` at the repository root to check the receipts and [test your stack](../../docs/test-your-stack.md) for the live procedure.

### Optional host extension

A [separate comparison](linux-wan-extension.json) enabled only the external Wan node in a temporary custom-node folder with two offload streams. The dynamic lookahead path ran in both generations. Each of the nine decoded frame hashes and the reply digest matched the core-only test, including all three round trips. The extension is optional and distributed separately from the core.
