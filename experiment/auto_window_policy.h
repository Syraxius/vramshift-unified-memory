/* Capacity is expressed in complete MiB. Round reservations up, the
 * device down. A historical peak is a hint, never a grant. */
#pragma once
#include "automatic.h"

static inline uint64_t window_mib(uint64_t bytes) {
    return (bytes >> 20) + !!(bytes & 1048575u);
}

static inline uint64_t window_limit(uint64_t total) {
    uint64_t mib = total >> 20;
    if (mib > auto_window_max || mib <= auto_window_floor) return 0;
    uint64_t reserve = (mib + auto_window_div - 1) / auto_window_div;
    if (reserve < auto_window_floor) reserve = auto_window_floor;
    return mib - reserve;
}

/* Reuse the same device reserve as the return window. A caller might
 * reject the workload based solely on this query, before any allocation. */
static inline int window_low(uint64_t free_bytes, uint64_t total) {
    uint64_t limit = window_limit(total);
    return limit && free_bytes < total - (limit << 20);
}

/* Smaller clients have their own shared-seat protocol. An unknown or
 * over-budget peer always gets the original full save. */
static inline int window_large(uint64_t limit, uint64_t peak) {
    return limit <= auto_window_max && peak > limit / 2 && peak < limit;
}

/* An allocator may release its scratch arena between requests.
 * Hold growth credit for a burst, even if the first peak was smaller. */
static inline uint64_t window_request(uint64_t limit, uint64_t peak) {
    if (!limit || limit > auto_window_max || peak <= limit / 3 || peak >= limit) return 0;
    uint64_t burst = (5 * limit + 7) / 8;
    return peak > burst ? peak : burst;
}

/* A retained suffix still spends a separate return-window reservation.
 * Never combine it with a pair grant. A large fully parked client may
 * qualify on measured demand. Reject a transiently released arena. */
static inline int window_blocks_pair(int adaptive_mode, int retained_mapping,
                                      uint64_t limit, uint64_t high, uint64_t now) {
    uint64_t peak = window_mib(high);
    return retained_mapping || (!adaptive_mode && window_large(limit, peak)) ||
        (window_request(limit, peak) && now < high / 2);
}

static inline uint64_t window_room(uint64_t limit, uint64_t mine, uint64_t other) {
    return window_large(limit, mine) && window_large(limit, other) ? limit - other : 0;
}

/* Save an extra eighth of the unused room for transient driver and
 * desktop allocations. This reduces both the lock and the span budget. */
static inline uint64_t window_keep_limit(uint64_t room) {
    if (room > auto_window_max) return 0;
    return room - (room + 7) / 8;
}

static inline uint64_t window_credit(uint64_t free_ram, uint64_t free_commit) {
    uint64_t spare = free_ram < free_commit ? free_ram : free_commit;
    uint64_t part = spare / auto_window_host_div;
    return part < auto_window_pin ? part : auto_window_pin;
}

static inline int window_fits(uint64_t allowance, uint64_t used, uint64_t added) {
    return added && used <= allowance && added <= allowance - used;
}

/* After a costly restore, a short CPU gap between CUDA submissions can
 * otherwise force a second round trip during a single request. */
static inline int window_protect(int fast, unsigned base, uint64_t restore) {
    return fast && (base == auto_quantum[2] ||
                    (base == auto_quantum[1] && restore >= auto_window_start));
}

/* Spend at most half a quantum extra once, only while still busy. */
static inline uint64_t window_turn(int fast, unsigned base, uint64_t restore) {
    if (!window_protect(fast, base, restore)) return base;
    uint64_t cap = base / 2;
    return base + (restore >= (cap + 1) / 2 ? cap : 2 * restore);
}

static inline int window_quiet(int guard, uint64_t age, uint64_t quiet, int rested, uint64_t restore) {
    if (guard && age < auto_window_start) return 0;
    if (guard && quiet < auto_window_gap && quiet < restore / auto_window_gap_div) return 0;
    return quiet >= auto_idle_ms[!guard && rested ? 2 : 0];
}
