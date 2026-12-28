/* A previous measured reader can use an idle interval to start its next
 * verified restore. Take a real seat and BOTH mirrored reservations for
 * the entire working set first. No speculative mapping outlives its grant.
 * The controller is the sole caller, after HA_RELEASE and before HA_ADMIT. */
#pragma once
enum { PH_PREFIX_MIB = 256, PH_STANDBY_MS = 200 };

static int phase_standby_candidate(void) {
    return phase_mode == PH_MANAGED && pair_adaptive && turns >= 2 &&
        !pending_unlock && !admission.solo && trial_ready(&admission.warm) &&
        count && charge && charge <= admission.warm.peak &&
        !held && !retained && !preloaded && !ram_mapped &&
        context && !incompatible && !captures && !backing.threshold && !remote_mode;
}

/* A busy peer is an opportunity, never evidence of free space. */
static int phase_peer_busy(void) {
    if (InterlockedCompareExchange(&ph.busy, 1, 0)) return 0;
    int active = ph.other && !ph.disabled && phase_read(&ph.other->generation) &&
        phase_recent(phase_clock(), phase_read(&ph.other->compute), PH_STALE);
    InterlockedExchange(&ph.busy, 0);
    return active;
}

static int phase_space_clear(void) {
    AutoFile ledger = AUTO_OPEN("return-space");
    int clear = window_lock(ledger, 0, auto_window_max, 0) == 1;
    window_close(&ledger);
    return clear;
}

static int phase_has_seat(void) {
    return (admission.seat == 1 || admission.seat == 2) &&
        FILE_OK(budget_locks.extent[0]) && FILE_OK(budget_locks.extent[1]) &&
        charge <= pair_stats.reserved && FILE_OK(restoring);
}

static int phase_stage_prefix(void) {
    const size_t cap = (size_t)PH_PREFIX_MIB << 20;
    size_t limit = charge < cap ? charge : cap;
    size_t sum = 0;
    int fits = 0;
    for (size_t i = 0; i < count; ++i) {
        Block *b = &blocks[i];
        if (!b->span || b->span > charge - sum || !b->request || b->request > b->span ||
            b->in_ram || b->remote || b->retirement || b->disk ||
            (shadow_bytes(b) && !b->snapshot)) return 0;
        sum += b->span;
        if (b->span <= limit) fits = 1;
    }
    if (!phase_stage(!running && !calls && !requested, phase_has_seat(),
                     sum == charge && fits, phase_standby_candidate() && !ordinary_waiter()))
        return 0;
    return preload_prefix(limit) != 0;
}

/* Return true only on actual application demand. An abandoned prefix
 * needs no save because the submission gate has never opened. */
static int phase_try_standby(void) {
    if (!phase_standby_candidate() || ordinary_waiter() || !phase_peer_busy() ||
        !acquire(lease, 0, 0)) return 0;
    if (!ordinary_waiter() && phase_space_clear()) reserve_seat(0);
    if (phase_has_seat() && probe_lock(seats[2-admission.seat], 0) == 1) {
        AcquireSRWLockExclusive(&gate);
        int staged = phase_stage_prefix();
        ReleaseSRWLockExclusive(&gate);
        if (staged) {
            U64 start = GetTickCount64();
            while (GetTickCount64() - start < PH_STANDBY_MS && !ordinary_waiter()) {
                if (WaitForSingleObject(wake, 4) == WAIT_OBJECT_0) {
                    phase_early += stats.early;
                    return 1;
                }
            }
            AcquireSRWLockExclusive(&gate);
            cancel_preload();
            ReleaseSRWLockExclusive(&gate);
        }
    }
    /* Do not block an urgent writer while keeping an idle reader. */
    while (!end_turn()) Sleep(10);
    return 0;
}
