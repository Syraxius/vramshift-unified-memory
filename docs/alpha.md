# Alpha qualification

[**v1.0.0-alpha.1**](https://github.com/Syraxius/vramshift-unified-memory/releases/tag/v1.0.0-alpha.1) is an experimental prerelease. See [installation and verification](install.md) and [the checklist](release.md) for outstanding qualification. The project uses [Apache 2.0](../LICENSE). [Agent setup](agents.md) uses the same controller as the desktop.

## Validation status

For v1, review the [migration steps](v1.md), [platform checks](../evidence/v1/) and the [opt-in Windows timing study](experiments/62-pressure.md). The study compares submission timing with driver-managed memory. Ordinary automatic sharing uses a separate policy.

The earlier 0.1.0-alpha.6 added [partial parking and longer turns for returning Windows workloads](experiments/55-return-window.md). See the [Windows upgrade checks](qualification.md#tested-configurations) and [ten paired app tests](experiments/55-return-window.md#alpha6-source-build). The [alpha.5 checks](experiments/54-alpha5.md#installation-and-recovery) cover the previous release and recovery tests.

The packaged [Rust controller](../runtime) passed [local GPU and agent event tests](qualification.md#agent-wake-up-tests-with-rust) on both platforms. Earlier results cover the versions named in each report. Use the [release checklist](release.md) with the exact candidate archive and keep simulated handoffs separate from CUDA results.

The [earlier comparison](qualification.md) covers local Windows and Linux kits built from **9486f4e**. The original private workflow also completed. Its separately built artifacts passed checksum, inventory, controller and WebView startup checks. The local hardware runs identify their own manifests. Keep these separate when reproducing results.

The [public build procedure](release.md#opening-the-source-and-verifying-the-first-public-build) requires GitHub attestations for the Windows ZIP and Linux tarball plus the [native installers](install.md). Private CI checks the same archive digests and skips issuance. [Agent setup](agents.md#check-a-package) checks provenance before extraction.

The Windows kit supports optional Authenticode signing via the build parameters `-SigningThumbprint` and `-TimestampUrl` with SignTool available. Signing happens before hashing the desktop, workers and DLL. The installer is signed after embedding the manifest digest. The builder verifies signatures and fails on a signing or timestamp verification error. Current private builds are unsigned. The signing path still needs a certificate-backed test.

## Reproduce the desktop

Use Node 22, npm, Rust with Cargo and the [pinned Lean version](../lean-toolchain). The [CI workflow](../.github/workflows/check.yml) lists the toolchain, GTK, WebKitGTK, AppIndicator and packaging dependencies. Windows needs WebView2, PowerShell and .NET Framework. The [build script](../packaging/windows.ps1) pins the Lean download.

Run these from a clean Linux checkout to exercise the UI and build the portable runtime.

~~~sh
./check.sh
./packaging/desktop.sh
(cd desktop && npx playwright install chromium --only-shell && npm test)
./packaging/native.sh
(cd build && sha256sum -c vramshift-linux-x64.tar.gz.sha256 vramshift-linux-amd64.deb.sha256)
~~~

To recreate the launcher example after the desktop build, run `VRAMSHIFT_DOC_SCREENSHOT="$PWD/../build/desktop.png" npm test -- launcher-example` from `desktop` in Linux. This renders the actual interface with per-app memory readings from the [three-worker trace](../evidence/three-way-4090.json), sample system totals and a stopped Basalt entry. It leaves the installed app list alone.

The Linux build also packages the tested tree into a DEB. It compares the extracted files and runs the installed CLI offline without a system install. To refresh the compatibility example, set `VRAMSHIFT_COMPAT_SCREENSHOT` to an absolute PNG path for `npm test -- desktop.spec.ts`.

On Windows run the following from the checkout with the native DLL and MinHook notice from the matching Linux build in build/. The default Rust target on the Windows runner is MSVC.

~~~powershell
Push-Location desktop
npm ci
npm run build
cargo build --locked --release --features tauri/custom-protocol --manifest-path src-tauri/Cargo.toml
Pop-Location
./packaging/windows.ps1 -Revision (git rev-parse HEAD)
~~~

The Windows build produces `VRAMShift-Setup-x64.exe` alongside the ZIP. Run the installer with `--test` for an isolated install, shortcut, rollback and removal check. This mode does not change the installed app.

For GNU Windows cross builds, use `vramshift-lab notices x86_64-pc-windows-gnu FILE` to generate desktop-notices.json next to the executable. Supply `-DesktopExe`, `-ControllerExe` and `-LabExe` for the same target and keep WebView2Loader.dll beside the desktop. Verify on native Windows.

## Historical local preview record

| Kit from **43ed770** | SHA-256 |
| --- | --- |
| nvsb-windows-x64.zip | aa9b0bbeeef3c21ea82455feb60356ca81df663bb16e118f11d6acf2f3d856df |
| nvsb-linux-x64.tar.gz | 0a2a53e1054ca15e66d2d3a3e7432d7b5eaad48e10dbc1a215d081c6a294e995 |

These digests are for local packages. CI has its own manifests. Content verification includes the staged files and outer checksum. Both the archive and sidecar must come from a trusted source. The desktop dependency inventory includes declared licenses and available top-level notices. Those historical builds lacked six top-level license texts. New kits bundle the missing texts from pinned upstream sources and reject incomplete inventories. The historical hashes above refer to the earlier NVSwitchboard packages.

The Windows desktop passed a WebView2 startup check with an isolated copy of the five-entry XML catalog. Each original field matched the JSON copy. The installed controller also launched two disposable standalone processes, refused a mismatched Stop token and stopped the selected instance independently. A disposable installation switched from the previous W4 kit, rolled back and uninstalled. The live launcher then switched versions with the original XML and current JSON preserved. The Linux desktop passed a WebKit launch under Xvfb, including on the native laptop, plus installation, version switching, rollback and unlink in a temporary data directory. A logged-in Linux indicator menu still needs a manual check.

The native Linux package passed two independent [llama.cpp and ComfyUI launches](linux.md#reproduce-the-laptop-comparison) in opposite orders and a separate [Basalt round trip](linux.md#native-basalt-pilot). Windows package installation and UI checks passed. The independent Windows comparison uses an earlier frozen runner. That historical package is no longer the candidate.

## Conditions for a draft

Follow the [candidate checklist](release.md#candidate-review). The previous series has its own archived qualification scripts and receipts. A new revision needs its own results.
## Native Linux continuation on the larger desktop

The 8 GiB test used reduced video dimensions and a smaller LLM. For the full comparison, boot the 24 GiB desktop into native Linux when convenient. Preserve the running Windows trial checkpoint first. Confirm a single idle GPU, sufficient host RAM for the snapshots, and the same model hashes as the Windows test. Record kernel, driver, CUDA and application versions. Use a separate XDG_CONFIG_HOME and private loopback ports. Run the Linux package checks and small two-server test in [the Linux guide](linux.md) before trying the large models.

Test Glimmer at 16K and 131K, Qwen Image, full 33-frame Wan and each native Basalt model separately. Record a standalone reference and a shared run in both launch orders. Check the same PIDs and instance tokens after each round trip, decoded frame hashes, output tokens, actual GPU memory reclaimed and time to first token. Keep a capacity refusal in the evidence. Verify the first application still answers after refusal. Stop the test rows before switching OS. Do not treat a Windows engine launched through WSL or Wine as native Linux evidence.
