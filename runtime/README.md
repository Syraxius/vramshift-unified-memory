# VRAMShift Unified Memory controller

`vramshiftctl` runs the [agent CLI](../docs/cli.md), the desktop's JSON requests and the supervisor that owns launched apps. The supervisor starts on demand. It closes shortly after the last app exits. Closing the desktop leaves the supervisor running.

An ordinary CUDA launch uses the [in-process automatic worker](../docs/controller-refactor.md#automatic-sharing-inside-a-windows-process). The [explicit supervisor](../docs/controller-refactor.md#explicit-sessions) is for saved profiles. See [where to add an algorithm](../docs/controller-refactor.md#adding-an-algorithm) for the interfaces and checks.

## Build and test

Use Rust 1.91 or newer. From the repository root run `./check.sh` to build the pinned Lean policy, check proofs and exercise the Rust implementation and reference tests. For a quick local build use `cargo build --locked --manifest-path runtime/Cargo.toml`. Use a [complete kit](../docs/alpha.md#reproduce-the-desktop) for managed launches. The policy and native libraries are resolved relative to the controller executable.

| Component | Responsibility |
| --- | --- |
| [Catalog](src/catalog.rs) and [CLI](src/cli.rs) | Versioned app definitions, explicit migration, revision checks, batch previews and redacted status |
| [Session](src/session.rs) | Consume each permit once, merge reports and publish the session and command receipts |
| [Router](src/groups.rs), [device slots](src/groups/actor.rs) and [reports](src/groups/report.rs) | Coordinate physical groups, isolate blocking calls and preserve ownership during pending operations |
| [Selection](src/selection.rs), [proposer](src/proposer.rs) and [scheduler](src/scheduler.rs) | Rank a single queue sample, apply cooldown and check the generation and sequence of the proposed index |
| [Policy](src/policy.rs) | Ask the compiled Lean process for decisions and replay acknowledged transitions after a policy exit |
| [Windows](src/windows.rs) and [process creation](src/spawn.rs) | Child-specific control pipes, memory reservations, safe-point handoff, transfer counters and pressure retries |
| [Linux](src/linux.rs) | Receive counters and driver checkpoints for idle loopback servers |
| [Service probes](src/server.rs) | Verify the listener belongs to the launched process and check readiness and idle state |
| [Kit checks](src/kit.rs) and [Linux installation](src/install.rs) | Inventory, isolated test workers, version switching and rollback |

The Lean proofs cover the [policy model](../VRAMShift). Rust process management, I/O, CUDA driver calls and the native interception library are tested separately. Policy replay does not resend CUDA commands or reconstruct a lost supervisor.

The [Rust lab](../maintainer/) tests disposable profiles, failures and driver recovery against packaged controllers. [Platform observations](../platform/src/lib.rs) are shared with test clients. The [v1 guide](../docs/v1.md) explains protocol changes, manual migration and optional external adapters.
