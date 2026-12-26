# Controller review

## Pass 1 — Findings

Review of the automatic worker and explicit guardian at 5489d76 with the local execution changes. These are risks identified by following the code. A low free-memory reading alone cannot identify which one affected a particular app.

| ID | Severity | Observation |
|---|---|---|
| C1 | High | Windows formats a command in `next_automatic`, then parses it in `control`. Each function interprets the handoff sequence. |
| C2 | Critical | Windows announces active and parked before opening the gate and releasing the lease. Failed unlocks can be mistaken for a lost lease. A Linux withdrawal can exit while still responsible for a lease. |
| C3 | High | Seat reservation calls back into the Windows driver and changes the scratch allowance. Growth, timing, release and status I/O cross lock boundaries. |
| C4 | Critical | A skipped memory move can return a successful CUDA query with no recorded reason for low capacity. |
| C5 | High | Platform engines, router and supervisor write overlapping JSON fields. Policy transport and selection import one another. |
| C6 | High | A synchronous driver reply can delay supervisor ticks for up to 180 seconds, including unrelated GPU groups. |
| C7 | Critical | Individual proofs cover reservations, address preservation and authority. Their composition across handoffs and failed effects needs an executable check. |

## Pass 2 — Implementation plan

1. C1, C2, C7. Model a single outstanding handoff with typed phases and receipts. Generate the native transition table, test invalid orders and prove authority, epoch and work bounds. Keep the explicit protocol's additional partial transfer and retry rules.
2. C1–C3. Put Windows driver effects behind typed commands. Keep file ownership through failed unlocks and publish committed status outside the gate. Separate restore observations from reservation accounting. Preserve the Linux checkpoint adapter.
3. C3, C4. Keep the last measured CUDA result and separately report the outcome of bounded recovery. Surface blocked operations in the CLI, tray and diagnostic export.
4. C5, C6. Give the supervisor sole publication authority. Use typed requests and completions per engine, preserve pending GPU reservations and keep polling other groups. Separate pure selection from the disposable policy worker.
5. C1–C7. Check Lean, native traces, simulated Linux driver, Rust supervision and desktop tests. Package and measure isolated Windows workloads against the installed worker and direct CUDA. Verify registration, first use and rollback before handing over.

Every adapter must distinguish a failed operation from a completed transition. Automatic workers coordinate through OS locks inside participating processes. Explicit sessions have a guardian and a separate policy journal. Neither path resubmits user jobs on timeout.

## Pass 3 — Implemented controller

This describes a local development build based on `5489d76`. The two entry points have different owners. For an ordinary app, start at the Windows loop. For a saved profile launched with the CLI, start at the supervisor.

### Automatic sharing inside a Windows process

```mermaid
flowchart TD
  Observe["Observe demand, idle time and memory"] --> Policy["Select the next action from the committed phase"]
  Policy --> Adapter["Execute one typed operation"]
  Adapter -->|Completed| Commit["Check receipt, serial and restore epoch"]
  Adapter -->|Still waiting| Wait["Keep ownership and report the blocker"]
  Wait --> Observe
  Commit -->|Accepted| Public["Publish the new phase outside the gate"]
  Public --> Observe
  Commit -->|Invalid| Stop["Reject the transition"]
```

The [handoff model](../VRAMShift/Handoff.lean) defines the allowed transitions. [Generation](../experiment/Automatic.lean) produces two tables that [the native decision code](../experiment/handoff.h) reads. The [Windows loop](../experiment/auto_windows.h) owns the state. It calls [the effect adapter](../experiment/live_windows.c) for driver operations. Only explicit sessions use the command text protocol.

A successful handoff starts with a lease. The worker restores the bytes and opens the gate before publishing **active**. On a switch it drains callers, copies, unmaps and releases the lease before publishing **parked**. If restoration encounters pressure it consumes that restore ticket, keeps the lease and uses a fresh epoch on retry. A failed unlock remains pending, including a failed read-lock probe. A process withdrawing with its original mappings reports a bypass separately.

[Admission](../experiment/auto_native.h) owns the shared seats and scratch allowance. The platform takes a restore measurement before the allowance is computed. [Memory recovery](../experiment/pressure_active.h) records the outcome independently of the current wait. Only a fresh driver reading can change the answer to a free-memory query. Linux uses the same reservation rules and a [separate checkpoint adapter](../experiment/auto_linux.c). Its driver reports process checkpoint state instead of individual mapping receipts.

### Explicit sessions

```mermaid
flowchart TD
  Client["CLI command with session, permit and ticket"] --> Guardian["Supervisor owns the public session"]
  Guardian -->|Start or stop| Service["Router coordinates GPU sets"]
  Service -->|One operation per slot| A["Engine A and its policy journal"]
  Service -->|Independent operation| B["Engine B and its policy journal"]
  A -->|Completion| Service
  B -->|Completion| Service
  A --> Sample["Ordered sample of demand"]
  B --> Sample
  Sample --> Proposer["Disposable proposer ranks and applies cooldown"]
  Proposer -->|Index for that sample| Checks["Engine checks lease, capacity and safe point"]
  Checks --> Driver["Platform operation"]
  Service -->|Rows, events and matching command result| Guardian
  Guardian -->|Committed status and receipt| Client
```

| Boundary | Responsibility |
| --- | --- |
| [Supervisor](../runtime/src/session.rs) | Consume the permit once. Merge reports, assign event cursors and write the session and receipt. Keep polling while device work is pending. |
| [Service](../runtime/src/groups/service.rs) and [router](../runtime/src/groups.rs) | Coordinate overlapping GPU sets. Protect every member of a group between checking and yielding. During a slow command, already admitted independent owners can keep making progress. Topology changes remain serialized. |
| [Slot](../runtime/src/groups/actor.rs) and [report](../runtime/src/groups/report.rs) | Keep driver handles on the owning thread. Match a completion to the private channel and serial. A pending operation retains its reservation even before first ownership. A background error updates the report. The following Stop gets its own result. |
| [Selection](../runtime/src/selection.rs) | Capture each candidate's age at the same instant. Rank that queue, validate the index and apply cooldown to the same candidate. |
| [Scheduler](../runtime/src/scheduler.rs), [proposer](../runtime/src/proposer.rs) and [transport](../runtime/src/transport.rs) | Reconnect using a new generation and a reconciled inventory. A proposal can be repeated with the same inputs. CUDA effects stay with their owner. |
| [Policy journal](../runtime/src/policy.rs) | Check each lease and replay acknowledged policy transitions if the Lean process exits. A replay must reproduce the original replies. |

### Adding an algorithm

For example, a policy could favor a waiting job whose data is cheap to restore. Capture a measured cost with each candidate at the start of the decision. Preserve the original indices and define how missing measurements, priority and aging affect the score. In an explicit session, feed that recommendation through the existing cooldown and ownership checks. In automatic sharing, use the local observations available inside the worker. Adding a field to the CLI sample alone cannot change the automatic path.

| Proposed change | Where it belongs | What stays in force |
| --- | --- | --- |
| Change priority, fairness or cooldown | [Lean scheduling](../VRAMShift/Desktop.lean) and the explicit selection sample | Same queue, valid index, current generation and lease check |
| Change when an automatic worker yields | [Automatic policy](../VRAMShift/Automatic.lean) and [handoff timing](../experiment/auto_native.h) | Gate drain, completed copy, release and epoch checks |
| Choose less data to move | [Cover planner](../VRAMShift/Cover.lean) and [native planner](../experiment/cover.h) | Fresh deficit, eligible spans, bounded work, address and byte preservation |
| Introduce a new driver operation or memory tier | Platform adapter plus any necessary new phases and receipts | Specify failure and rollback first. Extend the proof, trace comparison and fault tests before enabling it. |

Several optimizations can compete for the same resource. Give one component authority over that budget. Have each algorithm propose work against the same observation, then debit once and remeasure after a change. Compare the baseline, each change alone and the combination with identical inputs. Record output equality, first-token latency, time to all results and peak memory. A gain in one metric does not establish a gain in the others.

## Verification

| Findings | Check |
| --- | --- |
| C1, C2, C7 | `./check.sh` compares [Lean](../tests/Handoff.lean) and [native](../tests/handoff_stub.c) decisions on 1,080 phase, receipt, serial and epoch combinations. Additional traces cover pressure, replay, premature release and counter exhaustion. [Real OS locks](../tests/auto_pair_stub.c) exercise failed unlocks. |
| C3, C4 | [Pressure fault tests](../tests/pressure_stub.c), [status parsing](../runtime/src/automatic.rs) and [desktop tests](../desktop/tests/desktop.spec.ts) cover rollback, old workers and clearing a wait independently of the last recovery. |
| C5, C6, C7 | [Group proofs](../VRAMShift/Groups.lean) cover pending conflicts and single-use completions. [Actor tests](../runtime/src/groups/actor.rs) force a slow reply to wait for another group, stale completions, disconnection and a failed tick ahead of Stop. The [Linux simulator](../packaging/linux_resume_smoke.py) injects persistent restore corruption. The [Windows fixture](../packaging/gate_smoke.py) exercises disjoint GPUs, split jobs and emergency lane drain. |

The model assumes truthful completion reports and OS lock behavior. It proves a seven-commit automatic cycle when each effect succeeds. It puts no time bound on a CUDA fence or an application reaching a safe point. See [proof scope](execution.md#trust-boundary) and [runtime diagnostics](automatic.md#read-a-wait).

## Windows regression measurements

On a 24 GiB RTX 4090, each path occupied each position once over three rounds. The llama.cpp server, Qwen3 4B weights, 4,096-token context and input digests matched the [earlier test](experiments/56-execution.md#what-does-the-worker-cost-when-everything-fits). All **342 timed replies** matched their reference digests. Each cell is the median of three totals after warmup.

| Time in milliseconds | Direct | Previous installation | New worker |
| --- | ---: | ---: | ---: |
| 18 replies from one server | 14,209 | 14,255 | 14,358 |
| Sum of first-token waits for those replies | 582 | 566 | 553 |
| Five alternating pairs | 802 | 865 | 840 |
| Five simultaneous pairs | 965 | 945 | 925 |

The new worker took 0.7% longer than the previous installation for the complete solo batch. The paired ranges overlap across runs. These measurements check for regressions on this workload. They do not establish a general speedup.

- **Memory pressure.** A 25,823,805,453-byte allocation exceeded the reported capacity by 64 MiB plus 13 bytes. The worker verified every byte before and after another client took a turn.
- **Vision during rendering.** Basalt hosted Muse Glimmer with a 131,072-token context, 117,645 tokens preloaded and a 1,536 MiB reserve. ComfyUI used Qwen Image 2.1 and its default async allocator. Both runs answered the color question correctly and produced the expected latent tensor. In the first run the render finished before the reply. In the second, the reply arrived in 28.53 seconds while the original job was still active. That job finished in 60.67 seconds. A second vision request succeeded with another 3 GiB allocated. The timing of a reply relative to a short render varies.
- **Explicit recovery.** After two deliberate scheduler exits, all three CUDA workers retained their original instance IDs and verified their data in both rounds. The installed kit passed five checks with 11 switches and 72 MiB of verified readbacks.

[Recorded rounds and checks](../evidence/controller-4090.json) use the [previous response digests](../evidence/auto-execution-4090.json). Run `cargo run --locked --manifest-path runtime/Cargo.toml --example replay_execution` to check both reports offline. Linux package and simulated checkpoint tests ran in WSL. This revision still needs a native Linux GPU run.
