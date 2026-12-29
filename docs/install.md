# Install VRAMShift Unified Memory

Choose a package for your machine. The installers include VRAMShift and its command line tools. They use your existing NVIDIA driver and AI apps. No model, workflow or plugin is installed.

| Platform | Open this file | Destination |
| --- | --- | --- |
| [Windows x64](#windows) | `VRAMShift-Setup-x64.exe` | Your account |
| [Debian, Ubuntu or Mint x64](#linux) | `vramshift-linux-amd64.deb` | System applications |
| [Portable](agents.md#check-a-package) | Windows ZIP or Linux tarball | A folder you choose |

[Download v1.0.0-alpha.2](https://github.com/Syraxius/vramshift-unified-memory/releases/tag/v1.0.0-alpha.2) or let the [setup agent](agents.md) fetch the package for your platform. Use [development builds](#verify-a-development-download) for changes newer than the prerelease.

## Verify a release download

Use a trusted checkout of [v1.0.0-alpha.2](https://github.com/Syraxius/vramshift-unified-memory/tree/v1.0.0-alpha.2), Git, Cargo and an authenticated GitHub CLI. From the repository root in PowerShell or Bash, run the following command on the target OS. Choose a new destination.

~~~sh
cargo run --locked --release --manifest-path maintainer/Cargo.toml -- download v1.0.0-alpha.2 "$(git rev-parse HEAD)" installer ../VRAMShift-download
~~~

The helper checks the tag, checksum and GitHub attestation for the exact main commit on a GitHub-hosted runner. Require exit code zero and `attestation_verified: true` before opening the downloaded installer. Replace `installer` with `kit` to verify and extract a portable archive. The helper leaves the software stopped.

Already downloaded an installer? To check its provenance without building anything, run the following from its folder with an authenticated GitHub CLI. Substitute `vramshift-linux-amd64.deb` on Linux. Check that the tag lookup returns a full commit and the verification succeeds.

~~~sh
gh attestation verify VRAMShift-Setup-x64.exe --repo Syraxius/vramshift-unified-memory --signer-workflow Syraxius/vramshift-unified-memory/.github/workflows/check.yml --source-ref refs/heads/main --source-digest "$(gh api repos/Syraxius/vramshift-unified-memory/commits/v1.0.0-alpha.2 --jq .sha)" --predicate-type https://slsa.dev/provenance/v1 --deny-self-hosted-runners
~~~

[Upgrading from 0.1 or a local preview](v1.md) · [Original alpha.6 release instructions](https://github.com/Syraxius/vramshift-unified-memory/blob/v0.1.0-alpha.6/docs/install.md#verify-a-release-download)

## Automatic sharing

[First launch, agent setup and how to switch off](automatic.md) · [Try it with two disposable CUDA workers](automatic.md#try-without-changing-login-settings)

The installer leaves your account settings alone. Open the desktop from its permanent location with the GPU idle. [Diagnostics](../tray/README.md#check-gpu-sharing) runs first. Once all five steps pass, [automatic GPU sharing](../tray/README.md#automatic-gpu-sharing) turns on by default for this account. If the check fails, the other tabs stay locked until a successful retry. An explicit **Off** choice is preserved. Check for an existing profiler if sharing stays off after a pass.

Restart existing CUDA apps and their launchers on Windows. On Linux, [sign out and back in](linux.md#automatic-sharing). Compatible Linux driver layouts use a per-user environment file and a private CUDA library directory. [SSH and boot services](linux.md#ssh-and-boot-services) can run without a graphical login. The login setting points to this specific kit. Turn sharing off and close automatic CUDA clients before moving or removing the kit. If you switch versions this way, use **Applications** to turn sharing back on after the new check passes.

## Windows

Windows builds currently lack an Authenticode publisher signature. Verify GitHub provenance before opening a public download. The desktop requires WebView2.

Open **VRAMShift-Setup-x64.exe** and confirm the per-user installation. Setup verifies the files, installs a versioned copy and opens the tray app. Reopen it from **Start → VRAMShift Unified Memory**. Setup creates just this one Start menu shortcut and replaces its older *Preview* shortcuts on upgrade. It leaves the Desktop and Startup folders alone.

The unattended form waits for the installer without opening the tray. On an idle machine, run `vramshiftctl.exe auto setup` from the installed directory to perform the same first-use check and enable sharing. A saved Off choice is preserved.

~~~powershell
$setup = Start-Process -FilePath .\VRAMShift-Setup-x64.exe -ArgumentList '--install' -WindowStyle Hidden -Wait -PassThru
if ($setup.ExitCode -ne 0) { throw 'VRAMShift installation failed' }
~~~

### Uninstall on Windows

Finish GPU jobs, close the managed apps and quit VRAMShift from the tray. In **Settings → Apps → Installed apps**, search for **VRAMShift Unified Memory** and choose **… → Uninstall**. The updated installer registers one entry for the active version. Its uninstaller turns off sharing for that version and keeps models, settings and rollback copies.

If you installed the original alpha.6 release or earlier, the entry may be missing. Turn off sharing first, then run the matching installer with `--remove`. The Start shortcut points to the version containing `vramshiftctl.exe`. To switch back, run the installer for the version you want to activate.

## Linux

Use an x86-64 desktop with glibc 2.35 or newer and the [Linux desktop dependencies](linux.md#launch-local-servers). Check the library version with `getconf GNU_LIBC_VERSION`.

Open **vramshift-linux-amd64.deb** in the software installer, review dependencies and click Install. Launch VRAMShift Unified Memory from Applications. The package manager handles system permissions and dependencies. For an authorized system installation from a terminal use `sudo apt install ./vramshift-linux-amd64.deb`. See [removal instructions](#remove-vramshift). The package contains no post-install launch scripts and keeps settings in your account.

For a per-user installation use the [portable Linux build](linux.md#launch-local-servers) and run `./install`. This avoids system changes and provides a rollback command. Choose one installation method. A per-user menu entry can take precedence over a system entry.

## Remove VRAMShift

VRAMShift installs its own files. Your NVIDIA driver, AI apps and models need no repair or reinstallation. To return to normal GPU handling, [switch sharing off](automatic.md#disable-or-exclude-an-app) and reopen your apps. Saved VRAMShift preferences and rollback copies can remain on disk.

To remove the software, let GPU jobs finish, turn off **Applications → Automatic GPU sharing**, close the CUDA apps and quit VRAMShift. If you set up [SSH or boot services](linux.md#ssh-and-boot-services), undo those options before removing the Linux installation.

- **Windows** · In [Settings → Apps → Installed apps](#uninstall-on-windows), find **VRAMShift Unified Memory** and select **Uninstall**.
- **Linux package** · Remove `vramshift` through your software manager or run `sudo apt remove vramshift`.
- **Linux per-user install** · Run [`./install unlink`](linux.md#launch-local-servers) from the kit to remove its menu entry. To reclaim space, remove only the installed version folders and their `current` and `previous` links once you no longer need rollback. Their default location is `~/.local/share/vramshift/`.

Before relaunching your apps, reopen any terminals or editors you use to start them. On Linux, [refresh your environment](linux.md#automatic-sharing) to clear the old CUDA paths.

## Verify a development download

For a successful v1 main build, follow [package preparation](agents.md#check-a-package). From a trusted checkout with Cargo and an authenticated GitHub CLI, run the following in PowerShell or Bash.

~~~sh
cargo run --locked --release --manifest-path maintainer/Cargo.toml -- download main "$(git rev-parse HEAD)" installer ../VRAMShift-download
~~~

Check for exit code zero and `attestation_verified: true`. The installer is saved in the new directory and is never launched by the helper.

If the installer artifact is missing or expired, try a verified portable kit or [build from source](alpha.md#reproduce-the-desktop). Stop on a failed signature or checksum verification.

## First launch

Leave the GPU idle for the [five checks](../tray/README.md#check-gpu-sharing). After a pass, **Applications** shows an empty table until a new process uses CUDA. Start an app normally and send one request. Look for its GPU process in the table or run [`auto status`](cli.md#find-the-command). No saved entries or model downloads are required.

[Verify an existing workflow](automatic.md#verify-your-apps) · [Check a missing process](troubleshooting.md#automatic-sharing) · [Watch a recorded handoff](media/handoff-4090.webm)
