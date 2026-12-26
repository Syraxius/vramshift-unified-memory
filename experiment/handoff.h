/* Platform-independent control state. Indices are audited against
   VRAMShift.Handoff by the executable trace test. No driver or clock. */
#pragma once
#include <stdint.h>
#include "automatic.h"

typedef enum {
    HS_IDLE, HS_HELD, HS_RETRY, HS_RESTORED, HS_ACTIVE, HS_DRAINED,
    HS_COPIED, HS_PARKED, HS_NATIVE, HS_COUNT
} HandPhase;
typedef enum {
    HR_ACQUIRED, HR_RESTORED, HR_PRESSURE, HR_OPENED, HR_DRAINED, HR_COPIED,
    HR_UNMAPPED, HR_RELEASED, HR_CANCELLED, HR_WITHDRAWN, HR_COUNT
} HandReceipt;
typedef enum {
    HA_ACQUIRE, HA_RESTORE, HA_ADMIT, HA_MONITOR, HA_COPY, HA_UNMAP, HA_RELEASE, HA_STOP
} HandAction;

typedef struct { HandPhase phase; uint64_t serial, epoch; } Handoff;
typedef struct { HandAction action; uint64_t serial, epoch; } Decision;

_Static_assert(sizeof auto_operations / sizeof *auto_operations == HS_COUNT, "phase count");
_Static_assert(sizeof auto_transitions / sizeof *auto_transitions == HS_COUNT * HR_COUNT,
               "receipt count");

static inline Decision decide_turn(Handoff state) {
    HandAction action = (HandAction)auto_operations[state.phase];
    return (Decision){action, state.serial, state.epoch + (action == HA_RESTORE)};
}

/* A failed or deferred effect never calls commit. A failed restore
   explicitly consumes its ticket. Never wrap either counter. */
static inline int commit_turn(Handoff *state, Decision d, HandReceipt result) {
    if ((unsigned)state->phase >= HS_COUNT || (unsigned)result >= HR_COUNT) return 0;
    Decision expected = decide_turn(*state);
    if (d.serial == UINT64_MAX || d.serial != expected.serial || d.action != expected.action ||
        d.epoch != expected.epoch || d.epoch < state->epoch) return 0;
    unsigned next = auto_transitions[state->phase * HR_COUNT + result];
    if (!next) return 0;
    *state = (Handoff){(HandPhase)(next-1), d.serial+1, d.epoch};
    return 1;
}
