# Automatic GPU sharing on Windows and Linux

Start with your NVIDIA driver and the [verified alpha.6 installer or portable kit](install.md). No AI model or saved launch command is required. You can install VRAMShift before your first model or add it to an existing setup.

## Install once

Open the app on an idle GPU. The first check starts three small workers, runs five checks and verifies 72 MiB of data across multiple switches. A pass turns on **Applications → Automatic GPU sharing** unless you previously chose Off. No priority or memory settings are required. The tray can close.

For unattended setup, use the installed kit on the target OS as the user who runs the apps. An agent can follow the [setup skill](../skills/vramshift-setup/SKILL.md). From the folder containing the controller, use `.\vramshiftctl.exe` in PowerShell or `./vramshiftctl` on Linux.

```sh
./vramshiftctl auto setup
./vramshiftctl auto status
```

Check the exit code first. `auto setup` runs the check or reuses a matching result for this build, driver and device. Confirm `result.gpu_check.status` is `passed`. A previous failure requires a deliberate `check-gpu` retry on an idle device. Setup reports a saved Off choice without changing it.

In `auto status`, look for `enabled`, `login` and `this_install` all true. `live_swapping` means the kit offers live handoffs. Verify the application separately. Zero apps before the first CUDA launch is normal.

On Windows, run `auto status` **from the terminal or editor that launches the app**. The source build also reports `launch_environment`. With sharing on, expect `matches`. A value of `missing` or `different` means this process inherited no CUDA startup path or a different one. A long-running editor can pass an old version to its children even though the account setting is correct. Check for a profiler first, then fully quit and reopen the parent from Start. Opening another tab in the same process can preserve the old path. `other_install` means another kit is active. Check the actual worker PID after launch.

| Platform | One-time activation | Where to find the controller |
| --- | --- | --- |
| Windows x64 | Reopen terminals and editors that launch apps. Sign out and back in if the parent process still has the old environment. | Beside the target of the **VRAMShift Unified Memory Preview** Start shortcut |
| Native Linux x64 | Sign out and back in. For an existing terminal, see [session setup](linux.md#automatic-sharing). | Debian install in `/opt/vramshift`, or the [portable kit](cli.md#find-the-command) |
| SSH or systemd | Use the [headless instructions](linux.md#ssh-and-boot-services) for the relevant user or unit. | Use a permanent installation path, including across reboots. |

## Verify your apps

Use a trusted workload you already run. Keep existing ports, prompts, arguments and model files local. For a new installation without models, stop after the built-in check.

1. Start one app the usual way and send a small request. Check **Applications** or `auto status`. Find the actual CUDA worker, such as `llama-server.exe`, by process ID. A UI can spawn a separate GPU worker.
2. Start the next app. Capture both PIDs and their `turns` counts. Send work to the other app, then the first. If both fit they can remain active. A handoff increases the returning worker’s turn count while its PID stays the same.
3. For a live render test, submit a known workflow once and retain its ComfyUI prompt ID. Ask the LLM a short question during sampling. Confirm that it answered before completion, that the same render advanced again, and that the original job completed. Inspect the output. A process listed as resident can need to finish its own work before another can run.
4. For a fair comparison, repeat with sharing off after restarting the test apps. Keep model settings, seeds and inputs fixed. Record both time to an answer and time to all outputs. A changed batch can affect generated text. [Example with reference outputs](experiments/52-agent-render.md)

The [catalog checker](test-your-stack.md#separate-catalog-tests) is a separate tool for explicitly saved launch profiles. Automatic sharing works without it.

## Read a wait

In the development build, open **Diagnostics** or run `vramshiftctl auto status`. Find the worker by PID. The optional `operation` and `elapsed_ms` tell you how long the current phase and wait reason have been unchanged. A long wait alone cannot establish a hang.

| `wait_reason` | What the controller is waiting for |
| --- | --- |
| `lease`, `acquire` | Another owner to yield or a lease attempt to succeed |
| `fence` | Calls to drain before a safe pause |
| `host_memory` | Space to save a snapshot |
| `restore`, `driver` | Confirmation that memory is accessible again |
| `unlock` | The OS to confirm release of the lease |

`recovery_stage` summarizes that wait. `last_memory_outcome` describes the most recent pressure check and can remain visible after the worker resumes. For example, `rolled_back` means the worker reinstalled the original mapping after a failed move. `below_target` means the driver still reported less headroom than the target. An app can reject that reading before it requests any allocation. Older workers can omit these fields.

Compare the next observation with the same PID and check the original job ID before taking action. A timeout grants no permission to retry a job or close a process. For saved CLI profiles, see [pending device operations](cli.md#pending-device-operations).

## Windows ComfyUI

Start ComfyUI with its ordinary command. In the **source build**, PyTorch can use `cudaMallocAsync` with the Windows automatic worker. No allocator switch, app profile or model-specific launcher is required. [Verify a handoff](#verify-your-apps) on the CUDA process. A Python virtual environment can launch a second interpreter.

The [worker](../experiment/auto_async.h) can park allocations of at least 2 MiB from the default CUDA pool on one visible GPU, in the current context, outside graph capture. It uses private mappings for those allocations, so native pool counters only measure the memory that CUDA still allocates directly. Smaller requests stay in the native pool. At a confirmed handoff CUDA can trim unused pool pages. A queued free keeps its address until the corresponding stream event completes.

Under pressure the worker checks for completed frees before retrying a private allocation. If CUDA can satisfy just that request from the default pool, the rest of the process can still participate in handoffs. Those pool bytes remain under CUDA's control.

Some dynamic memory managers also keep [CUDA virtual memory handles](../experiment/app_vmm.h) open. On a single visible device without multicast support, the Windows worker can restore a private linear allocation at the same address under the same application handle. The allocation needs one complete, accessible mapping and at most one live private reference. Additional views or references keep that backing resident.

**If an image encoder reports too little free memory**, the engine may have rejected the request before allocating. A parked process can still own VRAM. Its tracked size does not tell you how much is free.

In the **Windows development build**, a low memory query can give the caller exclusive access, reclaim optional parked caches and move eligible private mappings of the active app to GPU-accessible RAM. The worker asks CUDA for a fresh reading after each change. No reserve or model setting changes. The same address remains usable, though repeatedly reading host memory can take longer. The worker can return these mappings to VRAM when temporary allocations are freed.

This path requires one visible GPU, accessible host mappings, sufficient RAM and commit space, and a safe point with no other admitted caller. It leaves native pool pages, aliases, peer-accessible allocations and live captures alone. If the actual reading remains low, an engine can still reject the request. [Execution rules](execution.md) · [Windows tests](experiments/56-execution.md)

For example, an engine that needs 539 MiB for an image encoder and keeps a 1,536 MiB reserve checks for at least **2,075 MiB free** before it requests memory. If the model also fails to start on its own, check the context size and any draft model separately. [How to test a vision handoff](verification.md#windows-vision-handoff-regression)

**Native CUDA** means the app runs under driver control. An unsupported operation such as allocating from a custom pool can put the process in this state. It keeps its live memory and releases its place in the automatic queue. Other apps still need enough memory to run. **Stays resident** means the worker is keeping its turn for safety. A failed restore or an uncertain driver state never counts as a successful handoff.

The published **alpha.6** Windows worker predates this change. If it shows **Stays resident** with `cudaMallocAsync`, use a newer worker or, on builds that support it, add `--disable-cuda-malloc` to that launch after your jobs finish. Leave global PyTorch settings alone.

### Prioritize an interactive app

To give a local assistant longer turns during a render, open **Applications → Exclusions and priorities**, enter the executable name, select **High priority** and click **Save rule**. Leave ComfyUI at **Normal**. A priority rule applies to the next launch of that executable. For llama.cpp on Windows the equivalent commands are

```powershell
.\vramshiftctl.exe auto rule llama-server.exe high
.\vramshiftctl.exe auto status
```

Use `auto rule llama-server.exe default` to remove the rule. If a rule already exists, record it before changing anything. Each rule covers all processes with that executable name.

Since alpha.6 on Windows, a returning high-priority process can get up to two more seconds of GPU time based on the cost of restoring its data. Compatible processes can leave some data resident. A third client or a larger memory request can reclaim that space. [Measured examples and transfer budgets](experiments/55-return-window.md#how-the-worker-makes-room)

## Try without changing login settings

**Ask your agent for a test run** if you want to check the GPU before you install. This uses the portable kit, temporary CUDA processes and no models.

```text
Test VRAMShift v0.1.0-alpha.6 on this machine without installing it or changing sign-in. Use the matching tag from https://github.com/Syraxius/vramshift-unified-memory and verify the portable kit with tools/prepare_kit.py and GitHub attestations. When the GPU is idle run experiment/auto_smoke.py with that kit’s controller and Python assertions on. Leave my apps, models and settings alone. Report what passed and whether the kit supports live swapping.
```

For the same check by hand, use the [verified portable archive](agents.md#check-a-package) with the matching source checkout. With assertions enabled, run the following from the checkout using Python 3.10+ and the controller in the verified kit. Substitute the Windows path to `vramshiftctl.exe` on Windows.

```sh
python3 -B experiment/auto_smoke.py --controller /absolute/path/to/vramshiftctl
```

A full pass reports two CUDA clients and four full-buffer checks. The test uses a private temporary configuration. A scheduling-only check proves less than a live switch. [What the test covers](verification.md#automatic-startup-checks)

### Test your own apps for one session

For a real trial on a fresh account without login registration, leave the tray closed. Use a verified portable kit on the target OS and the same user as both apps.

1. Check `auto status` for existing apps or registration. Leave active sessions, profilers and other CUDA tools alone. Start with an idle GPU and run `check-gpu`. Require a passing result. This step alone does not enroll a fresh account.
2. Run `auto enable --session`. This writes a local switch without installing a login setting. Confirm `result.login` is false and read `result.library`. Pass that path as `CUDA_INJECTION64_PATH` **only to the two child processes**. On Linux also prepend `result.driver_dir`, when present, to those processes’ `LD_LIBRARY_PATH`, omitting empty path components. Keep the same local app settings and model paths.
3. [Check your actual workflow](#verify-your-apps). In the original terminal, use `auto status` to inspect both workers. A trial of one pair applies only to the tested configurations.
4. After the trial jobs finish, close the trial apps and run `auto disable`. Confirm `enabled` and `login` are false. This saves an Off preference. If you decide to keep it, install at a permanent path and explicitly turn sharing on after the check.

## Disable or exclude an app

Turn off the switch in **Applications** or run `vramshiftctl auto disable` from the installed directory. Confirm `auto status` reports `enabled: false`. Your existing processes finish under their original policy. Restart them to run without sharing. To re-enable after a successful check use the switch or `auto enable`.

Use **Exclude next time** to opt an executable out. `auto rule PROGRAM exclude` does the same. `auto rule PROGRAM default` clears the rule. Rules match executable names, so excluding `python.exe` can cover several apps. See [priority rules](#prioritize-an-interactive-app) for the Windows example. On Linux the executable is typically `llama-server`.

## What changes

VRAMShift registers a per-user CUDA startup setting (`CUDA_INJECTION64_PATH`) and, on supported Linux installs, a private driver directory in the session library path. It keeps existing debugger and profiler settings intact. It does not replace your system GPU driver. See [session files and inheritance](linux.md#automatic-sharing). The [off switch](../tray/README.md#automatic-gpu-sharing) removes the VRAMShift login setting. Disable any optional [SSH or service integration](linux.md#ssh-and-boot-services) separately.

Before replacing the installation, finish running jobs, turn off sharing and quit the tray. Keep the previous package until the new check passes. Re-enable sharing if it was previously on. [Install, remove or roll back](install.md)
