# Development and release checklist

Use the [compatibility matrix](../compatibility.json) to see the currently observed scope. Each result must identify the tested revision and platform. An unknown or missing result keeps its gate open.

## Build and reproduce

Use [the pinned build procedure](alpha.md#reproduce-the-desktop) from one clean revision. Use Rust, Lean, the desktop toolchain and the native toolchains from [CI](../.github/workflows/check.yml). The lab is built separately from the installed controller. Run it from the repository root.

~~~sh
./check.sh
cargo build --release --locked --manifest-path maintainer/Cargo.toml
maintainer/target/release/vramshift-lab evidence
~~~

`packaging/native.sh` verifies the native tool archives before extracting only the compiler and headers. To audit Linux x86-64 driver signatures, compare `vramshift-lab abi CUDA_INCLUDE_DIR` with `experiment/cuda_abi.inc` using trusted CUDA 13.2 headers. The generator compiles and executes a local type probe.

## Windows checks

Use the native DLL, worker ID and MinHook notice from the same revision. Run `packaging/windows.ps1`. The publisher stages an immutable kit and builds Setup and the installer. Verify Setup in isolation with `--test`. Test clean-profile installation only in a disposable account. For a tested local kit, `packaging/activate.ps1 -Stage KIT` calls Setup, verifies the shortcut, uninstall registration and installed manifest, and leaves the app closed. Use `-PreflightOnly` before installing or `-VerifyOnly` for an existing installation. For a real upgrade preserve automatic preferences and verify the [uninstall registration](../skills/vramshift-setup/SKILL.md#verify-the-windows-uninstall-entry).

## Candidate review

1. From both target operating systems verify the adjacent checksum and run `vramshift-lab inspect ARCHIVE FULL_SHA`. Extract into a new directory with `vramshift-lab extract ARCHIVE FULL_SHA NEW_DIR`. Local integrity checks alone cannot establish who made the package.
2. Exercise `vramshift-lab smoke KIT` and `vramshift-lab drivers KIT`. These run actual controller binaries with disposable profiles, simulated processes and injected failures. Verify the restored profile, shell registration, paths, startup behavior and uninstall separately.
3. Run `vramshiftctl check`, then `check-gpu` on an idle native device. Record driver, GPU, program versions and full commit. Use the [real workload checks](test-your-stack.md) on both platforms. Repeat after changing any packaged bytes.
4. Record failures, skips and omitted measurements. Historical trials, a second OS on the same laptop and a simulation answer different questions. Never transfer a pass between revisions.

### Mixed workload endurance

Retain the original logs and settings with the revision. Run alternating requests with exact process identities, output checks, measured memory, handle counts, timed cancellation and post-failure recovery. Keep endurance separate from quick smoke tests. The [previous qualification](qualification.md) covers earlier releases.

## Opening the source and verifying the first public build

Review [the workflow](../.github/workflows/check.yml) and the repository history for local data. Confirm provenance for each unchanged installer and archive. The [Rust verifier](../maintainer/src/download.rs) constrains the upstream repository, main workflow, source commit and runner.

## Stage a GitHub prerelease

Follow [package verification](agents.md#check-a-package) on Windows and Linux for both `kit` and `installer`. Review all four checksums, attestations, release notes and migration instructions. Use the original archives with their sidecars. Creating or publishing a release is a separate manual action. Repeat the tagged download checks after publication.

## Before assigning a beta tag

- [ ] Record dedicated 24 GiB and second 12 or 16 GiB hardware reports with a fitting pair in both orders and one deliberate capacity refusal. Check that the existing worker and its contents survive refusal.
- [ ] Review [paired results](experiments/08-handoff-cost.md) for the short and long workloads, including initial launch, 16K and long 131K context, cache reuse, image equality, token correctness, first-token latency and slowdown. Review full Basalt and video results separately before making support claims.
- [ ] Check known CUDA paths, cancellation during each transition, worker death and supervisor loss. Validate unsupported subprocess, graph capture, stream, pool, VMM and multi-context behavior under load. Preserve failure data.
- [ ] Run 24 hours and 1,000 or more switches with stable handle and memory observations. Review the actual traces. A successful stress fixture only establishes its recorded duration.
- [ ] Verify clean-account installation, upgrade, rollback, uninstallation, diagnostics and user profile preservation on supported hardware. Keep personal application templates optional.
- [ ] Record uncut end-to-end demonstrations. Seek five independent install reports across two capacities and track elapsed time and failures with consent. Seek an independent real-workload reproduction.
- [ ] Verify the private channel, notices, release manifest and package hashes. Do not replace an installed tray automatically. Confirm the Apache 2.0 notice, history review, signing and distribution decisions.

## Known failure boundaries

The supervisor can rebuild the Lean policy from acknowledged transitions. Starting with alpha.3, VRAMShift also [replaces a failed scheduler](recovery.md) while the supervisor retains the live workers and GPU assignments. Losing the supervisor, a worker or the driver can still cost unfinished work. A GPU group stays reserved when a restore cannot be confirmed. Foreign CUDA allocations and contexts still consume VRAM. The memory budget estimates available capacity and reserves headroom. Hardware isolation remains outside its scope.
