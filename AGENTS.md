# Working with VRAMShift Unified Memory

VRAMShift lets supported local AI apps share one or more NVIDIA GPUs. [GPU groups](docs/gpu-groups.md) are experimental and await physical multi-card validation. On Windows, selected CUDA workloads can pause mid-render. In v1, [native Linux automatic sharing](docs/linux.md#automatic-sharing) can interrupt compatible calls and restore both processes on demand. The alpha.4 catalog waits for idle by default. Its [opt-in Linux path](docs/linux.md#experimental-render-interruption) lets a higher-priority llama.cpp request interrupt ComfyUI on a tested RTX 4070 Laptop. The historical 0.1.0-alpha.1 candidate only switches at idle. After supervisor loss, check [recovery status](docs/cli.md#recover-after-an-unexpected-exit) before launching. Never retry a job automatically. Applications keep their normal clients. Check [compatibility.json](compatibility.json) for tested hardware, limitations and the evidence for each profile.

## Operate a user's installation

For a Windows per-user install, replacement or rollback, run Setup and [verify the Installed apps entry](skills/vramshift-setup/SKILL.md#verify-the-windows-uninstall-entry) against the active version. A Start menu shortcut alone does not confirm uninstall support.

| Request | Start here |
| --- | --- |
| Evaluate fit | [Comparison](docs/choosing.md), [release benchmarks](docs/experiments/65-release.md), [earlier results](docs/benchmarks.md) and `vramshift-lab evidence` from the checkout root. |
| Set up VRAMShift with local apps | [Setup skill](skills/vramshift-setup/SKILL.md) and [automatic sharing](tray/README.md#automatic-gpu-sharing). For an optional test, [identify the CUDA workers](skills/vramshift-discover/SKILL.md). Only [add saved profiles](skills/vramshift-add-app/SKILL.md) on request. |
| Have a local LLM use ComfyUI, inspect the image or continue to video | [Workflow skill](skills/vramshift-workflow/SKILL.md) and [single-GPU example](docs/local-agent.md). |
| Monitor automatically launched apps or manage exclusions | [Automatic sharing](tray/README.md#automatic-gpu-sharing) and [operations](skills/vramshift-operate/SKILL.md). Use `vramshiftctl auto status` to identify live PIDs and GPU turns. |
| Manage an explicitly saved launcher profile | [Operations skill](skills/vramshift-operate/SKILL.md) and [JSON CLI](docs/cli.md). No tray interaction is needed. |
| Compare engine settings or run three apps | In v1, [compare measured profiles](docs/cli.md#compare-measured-settings). Keep the original arguments, measure outputs and check the plan with fresh inputs. Use [lanes](docs/cli.md#keep-other-apps-running-during-a-handoff) only with measured active and parked bounds. |
| Decide whether two apps should run together | [Measured pair launch](docs/cli.md#measured-concurrent-execution). Confirm two local rounds with matching outputs, then check live owners and headroom. |
| Plan a shared launch | [Capacity and CPU planner](docs/cli.md#plan-a-shared-launch). Use measured bounds, physical cores and the user's CPU allowance. Confirm actual peaks after launch. |
| Tune a CPU-offloaded model | [CPU layout experiment](docs/oversize.md#tune-cpu-offload) and [paired controls](docs/experiments/32-inference-placement.md). Preview the CPU set first. Keep a larger GPU cache if it fits. Compare against the user's own launch on fresh inputs before changing a profile. |

For the [setup prompt](README.md#setup-with-an-agent), use a [verified build](docs/agents.md#check-a-package). For v1, [verify automatic sharing](docs/automatic.md) with `auto setup` from the final installation on an idle GPU. Check the receipt, `this_install`, `login` and `live_swapping`. Preserve existing Off choices. Setup needs no workload selection, rules or catalog. Only ask about workloads when a real app test is requested. For the older launcher, offer all ready apps, a subset or none. Honor an existing selection. Keep running jobs, unrelated settings and private files intact. Never install models or plugins just to show a handoff. Suggest a test that fits the selection, such as one local request with a single app or a handoff between two compatible apps. With no selection, report the hardware check and stop. If testing is requested, use the user's own selected apps and an approved workflow. Report what passed, what remains untested and how to roll back. Only report mid-render replies as verified after the separate interruption test passes.

For explicit saved CLI profiles only, run `.\vramshiftctl.exe status` on Windows or `./vramshiftctl status` on Linux. Parse `result` only on success. Use the current revision for writes and the observed instance ID for a stop. Prefer partial updates. Keep secrets and local settings private.

For automatic sharing, follow [the live acceptance test](docs/automatic.md#verify-your-apps). With two dedicated, running automatic workers and a trusted API graph, [preview the stack test](docs/test-your-stack.md) before submitting jobs. Keep the prompt ID if the outcome is uncertain. A preview or synthetic GPU check alone cannot establish compatibility.

For [Linux CUDA Unified Memory](docs/linux.md#cuda-unified-memory-for-llamacpp), keep the default unless measurements warrant a change. Check `managed_memory` and compare latency, throughput and output hashes.

For long workflows, [wait on the exact ComfyUI job](docs/local-agent.md#wait-for-a-job-or-an-alarm) with `vramshiftctl watch`. Return completion, failure or a time alarm to the agent. Keep job IDs across tool calls and never retry a generation just because the watcher timed out.

Use the user's existing programs and weights. Use dedicated temporary profiles for qualification. Keep them out of user profiles. Preserve unrelated processes, ports and saved entries. For tests, stop only disposable instances you created. Honor explicit requests to operate existing rows. Distinguish hardware checks, app readiness and verified handoffs.

## Develop the repository

For README or performance work, start with the [optimization research and evidence](docs/optimizer.md). Check the linked measurements and release status before describing an experimental result as a product capability.

Follow [CONTRIBUTING.md](CONTRIBUTING.md). Read [v1 migration](docs/v1.md) before using source builds. Run `./check.sh`, then `npm run build` and `npm test` in `desktop`. Follow the [release checklist](docs/release.md) for package changes.
