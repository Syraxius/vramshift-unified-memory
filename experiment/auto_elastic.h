/* Capacity arithmetic for a fresh second worker. Sizes are bytes unless
 * stated otherwise. Lock possession and a live driver observation are
 * independent requirements. Never add expected frees to either one. */
#pragma once
#include <stdint.h>
#include "execution.h"
#include "auto_window_policy.h"

static inline uint64_t elastic_room(uint64_t total, uint64_t resident) {
    if (total > INT64_MAX || total <= auto_margin || !resident ||
        resident > (total - auto_margin) / 2) return 0;
    return total - auto_margin - resident;
}

static inline int elastic_fits(uint64_t room, uint64_t tracked, uint64_t pool,
                               uint64_t free_now, uint64_t n, uint64_t gran) {
    int valid = n && gran && n <= UINT64_MAX - (gran - 1);
    uint64_t span = valid ? ((n + (gran - 1)) / gran) * gran : 0;
    int ledger = tracked <= room && pool <= room - tracked;
    return auto_elastic[facts(valid, ledger, ledger && span <= room - tracked - pool,
                              free_now >= auto_margin && span <= free_now - auto_margin)];
}

/* Bound the extra native scratch by both the device size and an absolute
 * ceiling. Larger, long-lived tensors remain eligible for a checkpoint. */
static inline int elastic_pool_fits(uint64_t total, uint64_t used, uint64_t n) {
    uint64_t cap = total / auto_pool_divisor;
    if (cap > auto_pool_scale * auto_pool_limit) cap = auto_pool_scale * auto_pool_limit;
    return n >= auto_async_min && n < auto_pool_scale * auto_pool_request &&
        n <= cap && used <= cap - n;
}

static inline int elastic_defer(int claimant, uint64_t since, uint64_t now, uint64_t quantum) {
    return claimant && now >= since && now - since < quantum;
}

/* Keep the protected start and the regular idle floor. A waiting peer
 * need not spend a second long copy penalty on a quiet interactive turn. */
static inline uint64_t elastic_grace(uint64_t restore) {
    uint64_t cap = auto_window_start * auto_window_gap_div;
    return restore < cap ? restore : cap;
}

/* A checkpoint is indivisible on Linux. Keep the native idle rule on
 * initial admission. Protect the first burst after a measured restore. */
static inline int linux_quiet(unsigned base, uint64_t restore, uint64_t age,
                              uint64_t quiet, int rested, int expedited) {
    if (!restore || !window_protect(1, base, restore))
        return quiet >= auto_idle_ms[1 + 2 * !!rested];
    uint64_t gap = expedited && base == auto_quantum[2] ? elastic_grace(restore) : restore;
    return window_quiet(1, age, quiet, rested, gap);
}

/* Small, measured returning workers do not need the burst allowance
 * used for large and fluctuating heaps. Include a fresh scratch budget.
 * A later allocation exceeding this hint still recalls retained pages. */
static inline uint64_t elastic_hint(uint64_t limit, uint64_t peak, uint64_t current) {
    if (limit > auto_window_max || !peak || peak > limit / 3 ||
        !current || current < peak - peak / 2 || current > peak) return 0;
    uint64_t extra = auto_scratch_cap >> 20;
    return extra < limit - peak ? peak + extra : 0;
}

/* Preserve the existing one-eighth safety cushion. A small returning
 * worker can leave the entire outgoing heap in place when there is room. */
static inline uint64_t elastic_keep(uint64_t limit, uint64_t mine, uint64_t other) {
    if (limit > auto_window_max || !mine || mine >= limit || !other || other >= limit)
        return 0;
    uint64_t room = limit - other;
    uint64_t bound = window_keep_limit(room);
    return mine < bound ? mine : bound;
}
