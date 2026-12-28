<h1 align="center"><img src="desktop/public/mark.svg" width="40" height="40" align="absmiddle" alt=""> VRAMShift Unified&nbsp;Memory</h1>

<p align="center"><strong>Keep your local AI apps running, even when their models won’t fit in VRAM together.</strong></p>

<p align="center">
  <a href="https://github.com/Syraxius/vramshift-unified-memory/releases/tag/v1.0.0-alpha.2"><img src="https://img.shields.io/badge/v1.0.0--alpha.2-087f70" alt="Download v1.0.0-alpha.2"></a>
  <a href="https://github.com/Syraxius/vramshift-unified-memory/actions/workflows/check.yml?query=branch%3Amain"><img src="https://img.shields.io/github/actions/workflow/status/Syraxius/vramshift-unified-memory/check.yml?branch=main&amp;label=tests" alt="Builds and tests"></a>
  <a href="runtime/"><img src="https://img.shields.io/badge/Rust-b94728?logo=rust&amp;logoColor=white" alt="Rust controller"></a>
  <a href="docs/verification.md#what-lean-verifies"><img src="https://img.shields.io/badge/Lean_proofs-405db8" alt="Policy proofs in Lean 4"></a>
</p>

**VRAMShift works at the CUDA layer, so your apps and workflows stay the same.** [Install it once](#quick-start) on Windows or Linux, then launch [llama.cpp, Basalt, ComfyUI and other supported apps](#will-it-work-on-my-gpu) as usual. They share one NVIDIA GPU, and VRAMShift moves data between VRAM and system RAM automatically.

- **Fit more models.** [Two LLMs with **36.9 GB of model files**](#how-much-can-stay-open) shared one **8 GB RTX&nbsp;4070 Laptop GPU**. Basalt streamed weights from RAM and SSD. VRAMShift gave llama.cpp a turn, then restored Basalt in **1.24 s**.
- **Get faster replies mid-render.** With [opt-in scheduling on Windows](#can-the-reply-and-the-render-both-finish-sooner), Glimmer’s median 128-token reply fell from **10.15 s to 2.96 s**. All four videos finished sooner too.

**[Agent setup](#setup-with-an-agent)** · **[Windows&nbsp;.exe](https://github.com/Syraxius/vramshift-unified-memory/releases/download/v1.0.0-alpha.2/VRAMShift-Setup-x64.exe)** · **[Linux&nbsp;.deb](https://github.com/Syraxius/vramshift-unified-memory/releases/download/v1.0.0-alpha.2/vramshift-linux-amd64.deb)**

## Give your local agent the whole project

With a **local LLM** directing the work, your agent can write code, ask a **local image model** for artwork, pass the result to a **local video model** for animation and generate a voiceover with an audio model.

When VRAM runs short, VRAMShift handles the handoffs. Your agent stays available to review each result and decide what comes next. You don’t have to unload and reload models by hand.

> Generate a hot air balloon over a lake. Check the image, then turn it into a video.

[![Play the 54-second walkthrough. ComfyUI pauses at 53% while llama.cpp answers, then resumes on the same GPU.](docs/media/walkthrough.gif)](docs/media/walkthrough.gif?raw=true)

At **53%**, the agent answers a question and ComfyUI resumes the same video job. This [54-second animation](docs/media/walkthrough.mp4) simplifies scheduling by showing one model at a time. Compatible apps can also run together. [Still](docs/media/walkthrough.png)

**[Watch the uncut Codex session](https://raw.githubusercontent.com/Syraxius/vramshift-unified-memory/main/docs/media/agent-session.mp4).** Glimmer gets a question at 0:56 and answers five seconds later. The same Wan job advances to the next step at 1:05. [Check the job IDs and frame hashes](docs/local-agent.md#watch-a-real-codex-session)

## Quick start

Install VRAMShift in a new setup or add it to the one you use today. **No model downloads, plugins or per-app configuration required.**

### Setup with an agent

Paste this into your coding agent on the machine with your GPU.

~~~text
Install github.com/Syraxius/vramshift-unified-memory (latest tag) via skills/vramshift-setup/SKILL.md
~~~

Your agent uses the [setup skill](skills/vramshift-setup/SKILL.md) to verify the download, install VRAMShift and check your GPU when it’s idle. It tells you which apps to reopen. This also works [over SSH](docs/linux.md#ssh-and-boot-services).

### Install it yourself

You can [try VRAMShift for one session](docs/automatic.md#test-your-own-apps-for-one-session) with the portable kit. If you like it, install VRAMShift and turn on **Automatic GPU sharing** to use it every time you sign in.

1. **Verify your download.** Choose [Windows Setup](https://github.com/Syraxius/vramshift-unified-memory/releases/download/v1.0.0-alpha.2/VRAMShift-Setup-x64.exe), the [Debian, Ubuntu or Mint installer](https://github.com/Syraxius/vramshift-unified-memory/releases/download/v1.0.0-alpha.2/vramshift-linux-amd64.deb) or a [portable kit](https://github.com/Syraxius/vramshift-unified-memory/releases/tag/v1.0.0-alpha.2). Check the [GitHub attestation](docs/install.md#verify-a-release-download) before opening it. Windows packages are unsigned.
2. **Check your GPU when it’s idle.** Windows Setup opens VRAMShift. On Linux, open it from Applications. After the check passes, automatic sharing turns on unless you previously switched it off.
3. **Reopen your apps once.** On Windows, quit and reopen any editor or terminal you launch apps from. On Linux, sign out and back in. Restart your CUDA apps. You can now launch them as usual, even with the tray closed.

### Verify it with your own apps

Send a request to each app. Look for both in **Applications** or run [`vramshiftctl auto status`](docs/cli.md#find-the-command). When an app returns to the GPU, its turn count goes up and its process ID stays the same.

To [see it in action](docs/automatic.md#verify-your-apps), ask your LLM a question during a render. Check that it replies before the video finishes and that ComfyUI completes the same job.

In **Applications**, you can [give your LLM priority](docs/automatic.md#prioritize-an-interactive-app), [exclude an app or turn VRAMShift off](docs/automatic.md#disable-or-exclude-an-app). Changes take effect the next time you launch the app.

[Troubleshooting](docs/troubleshooting.md) · [Upgrade and rollback](docs/v1.md#upgrade-a-single-account) · [Agent commands](docs/cli.md)

## Will it work on my GPU?

**Does the second app fail with `CUDA out of memory`?** If each app runs on its own and you have enough free system RAM, VRAMShift can move data out of VRAM so both apps can stay open and take turns.

**Is one model bigger than your VRAM?** VRAMShift works alongside [engines that stream weights between RAM and VRAM](docs/oversize.md). On Windows, VRAMShift can also [move eligible buffers into system RAM](docs/automatic.md#windows-comfyui) where the GPU can read them directly. On Linux, apps that use [CUDA Unified Memory](docs/linux.md#cuda-unified-memory-for-llamacpp) can let the driver move pages on demand.

- **[Windows x64](docs/install.md#windows)** needs one visible NVIDIA GPU for automatic swapping and WebView2 for the desktop app. It supports [ComfyUI’s default CUDA allocator](docs/automatic.md#windows-comfyui).
- **[Native Linux x64](docs/linux.md#automatic-sharing)** needs NVIDIA driver support for saving and restoring a running CUDA process. [Check your driver’s support](docs/automatic.md#install-once) during setup.
- **Your existing stack** keeps its quantization, batching and CPU offload settings. [Codex, Claude Code, Hermes and chat clients](docs/agents.md#which-apps-should-i-launch) connect to your usual servers. No API proxy or custom launcher is required.

Some apps need to keep their data in VRAM until they close. [Tested configurations](docs/qualification.md) · [Compatibility data](compatibility.json) · [Experimental GPU groups](docs/gpu-groups.md) · [Known limits](docs/release.md#known-failure-boundaries)

## Benchmarks

### How much can stay open?

**Two LLMs on an 8 GB RTX&nbsp;4070 Laptop GPU.** In a [Linux test](docs/linux.md#native-basalt-pilot), Basalt ran Qwen4 35B and llama.cpp ran Qwen3 4B. Their files totaled **36.9 GB on disk**. Basalt split the larger model across VRAM, RAM and SSD. VRAMShift paused Basalt while llama.cpp answered, then restored it in **1.24 s**. Basalt repeated its original answer without a restart.

**An LLM and a video model on the same laptop.** Qwen3 4B answered while ComfyUI rendered a Wan 2.1 video. Their model files totaled [12.3 GB on disk](docs/experiments/64-linux-recall.md#what-changes-if-i-use-the-default-settings). In a [separate test with four parallel chats](docs/experiments/52-agent-render.md), ComfyUI ran out of memory on all three attempts without VRAMShift. **Both runs with automatic sharing finished.** All eight replies and 36 decoded frames matched their references.

**Glimmer 30B and Wan 14B on a 24 GB RTX&nbsp;4090.** Together they used **34.2 GiB** across VRAM and system RAM. VRAMShift moved Wan’s 18.3 GiB to RAM and brought Glimmer’s 15.9 GiB back to the GPU for a code review. ComfyUI resumed the same 480p video. **All 33 frames matched** the uninterrupted VRAMShift run. [Windows alpha.5 memory readings](docs/experiments/54-alpha5.md#the-full-wan-workflow)

![Wan used 18.3 GiB in VRAM while Glimmer held 15.9 GiB in RAM. They traded places for the reply, then switched back for the rest of the video.](docs/media/alpha5-memory.svg)

**Two llama.cpp servers, no restarts.** In [v1 preview tests](evidence/v1/), each Qwen3 4B server reserved [96K context on Windows](evidence/v1/windows-installed.json) or [24K on Linux](evidence/v1/linux-pair.json). Each took three GPU turns. All six replies on each machine matched a direct launch.

### Can the reply and the render both finish sooner?

When both apps can run together, VRAMShift can pace the renderer’s CUDA calls to give the LLM priority. These tests compare **opt-in scheduling** with running the same apps directly. The driver handled memory placement in both modes.

**Windows · RTX 4090.** We asked Glimmer one coding question per video, at step 3, 6, 9 or 12 of a 24-step Wan render. **The first token, full reply and video all arrived sooner with VRAMShift in every pair.**

<p>
<picture>
  <source media="(max-width: 600px)" srcset="docs/media/glimmer-wan-compact.svg">
  <img src="docs/media/glimmer-wan.svg" alt="Windows RTX 4090, direct versus opt-in VRAMShift. Median first token 842 ms versus 122 ms. Median 128-token reply 10.15 s versus 2.96 s. Four videos combined 97.30 s versus 84.71 s.">
</picture>
</p>

The median first token arrived in **122 ms**, down from **842 ms**. Including the time spent answering, the four nine-frame videos took **12.9% less time in total**. Every reply and decoded frame matched its reference. [Paired timings](docs/experiments/62-pressure.md) · [Raw results](evidence/residency/windows-pressure.json)

**Linux · RTX 4070 Laptop.** With [opt-in scheduling in the source build](docs/linux.md#linux-scheduling-options), Qwen3 4B answered at 2K context while Wan 2.1 1.3B rendered. The median 128-token reply fell from **3.53 s to 1.73 s**. The four videos took **47.09 s** combined, down from **50.62 s** without VRAMShift. [Linux results](docs/experiments/63-linux-scheduling.md) · [32K context and selective prefetch](docs/experiments/64-linux-recall.md)

### How does sharing compare with unloading models?

We split a ComfyUI image workflow into four stages. Each stage after the first waited for a short LLM reply. This [pre-v1 Windows comparison](docs/benchmarks.md#three-replies-and-one-image) timed the entire workflow after warm-up on an RTX 4090, including reloads. All methods produced the same replies and decoded image.

| One image and three replies | Runs | Mean time |
| --- | ---: | ---: |
| VRAMShift · Performance | 4 | **29.18 s** |
| VRAMShift · Conservative | 2 | 41.02 s |
| llama.cpp sleep + ComfyUI unload | 2 | 73.53 s |
| llama-swap v285 | 2 | 88.70 s |

In a separate [Qwen Image test on the alpha.6 source build](docs/experiments/55-return-window.md#alpha6-source-build), Glimmer began a code review from a 7,223-token prompt. Across two pairs, the image and first 128 tokens were ready **30% sooner** with VRAMShift, in 24.74 s instead of 35.49 s.

[Two renders and an LLM](docs/experiments/24-three-performance.md) · [Basalt vision under memory pressure](docs/experiments/56-execution.md) · [When everything fits](docs/experiments/57-residency.md) · [All benchmarks](docs/benchmarks.md)

## How VRAMShift shares GPU memory

Your framework decides how to run its model. VRAMShift coordinates memory and priority **across frameworks** so they can oversubscribe VRAM without manual model swaps. A [per-user CUDA setting](docs/automatic.md#what-changes) loads a worker inside each supported process to intercept CUDA calls. Your NVIDIA driver stays in place.

<p>
<picture>
  <source media="(max-width: 600px)" srcset="docs/media/architecture-compact.svg">
  <img src="docs/media/architecture.svg" alt="Automatic sharing in llama.cpp, Basalt and ComfyUI. Each worker checks priority and memory, uses the Windows mapping or Linux checkpoint adapter, then confirms the driver state before resuming. Lean generates decision tables at build time. The Rust controller reports live status.">
</picture>
</p>

- **Make room before allocation.** On Windows, the worker can [move eligible buffers to RAM](docs/experiments/56-execution.md) at the same CUDA address, even when an engine checks free memory before asking for more.
- **Preserve work in progress.** Workers [wait for a safe pause](docs/execution.md#automatic-sharing-in-the-source) and confirm the driver state before resuming.
- **Check the decisions.** [Lean 4 proofs](docs/verification.md#what-lean-verifies) cover scheduling and memory rules. [Tests compare native decisions with Lean](docs/verification.md#run-the-checks) across 1,080 Windows and 80 Linux handoff cases.

In an [earlier 320-trial Windows study](docs/qualification.md#december-23-study), decoded pixels matched within all 80 comparison sets. To [check the archived results and v1 measurements](docs/optimizer.md) without a GPU, run `vramshift-lab evidence` from the repository root.

## Evaluate or contribute

[Set up with an agent](#setup-with-an-agent) · [Test your own stack](docs/test-your-stack.md) · [Report hardware results](https://github.com/Syraxius/vramshift-unified-memory/issues/new?template=hardware.yml)

[Documentation](docs/README.md) · [Agent skills](docs/agents.md) · [Build from source](docs/alpha.md#reproduce-the-desktop) · [Run the checks](docs/verification.md#run-the-checks)

[Apache 2.0](LICENSE) · [Changelog](CHANGELOG.md) · [Contributing](CONTRIBUTING.md) · [Security](SECURITY.md) · [Authors and citation](AUTHORS.md)
