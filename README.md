<h1 align="center"><img src="desktop/public/mark.svg" width="40" height="40" align="absmiddle" alt=""> VRAMShift Unified&nbsp;Memory</h1>

<p align="center"><strong>Keep your local AI apps running, even when their models won’t fit in VRAM together.</strong></p>

<p align="center">
  <a href="https://github.com/Syraxius/vramshift-unified-memory/releases/tag/v1.0.0-alpha.2"><img src="https://img.shields.io/badge/v1.0.0--alpha.2-087f70" alt="Download v1.0.0-alpha.2"></a>
  <a href="https://github.com/Syraxius/vramshift-unified-memory/actions/workflows/check.yml?query=branch%3Amain"><img src="https://img.shields.io/github/actions/workflow/status/Syraxius/vramshift-unified-memory/check.yml?branch=main&amp;label=tests" alt="Builds and tests"></a>
  <a href="runtime/"><img src="https://img.shields.io/badge/Rust-b94728?logo=rust&amp;logoColor=white" alt="Rust controller"></a>
  <a href="docs/verification.md#what-lean-verifies"><img src="https://img.shields.io/badge/Lean_proofs-405db8" alt="Policy proofs in Lean 4"></a>
</p>

**VRAMShift works at the CUDA layer** to share one NVIDIA GPU across your apps. It moves data between VRAM and system RAM so you can keep your local LLM online while ComfyUI renders.

[Install once](#quick-start) on Windows or Linux, then start [llama.cpp, Basalt, ComfyUI and other supported apps](#will-it-work-on-my-gpu) as usual. No code changes, API proxy or custom launcher required.

- **Run more models on the GPU you own.** We kept [Qwen4 35B and Qwen3 4B](#two-llms-on-an-8-gb-laptop-gpu) online together on a laptop with an **8&nbsp;GB RTX&nbsp;4070**. The model files totaled **36.9&nbsp;GB on disk**.
- **Keep your agent responsive.** During [short ComfyUI video renders](#faster-replies-during-video-generation), opt-in scheduling cut median reply time by **51% on Linux** and **47% on Windows**.
- **Finish independent jobs sooner.** On one RTX 4090, [running ComfyUI and llama.cpp together](#images-and-replies-in-parallel) took **22.5% less time** than running the same jobs in sequence.

**[Agent setup](#setup-with-an-agent)** · **[Windows&nbsp;.exe](https://github.com/Syraxius/vramshift-unified-memory/releases/download/v1.0.0-alpha.2/VRAMShift-Setup-x64.exe)** · **[Linux&nbsp;.deb](https://github.com/Syraxius/vramshift-unified-memory/releases/download/v1.0.0-alpha.2/vramshift-linux-amd64.deb)** · [Benchmarks](#benchmarks)

## One prompt, from image to video

> Generate a hot air balloon over a lake. Check the image, then turn it into a video.

Your agent’s **local LLM** stays online to orchestrate the whole workflow. It directs a **local image model**, reviews the still and passes it to a **local video model**. While the video renders, you can plan the next shot with the same agent. No manual model swaps.

[![Play the 54-second walkthrough. ComfyUI pauses at 53% while llama.cpp answers, then resumes on the same GPU.](docs/media/walkthrough.gif)](docs/media/walkthrough.gif?raw=true)

At **53%**, the LLM answers a question and ComfyUI resumes the same render. This [54-second animation](docs/media/walkthrough.mp4) simplifies scheduling by showing one model at a time. Compatible workloads can also run together. [Still image](docs/media/walkthrough.png)

**[Watch it happen in an uncut Codex session](https://raw.githubusercontent.com/Syraxius/vramshift-unified-memory/main/docs/media/agent-session.mp4).** Skip to 0:56 to see Muse Glimmer 30B answer in five seconds, then watch [the same Wan render continue](docs/local-agent.md#watch-a-real-codex-session).

## Quick start

**Free and open source.** VRAMShift installs its own files and leaves your NVIDIA driver, AI apps and models untouched. To go back to your original setup, [switch it off](docs/automatic.md#disable-or-exclude-an-app) or [uninstall it](docs/install.md#remove-vramshift), then reopen your apps.

### Setup with an agent

Paste this into your coding agent to install VRAMShift on your machine.

~~~text
Install github.com/Syraxius/vramshift-unified-memory (latest tag) via skills/vramshift-setup/SKILL.md
~~~

Your agent uses the [setup skill](skills/vramshift-setup/SKILL.md) to verify the download, install VRAMShift and check your GPU when it’s idle. No model downloads, plugins or per-app setup required. [Linux setup over SSH](docs/linux.md#ssh-and-boot-services)

### Install it yourself

1. **Download** [Windows Setup](https://github.com/Syraxius/vramshift-unified-memory/releases/download/v1.0.0-alpha.2/VRAMShift-Setup-x64.exe) or the [Debian, Ubuntu or Mint installer](https://github.com/Syraxius/vramshift-unified-memory/releases/download/v1.0.0-alpha.2/vramshift-linux-amd64.deb). [Verify the GitHub attestation](docs/install.md#verify-a-release-download) before opening it. Windows packages are unsigned.
2. **Open VRAMShift with the GPU idle.** After the check passes, **Automatic GPU sharing** turns on for your account unless you previously switched it off.
3. **Relaunch your apps.** On Windows, reopen the terminals or editors you launch them from. On Linux, [refresh your environment](docs/linux.md#automatic-sharing) first. Sharing works even with the tray closed.

### See it working

[Ask your LLM a question during a render](docs/automatic.md#verify-your-apps). Open **Applications** or run [`vramshiftctl auto status`](docs/cli.md#find-the-command). When apps take turns on the GPU, their turn counts rise and their process IDs stay the same.

From **Applications**, you can [give your LLM priority](docs/automatic.md#prioritize-an-interactive-app) or [exclude an app](docs/automatic.md#disable-or-exclude-an-app). Changes apply the next time you launch the app.

[Troubleshooting](docs/troubleshooting.md) · [Upgrade and rollback](docs/v1.md#upgrade-a-single-account) · [Agent commands](docs/cli.md)

## Will it work on my GPU?

If **each app fits on its own** but opening the second triggers `CUDA out of memory`, VRAMShift can let them take turns using free system RAM to hold the waiting app’s data.

If **one model exceeds your VRAM**, keep your engine’s [weight streaming and CPU offload](docs/oversize.md). On Windows, VRAMShift can also [move eligible buffers to GPU-accessible RAM](docs/automatic.md#windows-comfyui). On Linux, apps using [CUDA Unified Memory](docs/linux.md#cuda-unified-memory-for-llamacpp) can let the driver move pages on demand.

| Platform | What you need for automatic sharing |
| --- | --- |
| [Windows x64](docs/install.md#windows) | One visible NVIDIA GPU for swapping and WebView2 for the desktop app |
| [Native Linux x64](docs/linux.md#automatic-sharing) | An NVIDIA driver that supports saving and restoring CUDA processes. [Check support during setup](docs/automatic.md#install-once) |

[Codex, Claude Code, Hermes and chat clients](docs/agents.md#which-apps-should-i-launch) keep their existing connections. VRAMShift manages the CUDA workers behind them.

[Tested apps and hardware](docs/qualification.md) · [Compatibility JSON](compatibility.json) · [Experimental multi-GPU support](docs/gpu-groups.md) · [Known limits](docs/release.md#known-failure-boundaries)

## Benchmarks

[**v1.0.0-alpha.2**](docs/experiments/65-release.md) · [Raw measurements](evidence/alpha2/) · [Verify the numbers without a GPU](evidence/alpha2/README.md#replay-the-checks)

### Two LLMs on an 8 GB laptop GPU

On Linux, Basalt streamed Qwen4 35B weights from RAM and SSD as usual. When we asked Qwen3 4B a question, VRAMShift handed the GPU to llama.cpp, then back to Basalt. **Both servers kept answering without a restart.**

We kept full GPU offload enabled in llama.cpp, a setting that ran out of VRAM without automatic sharing. [Compare with llama.cpp’s auto-fit](docs/experiments/65-release.md#two-live-model-servers)

### Faster replies during video generation

When both apps can run together, [opt-in pacing](docs/experiments/65-release.md#which-setting-should-i-use) gives the LLM priority while the renderer keeps working. We asked a question during each nine-frame Wan render. **Every 128-token answer arrived sooner than with direct execution**, and the replies and decoded frames matched their controls.

<p>
<picture>
  <source media="(max-width: 600px)" srcset="docs/media/alpha2-replies-compact.svg">
  <img src="docs/media/alpha2-replies.svg" alt="Median reply time during video generation without VRAMShift and with opt-in pacing. On Linux the wait fell from 3.511 to 1.735 seconds. On Windows it fell from 13.16 to 6.96 seconds.">
</picture>
</p>

Even with the LLM answering mid-render, total time for the four videos **fell 5% on Windows** and was nearly unchanged on Linux (+0.1%).

[Windows results](docs/experiments/65-release.md#windows-on-24-gb) · [Linux results](docs/experiments/65-release.md#linux-on-8-gb) · [32K context](docs/experiments/65-release.md#large-context) · [480p test and output differences](docs/experiments/65-release.md#the-33-frame-video)

### Images and replies in parallel

While ComfyUI renders one shot, your LLM can draft the next prompt. On a Windows RTX 4090, we paired eight Qwen Image 2.1 renders with eight independent Qwen3.5 35B requests. We timed each pair until we had **both the image and the full reply**.

With opt-in scheduling and both apps at equal priority, starting each pair together cut the total from **39.16 s to 30.33 s**. All eight pairs finished sooner, with identical pixels, text and token IDs. Direct Windows also benefited from overlap, going from 40.20 s to 32.03 s.

[Compare equal priority, LLM priority and managed reservations](docs/experiments/65-release.md#image-generation-and-an-independent-reply)

### Two simultaneous requests, both answers in 28% less time

We sent a request to each of two warm llama.cpp servers running Qwen3 4B on a Windows RTX 4090. With the servers decoding in parallel, the median wait for both 128-token answers was **1.52 seconds**.

VRAMShift’s **opt-in managed reservations** let the servers take turns. The first reply finished in about half a second. The median time for **both** dropped to **1.10 seconds**.

[Compare with default sharing](docs/experiments/65-release.md#warm-llm-servers) · [Choose settings for your workload](docs/experiments/65-release.md#which-setting-should-i-use) · [All benchmarks](docs/benchmarks.md)

## How VRAMShift shares GPU memory

Your framework keeps its own batching, quantization and CPU offload settings. VRAMShift coordinates memory and priority **across frameworks**. A [per-user CUDA setting](docs/automatic.md#what-changes) loads a worker inside each supported process to intercept CUDA calls. Your NVIDIA driver stays in place.

<p>
<picture>
  <source media="(max-width: 600px)" srcset="docs/media/architecture-compact.svg">
  <img src="docs/media/architecture.svg" alt="Automatic sharing in llama.cpp, Basalt and ComfyUI. Each worker checks priority and memory, uses the Windows mapping or Linux checkpoint adapter, then confirms the driver state before resuming. Lean generates decision tables at build time. The Rust controller reports live status.">
</picture>
</p>

- **Preserve memory addresses.** On Windows, the worker can [move eligible buffers to RAM](docs/experiments/56-execution.md) without changing the CUDA pointers the app already holds.
- **Resume the same job.** Workers [wait for a safe pause](docs/execution.md#automatic-sharing-in-the-source) and confirm the driver state before the app continues.
- **Verify scheduling decisions.** [Lean 4 proofs](docs/verification.md#what-lean-verifies) cover the scheduling and memory rules. [Tests compare native decisions with Lean](docs/verification.md#run-the-checks) across 1,080 Windows and 80 Linux handoff cases.

## Evaluate or contribute

[Set up with an agent](#setup-with-an-agent) · [Test your own stack](docs/test-your-stack.md) · [Report hardware results](https://github.com/Syraxius/vramshift-unified-memory/issues/new?template=hardware.yml)

[Documentation](docs/README.md) · [Agent skills](docs/agents.md) · [Build from source](docs/alpha.md#reproduce-the-desktop) · [Run the checks](docs/verification.md#run-the-checks)

[Apache 2.0](LICENSE) · [Changelog](CHANGELOG.md) · [Contributing](CONTRIBUTING.md) · [Security](SECURITY.md) · [Authors and citation](AUTHORS.md)
