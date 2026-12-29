# Published kit measurements · v1.0.0-alpha.2

[Experiment 65](../../docs/experiments/65-release.md) covers the Windows RTX 4090 and Linux RTX 4070 Laptop runs on 29 December 2026. The controller and CUDA workers came from the [downloadable release](https://github.com/Syraxius/vramshift-unified-memory/releases/tag/v1.0.0-alpha.2). The client that records a trial runs separately from the workers.

## Replay the checks

From the root of a checkout that includes this directory, run the following command with Rust installed. No GPU or downloaded models are needed.

```sh
cargo run --release --locked --manifest-path maintainer/Cargo.toml -- evidence
```

The command exits nonzero on an inconsistent record. Read the **`alpha2`** object for this release. Other top-level fields replay earlier studies. The [Rust checker](../../maintainer/src/evidence/alpha2.rs) verifies the build identifiers, input and reply hashes across comparable runs, progress traces, trigger steps, turn counts and mode-specific counters. It recomputes medians, totals and how often the full answer arrived before render completion. Replay checks consistency of the stored data. [Running the workloads](../../docs/experiments/65-release.md#how-to-repeat-the-tests) is a separate hardware test.

| Records | What to compare |
| --- | --- |
| [Linux capacity](linux-capacity.json) | Launches with both model servers, the failed allocation from direct launches, and a separate llama.cpp auto-fit control |
| [Linux](linux-pair.json) and [Windows](windows-pair.json) alternating servers | One direct reference and six alternating 16-token replies per platform |
| [Windows image and reply pairs](windows-overlap.json) | The same eight tasks per schedule. For each pair, take the later of `image_us` and `sent_us + reply.done_us`, then sum those times. |
| [Windows solo](windows-solo.json) and [Windows pair](windows-batch.json) | One or two warm 128-token replies. Keep the preparation time separate. |
| [Linux resident pair](linux-resident.json) | Two servers replying at once, in direct, managed, managed, direct order |
| [Linux Qwen3](linux-short.json) and [Windows Glimmer](windows-glimmer.json) | Four matched short-video pairs per GPU plus a separate automatic-sharing launch. These are the README chart inputs. |
| [Windows 480p review](windows-480p.json) | Diagnostic only. Log summaries retain the timeouts and first failed frame check. The 8.5 GiB reserve trial preserves both sets of 33 frame hashes. |
| [Windows Qwen3](windows-qwen.json) | A smaller LLM with the same Windows video model |
| [Linux 32K](linux-32k-regular.json) and [Linux 32K code review](linux-32k-review.json) | Three question timings per mode. The direct step 12 review is retained as a late reply. |
| [Linux four clients](linux-four-clients.json) | Diagnostic only. Two batches differed from warm-up and three direct controls failed during rendering. |

## Reading a record

The kit revision is `154cbd1a5e7ac91eb01d0042126b63c1f0c1ed3a`. The SHA-256 hashes of the extracted `manifest.json` files are `75714b02b3bd05d67da164000493af08b706d223eba645e02ab08799ee227449` on Linux and `6de5e970a5f8b5aba05ba853f3306794aac5b33915af5acea5982ce22e619a91` on Windows. A direct run records the reference kit for pairing. Its worker inventory is empty.

- **Modes.** `direct` maps to `native`. `automatic` maps to `current`. Both `paced` and `prefetch` use `pressure`, with recall counters on the latter. The resident pair uses `managed`.
- **Clocks.** Values with the `_us` suffix are microseconds. `sent_us` is relative to image or video submission. `first_us` and `done_us` are relative to the question. `total_us` on a render ends at the video success event, even when an answer arrives later. `history_us` includes the subsequent job-history lookup. The pair command reports milliseconds.
- **Checks.** `matched` covers the reply against warm-up. For nine-frame jobs the client also requires decoded frames to match the uninterrupted control before emitting a record. The release checker compares those frame hashes between runs. A late or changed answer stays visible. A timeout has no inferred completion time.
- **Scope.** The capacity and four-client records include observations from the launch scripts and error logs. The comparison client emits the other per-run measurements. No local paths, process IDs, prompts, replies or generated media are needed for replay.
