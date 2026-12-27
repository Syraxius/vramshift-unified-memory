# Can a local agent read images after a long session?

> Archived study. Run the original commands in the [pre-v1 checkout](../v1.md#what-moved).

On a 24 GiB RTX 4090, Basalt hosted Muse Glimmer while ComfyUI generated an image. The new Windows worker passed **five post-render vision requests** with another 3 GiB allocated on the GPU. In a separate check within one of those jobs, Glimmer also read three test images before the render finished. All five output tensors matched their standalone references.

26 December 2026 · Windows build 26300 · NVIDIA driver 621.47 · Local development build, separate from the alpha.6 download. [Results and hashes](../../evidence/auto-execution-4090.json) · [Execution model](../execution.md)

## Where the previous worker stopped

The engine consulted CUDA before starting its image encoder. It needed roughly 539 MiB for the encoder alongside a 1,536 MiB reserve. With 2 GiB of extra allocations the previous worker reported 1,997 MiB free after lending the prompt buffers. With 3 GiB it reported 979 MiB. The engine returned HTTP 400 in both cases. A retry on an allocation error could never fire because the engine made no allocation request.

The Windows worker can now consolidate a shared turn, recall optional caches and move eligible private buffers of the active process to GPU-accessible system memory. It keeps the virtual addresses and compares every requested byte before installing a replacement. The worker queries CUDA again. The application decides whether the new reading is sufficient.

## What ran

- **LLM.** Muse Glimmer 1.5 30B Unbound in Basalt RTX40 0.3.16. Context 131,072, int8 KV, DFlash verification window 16, one running request and 1,536 MiB reserved. Verify a text reply and a three-panel color request before prefill.
- **Context.** Fill the cache with a long text request once at the start of each session. The first session submitted 104,175 prompt tokens. Two fresh sessions using the installed build each submitted 117,645. These are separate requests from the later image reads.
- **Render.** ComfyUI 0.49.0, PyTorch 2.11.0+cu128, default asynchronous allocator, Qwen Image 2.1 INT8 ConvRot, Qwen3-VL 8B INT8 ConvRot encoder, BF16 VAE and ChatRLabs Omni Turbo at strength 1. Eight Euler steps, simple schedule, CFG 1, denoise 1. Use a solid 896 × 1536 panel with RGB `0077aa` or `0077ab`, seed 77 or 78 and prompt “A single yellow ceramic bowl on a blue table 0” or the same ending in “1”.
- **Output.** Decode and re-encode with the same VAE. Check finite, nonconstant values and SHA-256 of the raw tensor with shape `[1, 64, 96, 56]`. The two seeds have distinct reference hashes. The vision input uses three separate solid-color PNGs, each 896 × 1536, with small RGB variations. Check the expected color name. This separates encoder availability from image interpretation quality.
- **Pressure.** After each render, hold three independent 1 GiB allocations using [the CUDA pressure fixture](../v1.md#what-moved). Fill each buffer and synchronize before the vision request. Release them before checking the capital of Japan in a new text request. Confirm stable PIDs, fresh GPU turns, the intended worker in both servers and an empty ComfyUI queue.

| Session | Seed | Render including any interruption | Post-render vision | Next text |
| --- | ---: | ---: | ---: | ---: |
| Isolated, first | 77 | 41.11 s | Red in 10.92 s | 625 ms |
| Same servers | 78 | 35.22 s | Green in 9.45 s | 562 ms |
| Same servers | 77 | 34.55 s | Blue in 9.38 s | 578 ms |
| Installed, interrupted | 77 | 58.81 s | Red in 9.64 s | 594 ms |
| Installed, uninterrupted | 77 | 38.27 s | Red in 10.88 s | 594 ms |

For the interruption, submit the blue panels at step 2 of 8, before applying background pressure. The answer arrived **24.36 s** later. ComfyUI still listed the original prompt ID as running. The applications took another GPU turn during the answer. The last row skips that earlier vision request so the long prompt directly precedes the render and pressure check. Both applications ran at normal priority. [Verification procedure](../verification.md#windows-vision-handoff-regression)

## How much fits in one allocation?

The [Rust pressure test](../../runtime/examples/pressure.rs) requested **25,823,805,453 bytes** at one CUDA address, 64 MiB plus 13 bytes above the driver's reported capacity of 25,756,696,576 bytes. It filled 16 MiB tiles with position-dependent patterns and checked every byte, including the partial final tile. A second CUDA client took a turn. The first client read and verified every byte again at the same address.

This tests one ordinary synchronous allocation on a single visible device with host mapping support. A model can also allocate native pools, workspace and driver state, each subject to its own constraints. For small buffers, 658 simultaneous 2 KiB requests changed the reported free space by 2 MiB. That is an observed driver difference, separate from the worker's payload accounting.

## What does the worker cost when everything fits?

We ran Qwen3 4B with a 4,096-token context per llama.cpp server. Each path occupied each position once in three rounds. The control launched directly with automatic injection removed. The other two used the previous local worker and the rebuilt worker. All **342 timed replies** matched the reference token and text digests for their request.

| Median of three batch totals | Direct llama.cpp | Previous worker | Rebuilt worker |
| --- | ---: | ---: | ---: |
| One server, 18 complete replies | 14.083 s | 14.123 s | 14.118 s |
| Sum of time to first token for those 18 replies | 499 ms | 511 ms | 542 ms |
| Two servers, five alternating pairs | 798 ms | 809 ms | 781 ms |
| Two servers, five simultaneous pairs | 770 ms | 738 ms | 738 ms |

The single-server total was within 0.3% of direct. The median sum of first-token waits rose by 44 ms across 18 prompts. The simultaneous median was 4.2% below direct and within 1 ms of the previous worker. The ranges overlap across runs. These short controls support a capacity improvement with similar total time on a fitting workload. They do not establish a general inference speedup.

## Replay or repeat

From the repository root, replay the stored per-request times and hashes offline. The replay checks the nine ordered batches against the 38 reference digests, then checks the tensor controls, color sequence, interruption and test order.

```sh
cargo run --locked --manifest-path runtime/Cargo.toml --example replay_execution
```

For the allocation probe, use a Windows x64 development worker and an idle GPU. The test requires free RAM and commit headroom of more than twice the reported device capacity. It uses an isolated settings directory. Supply the absolute path to the worker.

```powershell
cargo run --release --locked --manifest-path runtime/Cargo.toml --example pressure -- (Resolve-Path -LiteralPath .\build\nvsb-apps.dll).Path
```

To repeat the fitting workload, supply the same llama.cpp server and GGUF paths to [auto_solo](../v1.md#what-moved) and [auto_inference](../v1.md#what-moved). The first harness warms up and streams twelve 96-token and six 384-token replies. The second primes both servers twice, then requests 16 tokens per reply. Use the GPU backend with full layer offload. Replace `--native` with `--library` and an absolute DLL path for each worker. Rotate direct → previous → rebuilt by one position per round.

```powershell
python experiment/auto_solo.py --native --server $server --model $model --context 4096 --suite mixed --threads 4
python experiment/auto_inference.py --native --server $server --model $model --context 4096 --pairs 5 --prime 2
```
