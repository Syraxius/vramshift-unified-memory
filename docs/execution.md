# Execution model

The application owns its CUDA context, addresses and stream order. VRAMShift owns admission to intercepted operations, its private mappings and the decision to yield. The driver owns physical allocation and completion. A memory reading is an observation. Only a successful mapping supplies backing.

See [the controller loops](controller-refactor.md#automatic-sharing-inside-a-windows-process) for the component boundaries, handoff sequence and [where to add an algorithm](controller-refactor.md#adding-an-algorithm).

## Automatic sharing in the source

<picture>
  <source media="(max-width: 600px)" srcset="media/architecture-compact.svg">
  <img src="media/architecture.svg" alt="Each CUDA process makes admission decisions locally. Windows and Linux use different driver operations to switch workloads. Workers confirm the result before resuming and publish status for the desktop and CLI.">
</picture>

At build time, [Lean generates the decision tables](../experiment/Automatic.lean) for [memory reservations](../VRAMShift/PairBudget.lean), [Windows handoffs](../VRAMShift/Handoff.lean) and [Linux checkpoints](../VRAMShift/Checkpoint.lean). The native workers read these tables locally. A CUDA call does not need a round trip to the desktop or a running Lean interpreter.

For example, suppose a language model requests the GPU during a render.

1. **Check capacity.** The [admission code](../experiment/auto_native.h) checks demand and [shared reservations](../experiment/pair_budget.h). If both working sets qualify, the apps can stay active together.
2. **Switch when needed.** At a safe boundary the [Windows worker](../experiment/auto_windows.h) can [save and remap tracked memory](../experiment/live_windows.c). The [Linux worker](../experiment/auto_linux.c) uses [driver checkpoints](../experiment/checkpoint_linux.h) on supported systems.
3. **Confirm the result.** Windows checks the [operation and its receipt](../experiment/handoff.h). Linux reads the process state back from the driver. An unconfirmed transfer cannot authorize reuse of the GPU reservation.
4. **Report progress.** The [Rust controller](../runtime/src/automatic.rs) reads [worker status](../experiment/auto_status.h) for the CLI and desktop. A user can distinguish waiting for a turn from waiting for memory.

## Deciding whether two workers can stay active

The default policy assigns a fixed share to each worker. The [v1 experiment](experiments/57-residency.md#what-the-worker-can-establish) allows unequal shares within the same safety margin. [Lean](../VRAMShift/PairBudget.lean) specifies the budget. The [native worker](../experiment/auto_native.h) checks eligibility and the [platform locks](../experiment/pair_budget.h) enforce the two reservations. If either reservation fails, a worker must obtain exclusive access before proceeding. Growth beyond the reservation requires another admission decision.

## Trace a request from the outside in

| User requirement | Decision | Evidence the adapter must supply |
| --- | --- | --- |
| Continue the same job | Grant, drain, save, restore, reopen | Current owner, quiescent context, complete backing, successful restore |
| Run a larger working set | Place each private span on the device or in accessible host memory | Physical limits, rounded width, successful allocation, map and access checks |
| Answer a memory preflight | Query, consolidate shared seats, recall idle caches, relocate private spans | A fresh driver result after every change |
| Keep a fitting job fast | Skip all pressure actions on a healthy sample. Pay back temporary loans at a real free | Actual free bytes, live charge and watermark |
| Serve another job | Spend only reserved scratch or require exclusive growth. Share only after stable observations | Two distinct OS seats, usable capacity, observed peaks and a reserve |
| Survive a fault | Keep the original backing through installation. Roll back or stay closed | Driver status and accessible original address |

A request can fail before an allocation. An engine may ask how much VRAM is free and decline to submit anything. The query path is therefore a first-class part of admission. The worker cannot infer an arbitrary future request size from a query. It uses the same reserve as the scheduler and never adds expected reclamation to the answer.

## Build the guarantees from the inside out

1. **Capacity and identity.** A mapping has an address, owner, extent and contents. Logical bytes include both device and host mappings. Resident device charge excludes only confirmed host mappings. Small native allocations and third-party bytes remain visible through the driver reading.
2. **Transactions.** A failed partial allocation publishes no address. For a live move the worker retains the old handle, prepares an accessible target, copies and compares the payload, and installs the new handle at the old address. A failed install must restore the old view before reopening. No pointer changes hands based on a timeout.
3. **Bounded work.** A preflight can attempt each recovery stage once. The byte budget includes delayed accounting. Every successful relocation consumes budget even if the next driver reading is worse. Capacity is sampled again after each move. Returning a loan also spends a fixed initial budget.
4. **Scheduling.** A client waiting for both seats must first leave its reader section. No caller is admitted during an incomplete restore. Growth beyond a shared allocation allowance invalidates eligibility for shared work. No optimization grants a lease or bypasses a CUDA fence.
5. **Cost and evidence.** Optimize the number of remaps and then bytes for a fixed set of eligible spans. Replan when the driver changes the problem. Compare the running worker against direct CUDA with identical inputs and check every output. A lower bound in a model applies only to its stated cost and assumptions.

## Platform interfaces

The shared [decision layer](../experiment/execution.h) takes observations and returns actions. It owns no CUDA context, OS lock or timer. [Lean generates](../experiment/Automatic.lean) the decision tables, and `check.sh` checks their contents. [The common worker](../experiment/auto_native.h) serializes scratch reservations and combines demand with the current turn. Each adapter supplies its own locks and physical operations.

| Contract | Windows adapter | Linux adapter |
| --- | --- | --- |
| Enter a call, fund growth or wait outside the reader section | [begin_observed](../experiment/live_windows.c) | [enter_driver](../experiment/linux_gate.h) |
| Consume only supported low-memory actions with `next_query` | Consolidate, recall optional caches, then try [live relocation](../experiment/pressure_active.h) | Consolidate if shared, then repeat the original driver query |
| Supply physical backing before publishing a pointer | [Private spans and host access](../experiment/pressure_map.h) for eligible calls | CUDA driver allocation |
| Yield only after confirmed save, admit only after successful restoration | [Windows worker](../experiment/auto_windows.h) records phase and ownership | [Linux worker](../experiment/auto_linux.c) checks driver process state |
| Decide when to yield | `handoff_due` with the Windows [return window](../experiment/auto_window_policy.h) | `handoff_due` with the Linux quantum and drain state |

To replace a checkpoint adapter, translate the backend's observed completion into the same ownership facts. A timeout, failed restore or contradictory receipt cannot authorize release or reopening. A backend without active relocation leaves that action out of its query mask. Do not wait for another owner while holding the reader count needed for that owner's save. Run [policy tests](../tests/execution_stub.c), [simulated Linux calls](v1.md#what-moved) and an actual save, restore and byte check on the target driver. An unsupported checkpoint result leaves that hardware check outstanding.

## Proof dependencies and cost

| Question | Machine-checked result | What has to be true outside Lean |
| --- | --- | --- |
| Can a partial reservation escape? | [Admission.exact_fit, committed, rollback](../VRAMShift/Admission.lean) cover all ordered prefixes, including mixed host and device spans. | Every extent represents a real map and access result. The allocator keeps partial state private and undoes it on error. |
| Can a move lose data? | [Pressure.reopened_preserves](../VRAMShift/Pressure.lean) composes through [Execution.unchanged](../VRAMShift/Execution.lean) for arbitrarily many visible transitions. | The fence covers every writer. The copy comparison reads the actual bytes. Restoring the original handle restores access. |
| Can recovery keep moving memory indefinitely? | [Execution.consume, bounded, safe_reply](../VRAMShift/Execution.lean) bound actions and bytes. Reaching the target requires enough eligible capacity, measured progress within the loss bound and a completed recovery. | Calls can return errors. External allocations can consume the apparent gain. CUDA's latest reading decides the answer. |
| Does the recovered reserve cover the reported image encoder? | [Admission.threshold and vision](../VRAMShift/Admission.lean) cover the full 539 MiB size bucket plus the engine's 1,536 MiB guard. The measured device capacity gives a 2,457.5 MiB target. | The worker reaches its target or spends its full byte budget with at most 1 GiB of delayed or lost gain. If neither holds, the reading can still be low. |
| Can two clients spend the same headroom? | [Execution.joint, release, admit, deadline](../VRAMShift/Execution.lean) combine host accounting, scratch histories, ownership and the decision deadline. [SmallAlloc.capacity](../VRAMShift/SmallAlloc.lean) bounds native payload slots separately. | Distinct OS leases, valid peak measurements and serialized debits. Actual save time includes waiting for a safe point. |

The [planner](../experiment/cover.h) considers whole mappings, each at most once, in a window of up to 16,384 CUDA granules. For a fixed candidate set and a reachable deficit, [Cover.optimum](../VRAMShift/Cover.lean) minimizes the number of moves, breaking ties by volume. If no plan fits the window, the worker attempts a reachable partial total. It executes one move and replans from a fresh observation. A healthy query skips the planner.

Suppose each transaction costs **F** and copying and checking a granule costs **R**. If a plan needs **N** granules and the selected cover moves **Q** in **K** transactions, every feasible plan costs at least **K × F + N × R**. The difference from this bound is **(Q − N) × R**. For positive demand the excess volume is smaller than the largest eligible mapping. If **F ≥ (Q − N) × R**, no alternative can do better in this model. Lean checks these statements in `work_bounds`, `excess` and `least_work`. A fresh driver reading can change the next problem. Host bandwidth, scheduling delays, kernel times and application throughput remain [measurements](experiments/56-execution.md).

## Trust boundary

The automatic workers share policy. Windows implements private CUDA virtual memory mappings and Linux uses the driver checkpoint interface for process handoff. The Linux worker cannot use the Windows private backing mechanism. Native pool pages, caller-owned aliases and unsupported capture or peer access have separate ownership rules. The explicit launcher uses its own supervisor and is outside the automatic worker protocol.

Lean checks the policy and its assumptions. Native tests check the translation and exercise failed driver operations. Hardware tests check addresses, bytes, real transfers, outputs and elapsed times. None of these checks alone proves the driver, the OS scheduler, the hook coverage of an unknown library, or a universal wall-clock speedup.

If a live replacement fails, the worker attempts to reinstall the original mapping. If the driver rejects both the new mapping and rollback, the Windows fault handler terminates that process. Returning an inaccessible application pointer could corrupt subsequent work. [Fault injection](../tests/pressure_stub.c) exercises both outcomes.
