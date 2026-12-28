/* The same drain, copy, unmap, verified restore and open transitions as an
 * explicit launch. Only the control thread acquires/releases the OS lease.
 * No command stream, borrowed handles or transport timeout in automatic mode. */
#include "auto_zero.h"
#include "auto_shadow.h"
#ifdef VRAMSHIFT_RETURN_WINDOW
#include "auto_retention.h"
#include "phase_restore.h"
#endif

#include "handoff.h"

typedef struct {
    U64 parked_at, active_since, restore_start, budget;
    int rested, active_pause;
    size_t tracked;
    const char *blocked;
} Schedule;
static Schedule schedule;

/* Withdrawal may follow a successful handoff. Release disposable host
 * shadows, but keep servicing frees of our original, still-live mappings.
 * No further lease, checkpoint or application suspension is involved. */
static void native_cleanup(void) {
    AcquireSRWLockExclusive(&heap);
    discard_shadows(blocks, count);
    ReleaseSRWLockExclusive(&heap);
    for (;;) {
        AcquireSRWLockShared(&heap);
        int pending = pending_frees != 0;
        int empty = !count;
        ReleaseSRWLockShared(&heap);
        if (empty) return;
        if (!pending) {
            WaitForSingleObject(wake, INFINITE);
            continue;
        }
        Sleep(50);
        if (!TryAcquireSRWLockExclusive(&capture_guard)) continue;
        AcquireSRWLockExclusive(&heap);
        if (pending_frees && !captures && context && real_CtxPushCurrent(context) == CUDA_SUCCESS) {
            CUcontext popped;
            retire_ready();
            real_CtxPopCurrent(&popped);
        }
        ReleaseSRWLockExclusive(&heap);
        ReleaseSRWLockExclusive(&capture_guard);
    }
}

static size_t single_capacity(void) {
    HMODULE lib = GetModuleHandleW(L"nvcuda.dll");
    typedef CUresult (CUDAAPI *CountFn)(int *);
    typedef CUresult (CUDAAPI *SizeFn)(size_t *, CUdevice);
    CountFn devices = (CountFn)(void *)GetProcAddress(lib, "cuDeviceGetCount");
    SizeFn total = (SizeFn)(void *)GetProcAddress(lib, "cuDeviceTotalMem_v2");
    int n = 0;
    size_t physical = 0;
    if (!devices || !total || devices(&n) || n != 1 || total(&physical, 0) || !physical)
        return 0;
    return physical;
}

#ifdef VRAMSHIFT_RETURN_WINDOW
/* Discover a candidate prefix while holding seat B. Only the two final
 * range locks can authorize it, even if A exits during the search. */
static uint64_t elastic_reservation(void) {
    uint64_t total = single_capacity();
    if (total <= auto_margin || total > INT64_MAX) return 0;
    AutoFile f = AUTO_OPEN("budget-forward");
    if (!FILE_OK(f)) return 0;
    uint64_t lo = 0, hi = total - auto_margin;
    while (lo < hi) {
        uint64_t mid = lo + (hi - lo) / 2;
        OVERLAPPED pos = { .Offset = (DWORD)mid, .OffsetHigh = (DWORD)(mid >> 32) };
        if (lock_extent(f, mid, 1)) {
            if (!UnlockFileEx(f, 0, 1, 0, &pos)) { lo = 0; break; }
            hi = mid;
        } else if (GetLastError() == ERROR_LOCK_VIOLATION) lo = mid + 1;
        else { lo = 0; break; }
    }
    AUTO_CLOSE(f);
    uint64_t room = elastic_room(total, lo);
    return room && reserve_pair(&budget_locks, 2, total, room) ? room : 0;
}
#endif

static int auto_supported(void) {
    size_t physical = single_capacity();
    if (!physical) return 0;
    HMODULE lib = GetModuleHandleW(L"nvcuda.dll");
    capacity = physical;
    /* Only private, linear device allocations can change physical handle.
       A multicast binding could keep another reference outside this table. */
    PFN_cuDeviceGetAttribute attribute =
        (PFN_cuDeviceGetAttribute)(void *)GetProcAddress(lib, "cuDeviceGetAttribute");
    int multicast = 1;
    private_vmm = attribute && !attribute(&multicast, CU_DEVICE_ATTRIBUTE_MULTICAST_SUPPORTED, 0)
        && !multicast;
    /* Use four copy workers with two slots each. Exact verification stays
       enabled and the upload + readback pool still fits in 32 MiB. */
    _Static_assert(TRANSFER_SLOTS == 4 && MAX_SLOTS == 8, "automatic copy lanes");
    _Static_assert(2 * MAX_SLOTS * TILE_BYTES == auto_pool_bytes, "automatic transfer budget");
#ifdef VRAMSHIFT_RETURN_WINDOW
    split_allocations = 1;
#endif
    fast_save = 1;
    prefetch_banks = 1;
    chunk_bytes = TILE_BYTES;
    return 1;
}

static int observe_restore(RestoreSample *out) {
    CUcontext popped;
    if (!context || real_CtxPushCurrent(context) != CUDA_SUCCESS) return 0;
    CUresult rc = real_MemGetInfo(&out->available, &out->total);
    CUDA(real_CtxPopCurrent(&popped));
    return popped == context && rc == CUDA_SUCCESS;
}

static void reopen_idle_windows(void) {
    if (count) {
        CUcontext popped;
        CUDA(real_CtxPopCurrent(&popped));
        if (popped != context) fault("idle-context", -1);
    }
    running = 1;
    WakeAllConditionVariable(&changed);
}

/* Called immediately after try_pause with the admission gate closed.
 * No host reservation, copy or unmap is needed for the preflight. */
static int probe_idle_windows(void) {
    if (admission.initial_idle.tried || !first_writer()) return 0;
    if (GetTickCount64()-schedule.active_since+auto_quiet_ms >= quantum) return 0;
    WarmSample early = {0};
    size_t available = 0, total = 0;
    int quiet = GetTickCount64() - last >= auto_idle_ms[0];
    if (count && quiet && real_MemGetInfo(&available, &total) == CUDA_SUCCESS)
        observe_warm(&early, total, available, charge);
    if (!begin_idle_probe(&admission.initial_idle, early, 1, quiet, submissions, GetTickCount64())) return 0;
    reopen_idle_windows();
    return 1;
}

/* Observe the live grant until a drain or withdrawal is due. The
 * controller remains the sole status writer, even on memory pressure. */
static int await_handoff(void) {
    size_t reported = SIZE_MAX;
    unsigned previous_memory = MEM_NONE;
#ifndef VRAMSHIFT_RETURN_WINDOW
    schedule.budget = quantum;
#endif
    int cached = turns > 1;
    for (;;) {
#ifdef VRAMSHIFT_RETURN_WINDOW
        Sleep(window_fast ? 15 : 50);
#else
        Sleep(50);
#endif
#ifdef VRAMSHIFT_FIXED_INPUT
        fixed_release();
#endif
        if (incompatible) return 0;
        if (TryAcquireSRWLockShared(&heap)) {
            size_t used = bytes >> 20;
            ReleaseSRWLockShared(&heap);
            unsigned memory = recovery_result();
            if (reported != used || memory != previous_memory) {
                schedule.tracked = used;
                publish_state("active", used, schedule.blocked ? schedule.blocked : "-");
            }
            previous_memory = memory;
            reported = used;
        }
        /* During runtime initialization the GPU can be quiet while the
           loader is still on the CPU. Do not spend a standby probe
           until the heap has a measurable working set. */
        int regular = ordinary_waiter();
        int interest_now = reported != SIZE_MAX && reported && joining();
        int waiting = regular || interest_now;
        if (cached && auto_trim[1 + 2 * !waiting +
                4 * (GetTickCount64() - schedule.active_since >= auto_cache_ms)] &&
            TryAcquireSRWLockExclusive(&heap)) {
            /* The control thread is the only phase writer. Keep the
               active app's heap stable while retiring idle copies. */
            discard_shadows(blocks, count);
            cached = 0;
            ReleaseSRWLockExclusive(&heap);
        }
        /* An app can free its last tensor and stay open indefinitely.
           Retire completed frees even if there is no next allocation.
           Inspect heap state only after the last admitted call left. */
        if (!waiting) {
            if (schedule.blocked) {
                schedule.blocked = NULL;
                show_state("active", schedule.tracked);
            }
            AcquireSRWLockExclusive(&gate);
#ifdef VRAMSHIFT_RETURN_WINDOW
            int expire = host_stage && GetTickCount64() - host_time >= auto_window_ttl;
#else
            int expire = 0;
#endif
            if (!calls && (pending_frees || expire) &&
                GetTickCount64() - last >= auto_idle_ms[0] && try_pause()) {
#ifdef VRAMSHIFT_RETURN_WINDOW
                if (expire) window_retire();
#endif
                reopen_idle_windows();
            }
            admission.initial_idle.sample = (WarmSample){0};
            /* Only this thread writes sample. Serialize cancellation
               with the growth latch under the admission gate. */
            if (admission.active_probe.sample.peak) admission.active_probe = (ActiveProbe){0};
            ReleaseSRWLockExclusive(&gate);
            continue;
        }
        AcquireSRWLockExclusive(&gate);
        U64 now = GetTickCount64();
#ifdef VRAMSHIFT_RETURN_WINDOW
        U64 restore = schedule.active_since - schedule.restore_start;
        int guard = window_protect(window_fast, quantum, restore);
        U64 grace = pair_elastic && regular && quantum == auto_quantum[2] ?
            elastic_grace(restore) : restore;
        int idle = !calls && window_quiet(guard, now-schedule.active_since, now-last, schedule.rested, grace);
#else
        int idle = !calls && now - last >= auto_idle_ms[2 * schedule.rested];
#endif
        int due = handoff_due(regular, interest_now, idle, now,
                              now - schedule.active_since >= schedule.budget, 0, &schedule.active_pause);
#ifdef VRAMSHIFT_RETURN_WINDOW
        if (elastic_defer(FILE_OK(pressure_claim), pressure_since, now, quantum)) due = 0;
#endif
        ReleaseSRWLockExclusive(&gate);
        if (due) return 1;
    }
}

static void await_demand(void) {
    if (!turns) show_state("ready", 0);
#ifdef VRAMSHIFT_RETURN_WINDOW
    int woke = phase_standby_candidate() && WaitForSingleObject(wake, 20) == WAIT_OBJECT_0;
    if (!woke && phase_try_standby()) {
        schedule.rested = GetTickCount64() - schedule.parked_at >= auto_quiet_ms;
        withdraw_interest();
        return;
    }
    while (!woke) {
        DWORD wait = retained ? 16 : host_stage && !host_used ? auto_window_ttl : INFINITE;
        if (WaitForSingleObject(wake, wait) != WAIT_TIMEOUT) break;
        window_service(0);
        if (GetTickCount64() - host_time >= auto_window_ttl) window_retire();
    }
#else
    WaitForSingleObject(wake, INFINITE);
#endif
    if (turns) {
        U64 elapsed = GetTickCount64() - schedule.parked_at;
        schedule.rested = elapsed >= auto_quiet_ms;
        if (elapsed < 20) Sleep(20 - (DWORD)elapsed);
    }
    show_state("waiting", bytes >> 20);
#ifdef VRAMSHIFT_RETURN_WINDOW
    window_announce();
#endif
    while (!take_turn()) {
        publish_state("waiting", bytes >> 20, pending_unlock ? "unlock" : "acquire");
        Sleep(100);
    }
}

static void release_parked(void) {
    signal_interest(&admission.warm);
    while (!end_turn()) {
        publish_state("saving", bytes >> 20, "unlock");
        Sleep(100);
    }
    schedule.parked_at = GetTickCount64();
#ifdef VRAMSHIFT_RETURN_WINDOW
    window_prepare();
#endif
}

static void withdraw_active(void) {
    for (;;) {
        AcquireSRWLockExclusive(&gate);
        int left = leave_managed_turn(1, running, incompatible, 0);
        if (left) WakeAllConditionVariable(&changed);
        ReleaseSRWLockExclusive(&gate);
        if (left) return;
        publish_state("resident", 0, "unlock");
        Sleep(100);
    }
}

static void confirm(Handoff *s, Decision d, HandReceipt r) {
    if (!commit_turn(s, d, r)) fault("automatic-receipt", r);
}

static DWORD automatic_loop(void) {
    Handoff s = {0};
    for (;;) {
        Decision d = decide_turn(s);
        if (d.serial == UINT64_MAX || d.epoch < s.epoch) fault("automatic-counter", -1);
        switch (d.action) {
        case HA_ACQUIRE:
            await_demand();
            confirm(&s, d, HR_ACQUIRED);
            break;
        case HA_RESTORE: {
            int retry = s.phase == HS_RETRY;
            if (!turns && !retry && !auto_supported()) {
                hold_residency("automatic mode needs one visible GPU");
                while (!end_turn()) {
                    publish_state("resident", 0, "unlock");
                    Sleep(100);
                }
                confirm(&s, d, HR_CANCELLED);
                AcquireSRWLockExclusive(&gate);
                running = 1;
                WakeAllConditionVariable(&changed);
                ReleaseSRWLockExclusive(&gate);
                break;
            }
#ifdef VRAMSHIFT_RETURN_WINDOW
            window_admit(retry);
#endif
            if (retry) {
                room_for_growth();
                show_state("retrying", bytes >> 20);
                Sleep(500);
            }
            show_state("restoring", bytes >> 20);
            schedule.restore_start = GetTickCount64();
            Outcome out = execute(retry ? RETRY : PARKED, (Command){CMD_RESTORE, d.epoch, 0});
#ifdef VRAMSHIFT_RETURN_WINDOW
            if (!retry && out.phase == RESTORED) window_measure(0, schedule.restore_start);
#endif
            confirm(&s, d, out.phase == RESTORED ? HR_RESTORED : HR_PRESSURE);
            break;
        }
        case HA_ADMIT: {
#ifdef VRAMSHIFT_RETURN_WINDOW
            window_detach();
#endif
            finish_admission();
            size_t tracked = bytes >> 20;
            if (execute(RESTORED, (Command){CMD_OPEN, d.epoch, 0}).phase != ACTIVE)
                fault("automatic-open", -1);
            confirm(&s, d, HR_OPENED);
            ++turns;
            schedule.active_since = GetTickCount64();
#ifdef VRAMSHIFT_RETURN_WINDOW
            schedule.budget = window_turn(window_fast, quantum, schedule.active_since - schedule.restore_start);
#endif
            schedule.tracked = tracked;
            schedule.blocked = NULL;
            show_state("active", tracked);
            break;
        }
        case HA_MONITOR: {
            if (!await_handoff()) {
                withdraw_active();
                confirm(&s, d, HR_WITHDRAWN);
                break;
            }
            Outcome out = execute(ACTIVE, (Command){CMD_PAUSE, d.epoch, 0});
            if (out.phase == DRAINED) confirm(&s, d, HR_DRAINED);
            else if (out.effect == HOST_PRESSURE || out.effect == BUSY_GATE) {
                schedule.blocked = out.effect == HOST_PRESSURE ? "host_memory" : "fence";
                publish_state("active", schedule.tracked, schedule.blocked);
                if (out.effect == HOST_PRESSURE) Sleep(500);
            }
            break;
        }
        case HA_COPY:
            show_state("saving", bytes >> 20);
#ifdef VRAMSHIFT_RETURN_WINDOW
            U64 save_started = phase_mode == PH_MANAGED ? GetTickCount64() : 0;
#endif
            if (execute(DRAINED, (Command){CMD_COPY, d.epoch, 0}).phase != COPIED)
                fault("automatic-copy", -1);
#ifdef VRAMSHIFT_RETURN_WINDOW
            window_measure(1, save_started);
#endif
            confirm(&s, d, HR_COPIED);
            break;
        case HA_UNMAP:
            if (execute(COPIED, (Command){CMD_UNMAP, d.epoch, 0}).phase != PARKED)
                fault("automatic-unmap", -1);
            confirm(&s, d, HR_UNMAPPED);
            break;
        case HA_RELEASE:
            release_parked();
            confirm(&s, d, HR_RELEASED);
            show_state("parked", bytes >> 20);
            break;
        case HA_STOP:
            show_state("bypassed", 0);
            native_cleanup();
            return 0;
        }
    }
}
