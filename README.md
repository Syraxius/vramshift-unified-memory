<h1 align="center"><img src="desktop/public/mark.svg" width="40" height="40" align="absmiddle" alt=""> VRAMShift Unified&nbsp;Memory</h1>

<p align="center"><strong>Keep your local LLM, image and video models running on one GPU.</strong></p>

<p align="center">
  <a href="https://github.com/Syraxius/vramshift-unified-memory/releases/tag/v1.0.0-alpha.1"><img src="https://img.shields.io/badge/v1.0.0--alpha.1-087f70" alt="Download v1.0.0-alpha.1"></a>
  <a href="https://github.com/Syraxius/vramshift-unified-memory/actions/workflows/check.yml?query=branch%3Amain"><img src="https://img.shields.io/github/actions/workflow/status/Syraxius/vramshift-unified-memory/check.yml?branch=main&amp;label=tests" alt="Builds and tests"></a>
  <a href="runtime/"><img src="https://img.shields.io/badge/Rust-b94728?logo=rust&amp;logoColor=white" alt="Rust controller"></a>
  <a href="docs/verification.md#what-lean-verifies"><img src="https://img.shields.io/badge/Lean_proofs-405db8" alt="Policy proofs in Lean 4"></a>
</p>

**Keep your local agent running while ComfyUI renders, even when the models won’t fit in VRAM together.** VRAMShift works at the CUDA layer on Windows and Linux. It moves data between VRAM and system RAM so [apps like llama.cpp, Basalt and ComfyUI](#will-it-work-on-my-gpu) can share an NVIDIA GPU without manual model swaps, server restarts or an API proxy.

On a **24 GiB GPU**, Glimmer 30B and Wan 14B kept [**34.2 GiB** allocated across VRAM and system RAM](#benchmarks). In a separate [opt-in Windows experiment](docs/experiments/62-pressure.md), Glimmer’s median time to first token during a render fell from **842 ms to 122 ms**. The four videos took **12.9% less time in total**.

**[Windows .exe](https://github.com/Syraxius/vramshift-unified-memory/releases/download/v1.0.0-alpha.1/VRAMShift-Setup-x64.exe)** · **[Linux .deb](https://github.com/Syraxius/vramshift-unified-memory/releases/download/v1.0.0-alpha.1/vramshift-linux-amd64.deb)** · **[Agent setup](#setup-with-an-agent)**

**1.0.0-alpha.1** enables automatic sharing after the first successful GPU check. [Upgrading from 0.1 or a local preview?](docs/v1.md)

> “Generate a hot air balloon over a lake. Check the image, then turn it into a video.”

Your agent uses a **local LLM** to direct a **local image model**, inspect the still and pass it to a **local video model**. Ask for a change to the next shot halfway through. Your agent can reply, then ComfyUI resumes the same video job.

**Already have a workflow?** Launch your apps as usual. [Prioritize the one you interact with](docs/automatic.md#prioritize-an-interactive-app) or [try sharing without installing](docs/automatic.md#try-without-changing-login-settings).

[![Play the 54-second walkthrough. ComfyUI pauses at 53% while llama.cpp answers, then resumes on the same GPU.](docs/media/walkthrough.gif)](docs/media/walkthrough.gif?raw=true)

*This simplified view of [GPU scheduling](#how-vramshift-shares-gpu-memory) shows one model at a time so you can follow each handoff. When there’s room, compatible apps can run together.*

[Animation](docs/media/walkthrough.mp4) · [Still](docs/media/walkthrough.png) · **[Watch a real Codex + Muse Glimmer session, uncut](https://raw.githubusercontent.com/Syraxius/vramshift-unified-memory/main/docs/media/agent-session.mp4)** · [Follow the job IDs](docs/local-agent.md#watch-a-real-codex-session)

## Setup with an agent

Paste this into a coding agent on the machine with your GPU.

```text
Install VRAMShift v1.0.0-alpha.1 from https://github.com/Syraxius/vramshift-unified-memory for this account. Follow skills/vramshift-setup/SKILL.md at that tag. Verify the download and check for an existing install first. Follow the migration guide if upgrading. Run setup on an idle GPU and confirm automatic sharing. Keep my apps, models, rules and any saved Off choice intact. Show me what to reopen, how to give an interactive app priority and how to turn sharing off.
```

The check uses three small CUDA workers. It needs no model download. [Setup skill](skills/vramshift-setup/SKILL.md) · [Headless CLI](docs/cli.md) · [Test-only prompt](docs/automatic.md#try-without-changing-login-settings)

## Quick start

[**v1.0.0-alpha.1 for Windows**](https://github.com/Syraxius/vramshift-unified-memory/releases/download/v1.0.0-alpha.1/VRAMShift-Setup-x64.exe) · [**Debian / Ubuntu / Mint**](https://github.com/Syraxius/vramshift-unified-memory/releases/download/v1.0.0-alpha.1/vramshift-linux-amd64.deb) · [Portable kits](https://github.com/Syraxius/vramshift-unified-memory/releases/tag/v1.0.0-alpha.1) · [Verify downloads](docs/install.md#verify-a-release-download) · [Build from source](docs/alpha.md#reproduce-the-desktop)

1. **Install on an idle GPU.** Windows Setup opens the app. On Linux, open VRAMShift from Applications. The first successful check enables sharing unless you previously chose Off.
2. **Open your apps normally.** On Windows, fully quit and reopen the editor or terminal that starts them. On Linux, sign out and back in. Restart any servers that were already running and check their process IDs in **Applications**.
3. **For faster interactive replies**, give your LLM server [High priority](docs/automatic.md#prioritize-an-interactive-app) before launching it. You can [exclude an executable or turn off sharing](docs/automatic.md#disable-or-exclude-an-app) for future launches.

[Verify a handoff](docs/automatic.md#verify-your-apps) · [Upgrade and rollback](docs/v1.md#upgrade-a-single-account) · [SSH and systemd](docs/linux.md#ssh-and-boot-services) · [Troubleshooting](docs/troubleshooting.md)

## Benchmarks

### What if the models won’t fit together?

**On a 24 GiB RTX 4090**, Glimmer held 15.9 GiB and Wan held 18.3 GiB. VRAMShift moved data between VRAM and system RAM as the two apps took turns. Glimmer answered a code question, then ComfyUI resumed the same 480p video. All 33 frames matched the uninterrupted control.

![Glimmer’s 15.9 GiB and Wan’s 18.3 GiB trade places between VRAM and system RAM. Both processes stay open.](docs/media/alpha5-memory.svg)

[Windows alpha.5 memory samples](docs/experiments/54-alpha5.md#the-full-wan-workflow) · [Three apps sharing one GPU](docs/experiments/24-three-performance.md) · [Compare with unloading and llama-swap](docs/benchmarks.md#three-replies-and-one-image)

**On an 8 GiB Linux laptop**, llama.cpp held four 8K context slots for Qwen3 4B. ComfyUI needed another 1.96 GiB for Wan. All three direct attempts failed in the text encoder. **Both runs with automatic sharing finished.** All eight coding replies and 36 decoded frames matched their references. [RTX 4070 Laptop test](docs/experiments/52-agent-render.md) · [Render timeline](docs/media/automatic-video.svg)

**One allocation larger than the card.** In a [Windows v1 test](docs/experiments/56-execution.md#how-much-fits-in-one-allocation), a CUDA process allocated 64 MiB plus 13 bytes beyond the GPU’s reported capacity. It verified every byte at the same address before and after another process used the GPU.

### How fast can my agent answer during a video render?

On a 24 GiB RTX 4090, we asked Muse Glimmer 1.5 30B the same coding question while ComfyUI rendered a video with Wan 2.1 14B. Each run had one question, at step 3, 6, 9 or 12 of 24. **All four replies started and finished sooner with VRAMShift. All four videos finished sooner too.**

<picture>
  <source media="(max-width: 600px)" srcset="docs/media/glimmer-wan-compact.svg">
  <img src="docs/media/glimmer-wan.svg" alt="Windows RTX 4090, direct versus opt-in VRAMShift. Median first token 842 ms versus 122 ms. Median 128-token reply 10.15 s versus 2.96 s. Four videos combined 97.30 s versus 84.71 s.">
</picture>

**Direct** means running llama.cpp and ComfyUI with the same settings and no VRAMShift. Windows managed memory in both cases. The **opt-in Windows experiment** paced background CUDA submissions and gave the LLM priority. Median time for a 128-token reply fell from **10.15 s to 2.96 s**.

With **Qwen3 4B**, the median reply fell from **1.57 s to 0.60 s**. The two videos took essentially the same total time, 28.35 s direct and 28.29 s with VRAMShift. Across all 21 launches, including the earlier policies, every reply and all nine decoded frames per video matched their controls.

[All timings and settings](docs/experiments/62-pressure.md) · [Run a comparison](docs/experiments/62-pressure.md#repeat-and-audit) · [Raw measurements](evidence/residency/windows-pressure.json)

### How quickly can an agent review code during image generation?

**Windows alpha.6 source build** · While ComfyUI generated a 1024 × 1024 image with Qwen Image 2.1, Glimmer read three files. The first 128 tokens took **5.76 s instead of 20.16 s**. The longest pause between tokens fell from **3.00 s to 23 ms**. The image and 128 tokens were both ready **30% sooner**, in 24.74 s instead of 35.49 s.

Across ten paired runs on an RTX 4090, spanning four workloads, streaming always started sooner and both outputs were ready earlier. [Compare all four workloads](docs/media/alpha6-review.svg) · [Medians, settings and output checks](docs/experiments/55-return-window.md#alpha6-source-build)

### Can an agent still see images after a long session?

**Basalt + ComfyUI on a Windows development build** · After processing a **117,645-token prompt**, Glimmer identified colors in three test images during a render. With another 3 GiB of GPU allocations held open after the render, it read three more images in **9.64 s**. All five renders in this study matched the standalone output tensors byte for byte. [Windows development build and allocation tests](docs/experiments/56-execution.md)

### What if everything already fits?

**Two llama.cpp servers** · With [adaptive reservations](docs/experiments/57-residency.md) enabled in a v1 experiment, both Qwen3 4B servers stayed in VRAM for all ten timed runs on each GPU. On the 8 GiB Linux laptop, the median time for both 128-token replies fell from **3.29 s to 3.10 s**. On Windows the same measure was 1.52 s direct and 1.51 s with VRAMShift.

A single server ran close to native speed on both machines. A [four-client video test](docs/experiments/57-residency.md#a-video-render-is-a-different-workload) took longer with that policy. [Two-server chart](docs/media/resident-pair.svg) · [Benchmark guide](docs/benchmarks.md) · [Replay the v1 results without a GPU](docs/optimizer.md)

## Will it work on my GPU?

**Start here if each model runs well alone but the second one causes a CUDA out of memory error or stalls the first.** Allow system RAM for parked data. If both already fit, [compare your own workload](docs/automatic.md#verify-your-apps) before enabling sharing everywhere.

| Your setup | What to know |
| --- | --- |
| [Windows](docs/install.md#windows) | x64 with WebView2. Sharing uses the per-user CUDA tool setting. [Verify the build](docs/install.md#verify-a-release-download) with GitHub attestations. Windows packages are unsigned. |
| [Native Linux](docs/linux.md#automatic-sharing) | x64 with driver checkpoint support for live switching. Confirm `live_swapping` and the process state with `vramshiftctl auto status`. |
| llama.cpp, Basalt, ComfyUI | Keep your endpoints, batching and quantization. Windows v1 supports ComfyUI’s default async allocator. [Check the active worker and its status](docs/automatic.md#windows-comfyui). |
| Multiple GPUs | Automatic swapping on Windows needs one visible GPU. [Explicit GPU groups](docs/gpu-groups.md) are experimental. |

In this alpha, some CUDA operations require the app to stay resident. [Tested apps](compatibility.json) · [Known limits](docs/release.md#known-failure-boundaries) · [Recovery](docs/recovery.md) · [Hardware reports](docs/qualification.md)

## How VRAMShift shares GPU memory

Each app keeps its own CUDA context. A worker inside each process coordinates GPU reservations with the other workers. Your requests still go straight to the app.

<picture>
  <source media="(max-width: 600px)" srcset="docs/media/architecture-compact.svg">
  <img src="docs/media/architecture.svg" alt="Automatic sharing in llama.cpp, Basalt and ComfyUI. Each worker checks priority and memory, uses the Windows mapping or Linux checkpoint adapter, then confirms the driver state before resuming. Lean generates decision tables at build time. The Rust controller reports live status.">
</picture>

[Trace a CUDA call through the source](docs/execution.md#automatic-sharing-in-the-source) · [What Lean verifies](docs/verification.md#what-lean-verifies) · [Automatic sharing and explicit sessions](docs/controller-refactor.md#automatic-sharing-inside-a-windows-process)

- **Oversubscribe VRAM at the CUDA layer.** VRAMShift intercepts supported calls and schedules GPU work by priority. Apps keep their own APIs, model formats and optimizations. Your agent keeps using the same tools. [How it compares](docs/choosing.md)
- **Keep room for an interactive request.** The [opt-in v1 Windows scheduler](docs/experiments/62-pressure.md#before-and-during-a-request) checks for unfinished CUDA work on a background stream. It can briefly delay new submissions so there’s less work ahead of an incoming request.
- **Check capacity before allocation.** Some engines check free VRAM before loading a model component. The [Windows v1 worker](docs/automatic.md#windows-comfyui) handles that check and backs eligible private allocations across VRAM and RAM at the same CUDA address.
- **Move less data.** Compatible processes can stay active together. Under pressure, the Windows worker can [keep part of a paused model in VRAM](docs/experiments/55-return-window.md#how-the-worker-makes-room) and reclaim it if another app needs space. Linux uses [driver checkpoints](docs/linux.md#automatic-sharing).
- **Resume the same job.** The worker waits for a safe boundary before switching. On Windows a busy, high-priority process can get up to two extra seconds based on its measured restore time. [Lean proofs](docs/verification.md#partial-parking-on-windows) cover memory and scheduling bounds. [Hardware tests](docs/qualification.md) check outputs and process continuity.

[Desktop guide](tray/README.md) · [Engineering notes](docs/optimizer.md) · [Agent skills](docs/agents.md) · [Full documentation](docs/README.md)

## Evaluate or contribute

[Run the checks](docs/verification.md#run-the-checks) · [Report hardware results](https://github.com/Syraxius/vramshift-unified-memory/issues/new?template=hardware.yml) · [Apache 2.0](LICENSE) · [Changelog](CHANGELOG.md) · [Contributing](CONTRIBUTING.md) · [Security](SECURITY.md) · [Authors and citation](AUTHORS.md)
