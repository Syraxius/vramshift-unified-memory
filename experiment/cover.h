/* Finite cover for private VMM mappings. Units are CUDA granules.
 * cost[q] is VRAMShift.Cover.cost for the rows seen so far. Walk q
 * backwards so a source column cannot contain the current mapping.
 * Replan after each physical change. Only the next row is needed. */
#pragma once
#include <stdint.h>
#include <stddef.h>
#include <string.h>
#include <limits.h>

#define COVER_LIMIT 16384u
typedef struct {
    uint16_t moves, row;
} CoverCell;
typedef struct {
    CoverCell cost[COVER_LIMIT+1];
    unsigned credit, high;
} CoverPlan;
typedef struct {
    unsigned units, moves, row;
} CoverChoice;

static inline void cover_start(CoverPlan *plan, uint64_t credit) {
    plan->credit = credit < COVER_LIMIT ? (unsigned)credit : COVER_LIMIT;
    plan->high = 0;
    memset(plan->cost, 0xff, (plan->credit + 1) * sizeof(CoverCell));
    plan->cost[0].moves = 0;
}

static inline void cover_add(CoverPlan *plan, uint64_t units, unsigned row) {
    if (!units || units > plan->credit || row >= UINT16_MAX) return;
    unsigned n = (unsigned)units;
    plan->high += n;
    if (plan->high > plan->credit) plan->high = plan->credit;
    for (unsigned q = plan->high; q >= n; --q) {
        unsigned prev = plan->cost[q-n].moves;
        if (prev + 1 < plan->cost[q].moves)
            plan->cost[q] = (CoverCell){ (uint16_t)(prev + 1), (uint16_t)row };
    }
}

/* Ascending totals break ties by volume. With insufficient credit take
 * the largest reachable partial sum. Promotion always uses that mode.
 * The bound applies to one planning round, including on very large GPUs. */
static inline CoverChoice cover_pick(const CoverPlan *plan, uint64_t need) {
    unsigned best = 0;
    if (need && need <= plan->high) {
        unsigned least = UINT16_MAX;
        for (unsigned q = (unsigned)need; q <= plan->high; ++q) {
            if (plan->cost[q].moves < least) {
                best = q;
                least = plan->cost[q].moves;
            }
        }
    }
    if (!best && need) {
        best = plan->high;
        while (best && plan->cost[best].moves == UINT16_MAX) --best;
    }
    return (CoverChoice){ best, plan->cost[best].moves, plan->cost[best].row };
}
