/* Shared automatic execution policy. No locks, clocks or CUDA calls.
 * Inputs are facts observed by the adapters. All decisions come from
 * VRAMShift.Execution, generated and diffed by check.sh. */
#pragma once
#include "automatic.h"

typedef enum { HOLD, RELEASE_OWNER, OPEN_OWNER } Authority;
typedef enum { REPORT = 0, CONSOLIDATE = 1, RECALL = 2, RELOCATE = 4 } QueryStep;

static inline unsigned facts(int a, int b, int c, int d) {
    return !!a + 2u*!!b + 4u*!!c + 8u*!!d;
}

static inline Authority authority(int owned, int parked, int restored, int uncertain) {
    return (Authority)auto_authority[facts(owned, parked, restored, uncertain)];
}

/* On a sufficient or failed observation there is no next action.
 * Consume before calling any adapter, including when it cannot proceed. */
static inline QueryStep next_query(unsigned *pending, int low) {
    unsigned step = auto_preflight[!!low + 2u*(*pending & 7u)];
    *pending &= ~step;
    return (QueryStep)step;
}

static inline int needs_funding(int growth, int recheck, int shared, int paid) {
    return auto_fund[facts(growth, recheck, shared, paid)];
}

static inline int may_move(int private_span, int same, int independent, int available) {
    return auto_pressure_move[facts(private_span, same, independent, available)];
}

static inline int switch_due(int regular, int interested, int elapsed, int idle,
                             int probe, int sampling, int draining) {
    int due = auto_demand_due[facts(regular, interested, elapsed, idle)];
    return auto_switch_due[facts(regular, probe || (!sampling && due), due, draining)];
}
