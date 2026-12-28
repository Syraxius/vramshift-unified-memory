# Changes

## [1.0.0-alpha.2](https://github.com/Syraxius/vramshift-unified-memory/releases/tag/v1.0.0-alpha.2) · Linux scheduling and prefetch

- Windows and Linux now share the CUDA submission scheduler. Ordinary Linux sharing still uses driver checkpoints. [Opt-in Linux settings](docs/linux.md#linux-scheduling-options) let two workloads keep their allocations when they fit or pace a renderer when the driver manages memory.
- A high-priority Linux app that already uses CUDA Unified Memory can [request selective prefetch](docs/experiments/64-linux-recall.md) when it returns to the GPU. The controller reports requested bytes, calls and skips separately from checkpoint turns.
- Added [Lean proofs](VRAMShift/Recall.lean), native tests and [replayable measurements](docs/experiments/63-linux-scheduling.md) for the Linux changes. The [setup skill](skills/vramshift-setup/SKILL.md) handles release selection and verification.

## [1.0.0-alpha.1](https://github.com/Syraxius/vramshift-unified-memory/releases/tag/v1.0.0-alpha.1) · Automatic sharing and recovery

Versioned CLI, catalog and package contracts. Manual catalog import and rollback. Instance-aware automatic status. Bounded policy requests and separate Windows and Linux transfer adapters. Lean-checked Linux checkpoint table. Rust discovery, packaging, simulations and workload checks. See the [upgrade guide](docs/v1.md) for host adapters and retired tools.

- Windows users get one Start menu shortcut and an entry in Installed apps. Upgrade only after the active CUDA workers finish. See [installation and rollback](docs/install.md).
- [Adaptive reservations](docs/experiments/57-residency.md) and [Windows submission pacing](docs/experiments/62-pressure.md) are opt-in experiments. The Windows timing study leaves memory management to the driver. Diagnostics report background waits separately from priority waits.
- The [controller](docs/controller-refactor.md) now reports waits separately from the last memory recovery. Windows publishes active and parked states after the corresponding gate and lease changes. Explicit sessions isolate device work by GPU group and keep reservations while completion is uncertain.

- The automatic workers now share [admission, memory queries and handoff decisions](docs/execution.md). Windows can back a single eligible CUDA allocation across GPU and host memory. It can also move private mappings of the active process when a vision engine checks available VRAM before allocating. [Windows results and replay](docs/experiments/56-execution.md)
- Windows status checks distinguish a reused process ID from the original CUDA worker. A new process can register even if a stale status file still exists.

- On Windows, supported [ComfyUI allocations](docs/automatic.md#windows-comfyui) can move to RAM with the default async allocator. The worker waits for stream completion before reusing memory and preserves the addresses of eligible private mappings.
- On Windows and Linux, an unsupported CUDA operation can return a running process to driver control without blocking the automatic queue until exit. An uncertain restore keeps the GPU turn.
- On Windows, [`auto status`](docs/troubleshooting.md#after-a-windows-upgrade) reports whether the current launcher inherited the active worker path.

## [0.1.0-alpha.6](https://github.com/Syraxius/vramshift-unified-memory/releases/tag/v0.1.0-alpha.6) · faster Windows handoffs

- Windows automatic sharing keeps part of a paused workload in VRAM when the next one has room. A growing workload or another arrival can reclaim that space. Bounded host buffers speed up transfers and retire after idle time.
- A busy, high-priority process can use up to two extra seconds based on its measured restore time. [Compare Glimmer and Qwen during ComfyUI renders](docs/experiments/55-return-window.md#alpha6-source-build).
- Added [Lean proofs](VRAMShift/ReturnWindow.lean) for reservation bounds and a GPU test for growth, recall and idle cleanup. The Windows smoke test now follows the actual CUDA worker when run from a virtual environment.
- Linux retains its current live switching policy. [Upgrade instructions](docs/install.md#automatic-sharing)

## [0.1.0-alpha.5](https://github.com/Syraxius/vramshift-unified-memory/releases/tag/v0.1.0-alpha.5) · automatic CUDA sharing

- Launch supported CUDA apps from their own shortcuts or terminals. The desktop shows live processes, priority rules and exclusions. No saved app list is required.
- Windows Setup opens the desktop after interactive installation. The first successful GPU check enables sharing by default. A saved Off choice survives restarts. Agents can use `vramshiftctl auto setup` and `auto status`.
- Added native Linux process switching, optional Bash SSH and systemd support, and [early admission of compatible CUDA pairs](docs/experiments/50-arrival.md).
- Deferred Windows host snapshots until demand, skipped zero regions and verified restores. Added [controls with a local LLM during video generation](docs/experiments/52-agent-render.md).
- The older catalog remains available from the CLI. [Review the upgrade steps](docs/install.md#automatic-sharing) before replacing an active installation.

## [0.1.0-alpha.4](https://github.com/Syraxius/vramshift-unified-memory/releases/tag/v0.1.0-alpha.4) · workload planning

- Plan a model split with `tune capacity` and reserve room for a second workload. Inspect local GGUF or safetensors headers without reading weights.
- Choose a CPU layout across L2 caches with `tune cpus`. Shared rows can apply that selection on Windows and Linux.
- Check two rounds of matching outputs, time to first token, time to both results and sampled VRAM before opting into a [measured pair launch](docs/cli.md#measured-concurrent-execution). The live headroom check remains in force.
- Added opt-in compact mappings and transfer improvements on Windows. Linux custom stream checkpoints can omit zero regions inside mixed tiles.
- Added [Lean proofs](docs/verification.md#what-lean-verifies), packaged controller checks and [replayable hardware measurements](docs/experiments/34-planning.md). Existing profiles keep their settings.

## [0.1.0-alpha.3](https://github.com/Syraxius/vramshift-unified-memory/releases/tag/v0.1.0-alpha.3) · scheduler recovery

- Added a guardian for each managed app. The scheduler can restart while the apps keep their processes and GPU assignments. All six readbacks matched in a [three-worker RTX 4090 test](evidence/windows-scheduler-recovery-4090.json) with two scheduler terminations.
- Kept the supervisor running through malformed commands and temporary status or reply failures. A command receipt lets the client recover a result without repeating the operation.
- Added one verified retry for eligible memory copies. An uncertain restore keeps the affected work from resuming.
- Added [recovery history](docs/recovery.md) to Activity and the JSON CLI. Agents can detect an unconfirmed job and explicitly resume a stopped, checkpoint-aware app with a verified file.
- Added [Lean proofs](VRAMShift/Recovery.lean) for command replay protection, scheduler replacement and restore admission, plus Windows and Linux fault tests.

## [0.1.0-alpha.2](https://github.com/Syraxius/vramshift-unified-memory/releases/tag/v0.1.0-alpha.2) · experimental prerelease

- Added automatic pairing for bounded Windows servers, a measured Linux peak setting and an explicit option to take turns.
- Blocked duplicate launches after supervisor loss while surviving workers exit. The tray and CLI report the recovery state.
- Added the Windows and Linux installers, GPU groups, Windows host memory and Linux Unified Memory options. See [hardware scope](README.md#will-it-work-on-my-gpu).
- Verified [opt-in Linux interruption](docs/linux.md#experimental-render-interruption) for llama.cpp and ComfyUI. Two Wan and two Qwen Image renders resumed after three replies each on an 8 GiB RTX 4070 Laptop.
- Added a [verified main build](docs/agents.md#check-a-package) option and per-job checkpoint timings in the Linux stack checker. Replay the results offline with `python3 tools/evaluate.py --os linux`.

## 0.1.0-alpha.1 · experimental preview

- Added [job events](docs/local-agent.md#wait-for-a-job-or-an-alarm) for agent hosts. The CLI waits on one ComfyUI prompt and returns completion, failure or a timeout.
- Published [320 Windows trials](docs/qualification.md#320-trials-on-one-rtx-4090) from the earlier development harness with per-order medians, pixel checks and an offline replay.
- Moved the packaged controller, GPU checks and Linux installer to [Rust](runtime). The optional Windows Basalt adapter uses the server’s own Python environment.
- Added `vramshiftctl` for [headless app management](docs/cli.md) on Windows and Linux, with revision checks for catalog changes and instance-specific stops.
- Organized the [documentation](docs/README.md), [benchmark results](docs/benchmarks.md) and [experiment reports](docs/experiments/README.md).
- Added the [animated walkthrough](docs/walkthrough.md), verified release downloads, and a draft-only staging tool.
- Renamed the Lean command to `vramshift-policy`. Older kits and captured comparisons retain their original file names.
- Renamed NVSwitchboard to VRAMShift and adopted [Apache 2.0](LICENSE). Existing catalog paths and worker protocol names stay compatible.
- Added [agent skills](docs/agents.md), a preview before adding applications, editable first-run templates and a shared first-run GPU check in Diagnostics and the CLI.
- Reproduced the 16K Wan pixel discrepancy. Added a larger test reserve for this graph and made full snapshot pinning opt-in for new Windows profiles.
- Built a shared Tauri desktop with per-row Start and Stop, editable settings for the next launch, status, recent handoffs and local diagnostics.
- Added a versioned catalog with one-time Windows XML import and a per-user Linux shortcut with rollback.
- Exercised Linux llama.cpp and ComfyUI in both orders. Linux waits for an idle boundary and requires a supported loopback server.
- Added a Lean check for request admission, browser automation, package inventories, cross-platform ZIP checks and an offline [alpha review](docs/alpha.md).
- [Standalone replays](docs/experiments/10-wan-pixels.md) reproduced the Windows 131K Wan mismatch by triggering ComfyUI batch changes under memory pressure. The original comparison remains failed.

## Earlier private development

- Added a Windows activity view with per-app memory, recent transfers, local test progress and a stop-after-trial action.
- Added parallel saves, optional bounded RAM pinning and a restartable scheduling controller. The supervisor retains the CUDA worker connections.
- Added matched-trial checkpoints, three-server validation, a Wan sampler diagnostic and isolated Basalt cache experiments.

- Tested native Linux on an RTX 4070 Laptop. Added a separate PyTorch process checkpoint experiment, per-grant resource samples and offline report validation.
- Added native Windows and Linux test packages, local hardware reports, a per-user Windows setup program and checksums.
- Separated GPU state and process status. Added an explicit standalone mode, tracked MiB budgets and local diagnostics.
- Added Lean budget checks and aging under sustained demand. The live supervisor can replay its policy after a policy process exit.
- Added restore-pressure rollback, additional CUDA stream guards, per-thread copy checks and isolated tray restart tests.
- Added portable workflow graphs, archived trace replay and a paired timing comparator. See [Experiment 08](docs/experiments/08-handoff-cost.md) for remaining gates.
