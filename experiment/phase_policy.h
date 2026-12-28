/* A timing hint never authorizes GPU use. Times are monotonic microseconds.
 * No process, stream or synchronization primitive belongs to this policy. */
#pragma once
#include <stdint.h>
#include "execution.h"

enum PhaseMode { PH_OFF, PH_OBSERVE, PH_ONCE, PH_DRIVER, PH_MANAGED, PH_PRESSURE };
enum PhaseOp { PH_KERNEL, PH_GRAPH, PH_UPLOAD, PH_DOWNLOAD, PH_TYPES };
enum { PH_MIN_BYTES = 8u << 20, PH_STALE = 100000, PH_UPLOAD_WAIT = 24000,
       PH_QUIET = 80000, PH_SLICE = 16000, PH_PERIOD = 250000, PH_LIMIT = 218000 };

typedef struct {
    uint64_t since, spent;
} WaitBudget;

static inline int phase_recent(uint64_t now, uint64_t at, uint64_t range) {
    return at && now >= at && now - at < range;
}

/* Charge the entire planned wait before dispatch. Retries within the
 * window share the allowance. This bounds requested delays, not time
 * Windows may spend descheduling the calling thread. */
static inline uint64_t phase_bill(WaitBudget *w, uint64_t now, uint64_t request) {
    const uint64_t period = PH_PERIOD, limit = PH_LIMIT;
    if (!now || now < w->since || !request) return 0;
    if (!w->since || now - w->since >= period)
        *w = (WaitBudget){.since = now};
    uint64_t room = w->spent < limit ? limit - w->spent : 0;
    uint64_t remaining = period - (now - w->since);
    if (room > remaining) room = remaining;
    if (request > room) request = room;
    w->spent += request;
    return request;
}

/* Pressure mode accounts in 1/125 us units. Refill continuously at
 * 109/125 of elapsed time. A fully charged bucket covers a 3.488 s
 * interactive burst at nominal timer speed. Quiet probes can only use
 * the top 12 ms, so their timing cannot exhaust the interactive reserve. */
enum { PH_UNIT = 125, PH_REFILL = 109, PH_CAP = 446464 * PH_UNIT,
       PH_PROBE_CAP = 12000 * PH_UNIT };
static inline uint64_t phase_spend(WaitBudget *w, uint64_t now, uint64_t request, int probe) {
    if (!now || now < w->since || !request || w->spent > PH_CAP) return 0;
    uint64_t elapsed = now - w->since;
    uint64_t refill = elapsed > PH_CAP / PH_REFILL ? PH_CAP : elapsed * PH_REFILL;
    w->since = now;
    w->spent = w->spent > refill ? w->spent - refill : 0;
    uint64_t limit = probe ? PH_PROBE_CAP : PH_CAP;
    uint64_t room = w->spent < limit ? (limit - w->spent) / PH_UNIT : 0;
    if (request > room) request = room;
    w->spent += request * PH_UNIT;
    return request;
}

static inline int phase_probe(int lower, int active, int copying, int enough) {
    return auto_phase_probe[facts(lower, active, copying, enough)];
}

typedef struct {
    uint64_t mean;
    unsigned seen;
} PhaseAverage;

static inline void phase_sample(PhaseAverage *a, uint64_t us) {
    if (!us || us > 1000000) return;
    a->mean = a->seen ? (3 * a->mean + us + 2) / 4 : us;
    if (a->seen < 255) ++a->seen;
}

/* Compare completed work of the same shape. Hysteresis separates
 * contention from clock jitter. A new shape needs its own baseline. */
static inline int phase_interference(PhaseAverage solo, PhaseAverage joined) {
    return solo.seen >= 4 && joined.seen >= 3 && solo.mean && solo.mean <= 1000000 &&
        joined.mean <= 1000000 && 100 * joined.mean > 115 * solo.mean;
}

static inline int phase_pace(int eligible, int fresh, int collision, int funded) {
    return auto_phase_pace[facts(eligible, fresh, collision, funded)];
}

/* An untrusted peer may suggest timing but never changes priority.
 * Only the initial upload can break a tie. Compute yields strictly
 * down the priority order, so two peers cannot wait on one another. */
static inline int phase_lower(unsigned mine, uint64_t peer, int upload) {
    return mine <= 3 && peer <= 3 &&
        auto_phase_lower[mine + 4 * (unsigned)peer + 16 * !!upload];
}

static inline int phase_stage(int parked, int charged, int complete, int safe) {
    return auto_phase_stage[facts(parked, charged, complete, safe)];
}

/* Estimate avoided transfer time per occupied MiB. A sparse shadow
 * still incurs the verification read. Compare bounded units without
 * multiplying untrusted byte counts. */
static inline uint64_t phase_value(uint64_t span, uint64_t payload, uint64_t snapshot,
                                   uint64_t save, uint64_t restore, unsigned returns) {
    if (!span || !payload || payload > span || snapshot > payload || span > (1ull << 42) ||
        save > 1000000 || restore > 1000000) return 0;
    uint64_t cost = (save * snapshot + restore * payload) / span;
    return cost * (4 + (returns > 4 ? 4 : returns));
}
