---
name: vramshift-setup
description: Install a verified VRAMShift release, check an idle NVIDIA GPU, enable automatic CUDA sharing for this account and verify or undo it on Windows and native Linux.
---

# Set up VRAMShift Unified Memory

Work on the target OS as the user who launches GPU apps. A normal install needs no model downloads, workload selection, priority rules or app launches.

## Choose the release

Use the tag the user requested. For “latest” or an unspecified version, select the newest published, non-draft [VRAMShift release](https://github.com/Syraxius/vramshift-unified-memory/releases) by publication time. Include prereleases while the project is in alpha unless the user requires a stable release. Record the tag and resolve it to a full commit SHA. A bare Git tag or a recent push to main is insufficient.

Use a trusted checkout of `Syraxius/vramshift-unified-memory` at that commit for the setup skill, release instructions and package verification. Keep the user’s working tree intact. If the tag, commit, platform package or verification cannot be confirmed, stop and explain what is missing. Never silently downgrade or substitute a development build.

For a one-session trial, follow the [portable trial](../../docs/automatic.md#test-your-own-apps-for-one-session) instead of installing or enabling automatic sharing at sign-in. Keep the tray closed and skip `auto setup` for a trial.

## Install and verify

1. Check [compatibility](../../compatibility.json), native x64 OS, NVIDIA driver, device, free VRAM, system RAM, disk, profilers and GPU jobs. Use `nvidia-smi`. Check the [installed controller](../../docs/automatic.md#install-once) first. Preserve any explicit Off choice, existing app settings and active sessions. Don’t close other processes, change drivers or install models.
2. Reuse a verified matching installation only when its manifest revision matches the tag. Earlier previews share this version number. Verify the [release download](../../docs/install.md#verify-a-release-download) against the selected commit before opening it. When using the download helper, require exit code zero and `attestation_verified: true`. When upgrading use the [migration guide](../../docs/v1.md) and [package verification](../../docs/agents.md#check-a-package). Keep one complete version per installation. Never bypass provenance checks. Windows packages lack Authenticode signatures.
3. Before replacing a version, record its path, version, enabled state and rules. Follow the [upgrade steps](../../docs/automatic.md#what-changes). Never replace a kit under live workers. On Windows, use the verified Setup with `--install` for installs and replacements. Wait for exit code zero and locate the controller in the registered `InstallLocation`. The **VRAMShift Unified Memory** Start menu shortcut opens the tray in that folder. Older installers may append *Preview* to its name. [Verify the uninstall entry](#verify-the-windows-uninstall-entry) even when reusing an installation. Windows desktop requires WebView2. On native Linux prefer per-user portable `./install` or install the verified DEB if authorized. Headless use needs no tray. Use a stable location for all automatic setups.
4. From the final kit folder, check `.\vramshiftctl.exe auto status` on Windows or `./vramshiftctl auto status` on Linux. Inspect the exit code and parse JSON `result`. When the GPU is idle, run `auto setup` with that controller. This runs the five GPU checks or reuses a matching pass. Inspect `result.gpu_check` for `status=passed`, five completed steps, three workers, 75,497,472 bytes and at least nine switches. A failed or interrupted check needs diagnosis and a separate `check-gpu` retry. Leave unrelated work and CUDA tool settings intact.
5. Verify `auto status`. Expect `enabled`, `login` and `this_install` true on a fresh automatic installation. A saved Off choice stays off. If upgrading a previously enabled installation that was disabled for the upgrade, restore its prior state with `auto enable` after the check. Check `live_swapping` separately. If false, tell the user that VRAMShift can schedule work but cannot move a running app out of VRAM on this setup. An empty app list is expected until a CUDA app starts. For Linux GUI, SSH and systemd, follow [session inheritance](../../docs/linux.md#automatic-sharing). Don’t change SSH or boot settings unless requested.
6. Report the installed tag, folder, GPU check, automatic status and what to reopen. On Windows reopen launching terminals and editors. On desktop Linux sign out and back in once. Explain how to switch off **Applications → Automatic GPU sharing** or run `vramshiftctl auto disable`. This affects future launches. Existing jobs keep their settings. A previously enabled version may need to be turned on again after [rollback](../../docs/install.md). This completes setup. No app questionnaire is needed.

## Check the Windows launcher

Check `auto status` in the user's launching terminal as well. When supported, `launch_environment` should be `matches` after activation and a fresh login or launcher restart. An editor already open during an upgrade can keep passing an older version to new children. Leave existing jobs and unrelated profilers alone. Verify the worker PID before claiming an app joined.

## Verify the Windows uninstall entry

For per-user installs, check `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\VRAMShift`. Confirm a single **VRAMShift Unified Memory** entry, a display version matching the manifest and an install location matching the Start shortcut. Confirm the quoted executable in `UninstallString` exists and the command ends in `--uninstall`. Do not run it to check it.

If the entry is missing or stale, rerun the matching verified installer with registration support and recheck. The original alpha.6 download and earlier releases did not register an uninstaller. If only a legacy installer is available, report the gap and the [matching removal command](../../docs/install.md#uninstall-on-windows). Portable extraction alone does not register an app.

## Optional checks

- For a GPU check only, use the [disposable CUDA test](../../docs/automatic.md#try-without-changing-login-settings) without enabling startup.
- Only when requested, [discover existing apps](../vramshift-discover/SKILL.md) and [verify a real workload](../../docs/automatic.md#verify-your-apps). Keep prompts and paths local. After a real CUDA call, match the worker PID in `auto status` and check `worker_matches`. A passing GPU check or a listed process alone does not establish a handoff. For a requested [stack test](../../docs/test-your-stack.md#preview), preview the workflow before submitting it. Don’t submit or retry a workflow without authorization.
- Use [operations](../vramshift-operate/SKILL.md) for later changes. The separate [catalog test](../../docs/test-your-stack.md#separate-catalog-tests) applies only to explicit saved profiles. For an explicitly requested development build, follow [development verification](../../docs/agents.md#check-a-package).
