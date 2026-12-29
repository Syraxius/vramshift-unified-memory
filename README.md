<h1 align="center"><img src="desktop/public/mark.svg" width="40" height="40" align="absmiddle" alt=""> VRAMShift Unified&nbsp;Memory</h1>

<p align="center"><strong>Keep your local AI apps running, even when their models won’t fit in VRAM together.</strong></p>

<p align="center">
  <a href="https://github.com/Syraxius/vramshift-unified-memory/releases/tag/v1.0.0-alpha.2"><img src="https://img.shields.io/badge/v1.0.0--alpha.2-087f70" alt="Download v1.0.0-alpha.2"></a>
  <a href="https://github.com/Syraxius/vramshift-unified-memory/actions/workflows/check.yml?query=branch%3Amain"><img src="https://img.shields.io/github/actions/workflow/status/Syraxius/vramshift-unified-memory/check.yml?branch=main&amp;label=tests" alt="Builds and tests"></a>
  <a href="runtime/"><img src="https://img.shields.io/badge/Rust-b94728?logo=rust&amp;logoColor=white" alt="Rust controller"></a>
  <a href="docs/verification.md#what-lean-verifies"><img src="https://img.shields.io/badge/Lean_proofs-405db8" alt="Policy proofs in Lean 4"></a>
</p>

[Install VRAMShift once](#quick-start) on Windows or Linux, then launch [llama.cpp, Basalt, ComfyUI and other supported apps](#will-it-work-on-my-gpu) as usual. **VRAMShift works at the CUDA layer**, moving data between VRAM and system RAM so your apps can share one NVIDIA GPU. No code changes, API proxy or custom launcher required.

- **Keep two LLMs running on an [8 GB laptop GPU](#how-much-can-stay-open).** Basalt and llama.cpp served models totaling **36.9 GB on disk**. With full GPU offload, llama.cpp started **on all three attempts** with automatic sharing. All three attempts without it ran out of VRAM.
- **Get an answer while ComfyUI renders.** In [short video tests](#can-my-llm-reply-mid-render), opt-in scheduling cut the median wait for a complete reply by **51% on Linux** and **47% on Windows**.

**[Agent setup](#setup-with-an-agent)** · **[Windows&nbsp;.exe](https://github.com/Syraxius/vramshift-unified-memory/releases/download/v1.0.0-alpha.2/VRAMShift-Setup-x64.exe)** · **[Linux&nbsp;.deb](https://github.com/Syraxius/vramshift-unified-memory/releases/download/v1.0.0-alpha.2/vramshift-linux-amd64.deb)** · [Benchmarks](#benchmarks)

## One prompt, from image to video

> Generate a hot air balloon over a lake. Check the image, then turn it into a video.

You can keep your agent’s **local LLM** running to orchestrate the whole workflow. It can direct a **local image model**, review the result and pass it to a **local video model**. Ask a question halfway through the render and your agent can still respond. VRAMShift handles the memory handoffs.

[![Play the 54-second walkthrough. ComfyUI pauses at 53% while llama.cpp answers, then resumes on the same GPU.](docs/media/walkthrough.gif)](docs/media/walkthrough.gif?raw=true)

At **53%**, the agent answers a question and ComfyUI resumes the same video job. This [54-second animation](docs/media/walkthrough.mp4) simplifies scheduling by showing one model at a time. Compatible apps can also run together. [Still image](docs/media/walkthrough.png)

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

You can [try VRAMShift for one session](docs/automatic.md#test-your-own-apps-for-one-session) with the portable kit. For automatic sharing at sign-in, use the installer.

1. **Verify your download.** Choose [Windows Setup](https://github.com/Syraxius/vramshift-unified-memory/releases/download/v1.0.0-alpha.2/VRAMShift-Setup-x64.exe), the [Debian, Ubuntu or Mint installer](https://github.com/Syraxius/vramshift-unified-memory/releases/download/v1.0.0-alpha.2/vramshift-linux-amd64.deb) or a [portable kit](https://github.com/Syraxius/vramshift-unified-memory/releases/tag/v1.0.0-alpha.2). Check the [GitHub attestation](docs/install.md#verify-a-release-download) before opening it. Windows packages are unsigned.
2. **Check your GPU when it’s idle.** Windows Setup opens VRAMShift. On Linux, open it from Applications. After the check passes, **Automatic GPU sharing** turns on for your account unless you previously switched it off.
3. **Reopen your apps once.** On Windows, quit and reopen any editor or terminal you launch apps from. On Linux, sign out and back in. Restart your CUDA apps. You can now launch them as usual, even with the tray closed.

### Verify it with your own apps

Send a request to each app. Look for both in **Applications** or run [`vramshiftctl auto status`](docs/cli.md#find-the-command). When two apps take turns, their GPU turn counts rise and their process IDs stay the same.

To [see it in action](docs/automatic.md#verify-your-apps), ask your LLM a question during a render. Check that it replies before the video finishes and that ComfyUI completes the same job.

In **Applications**, you can [give your LLM priority](docs/automatic.md#prioritize-an-interactive-app), [exclude an app or turn VRAMShift off](docs/automatic.md#disable-or-exclude-an-app). Changes take effect the next time you launch the app.

[Troubleshooting](docs/troubleshooting.md) · [Upgrade and rollback](docs/v1.md#upgrade-a-single-account) · [Agent commands](docs/cli.md)

## Will it work on my GPU?

**Does the second app fail with `CUDA out of memory`?** If each app runs on its own and you have enough free system RAM, VRAMShift can move data out of VRAM so both apps can stay open and take turns.

**Is one model bigger than your VRAM?** VRAMShift works alongside [engines that stream weights between RAM and VRAM](docs/oversize.md). On Windows, VRAMShift can also [move eligible buffers into system RAM](docs/automatic.md#windows-comfyui) where the GPU can read them directly. On Linux, apps that use [CUDA Unified Memory](docs/linux.md#cuda-unified-memory-for-llamacpp) can let the driver move pages on demand.

- **[Windows x64](docs/install.md#windows)** needs one visible NVIDIA GPU for automatic swapping and WebView2 for the desktop app. It supports [ComfyUI’s default CUDA allocator](docs/automatic.md#windows-comfyui).
- **[Native Linux x64](docs/linux.md#automatic-sharing)** needs NVIDIA driver support for saving and restoring a running CUDA process. [Check your driver’s support](docs/automatic.md#install-once) during setup.
- **Your existing stack** keeps its quantization, batching and CPU offload settings. [Codex, Claude Code, Hermes and chat clients](docs/agents.md#which-apps-should-i-launch) connect to your usual servers. You can keep using the same agent to write code, generate images, animate a scene or add a voiceover.

Some apps need to keep their data in VRAM until they close. [Tested configurations](docs/qualification.md) · [Compatibility data](compatibility.json) · [Experimental GPU groups](docs/gpu-groups.md) · [Known limits](docs/release.md#known-failure-boundaries)

## Benchmarks

[**v1.0.0-alpha.2**](docs/experiments/65-release.md) · [Raw measurements](evidence/alpha2/) · [Check the results without a GPU](evidence/alpha2/README.md#replay-the-checks)

### How much can stay open?

**Two LLMs on an 8 GB RTX&nbsp;4070 Laptop GPU.** On Linux, Basalt streamed Qwen4 35B weights from RAM and SSD. We then launched Qwen3 4B in llama.cpp with full GPU offload. The [two model files totaled 36.9 GB on disk](docs/linux.md#native-basalt-pilot).

| Mode | Second server ready | Result |
| --- | ---: | --- |
| Without VRAMShift | 0 of 3 | CUDA ran out of memory |
| Automatic sharing | **3 of 3** | **21 replies** across both servers |

VRAMShift switched GPU access between the two servers without restarting either one. Across nine returns to Basalt, the median wait for its short greeting was **2.66&nbsp;s**, including the switch. A separate direct launch also worked when llama.cpp could [choose its own offload settings](docs/experiments/65-release.md#two-live-model-servers).

### Can my LLM reply mid-render?

**All eight replies arrived before the video finished.** We asked a question during each nine-frame Wan render in ComfyUI. With [opt-in pacing](docs/experiments/65-release.md#which-setting-should-i-use), the wait for the **complete 128-token reply** was shorter in every pair. Each reply and decoded frame matched its control.

<p>
<picture>
  <source media="(max-width: 600px)" srcset="docs/media/alpha2-replies-compact.svg">
  <img src="docs/media/alpha2-replies.svg" alt="Median reply time during video generation without VRAMShift and with opt-in pacing. On Linux the wait fell from 3.511 to 1.735 seconds. On Windows it fell from 13.16 to 6.96 seconds.">
</picture>
</p>

From submission to completion, the four videos took **5% less time in total on Windows** and **0.1% longer on Linux**. Pacing prioritizes the LLM while the driver manages memory. If the apps need to take turns to fit, use default automatic sharing.

[Windows results](docs/experiments/65-release.md#windows-on-24-gb) · [Linux results](docs/experiments/65-release.md#linux-on-8-gb) · [32K context](docs/experiments/65-release.md#large-context) · [33-frame 480p test and output differences](docs/experiments/65-release.md#the-33-frame-video)

### How long until both LLMs finish?

We sent simultaneous requests to two warm llama.cpp servers on a Windows RTX 4090. Each generated 128 tokens with Qwen3 4B. We timed the pair until **both answers were complete**.

| Mode | Runs | Median time for both answers |
| --- | ---: | ---: |
| Without VRAMShift | 4 | 1.52 s |
| Automatic sharing | 2 | 1.80 s |
| [Managed reservations](docs/experiments/65-release.md#which-setting-should-i-use) (opt-in) | 4 | **1.10 s** |

With managed reservations, the servers took turns and finished **28% sooner** than without VRAMShift. Without VRAMShift, both streams started within 48 ms and the servers took less time to prepare. [See startup times and output checks](docs/experiments/65-release.md#warm-llm-servers)

[Test your own stack](docs/test-your-stack.md) · [Earlier comparison with llama-swap and manual unloading](docs/benchmarks.md#three-replies-and-one-image) · [All benchmarks](docs/benchmarks.md)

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
