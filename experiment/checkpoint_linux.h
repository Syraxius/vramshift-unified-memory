/* Single-writer driver adapter. No seat selection, no timing policy.
 * A failure may still change driver state, so sample after each operation. */
#pragma once
#include "checkpoint.h"
typedef int (*operation)(int, void *);

static int call(unsigned i, void *arg) {
    operation fn = api[i].target;
    return fn ? fn(getpid(), arg) : 801;
}

static CheckpointState observe_checkpoint(void) {
    int value = -1;
    int rc = call(I_cuCheckpointProcessGetState, &value);
    if (rc == DEINITIALIZED) return CP_ENDED;
    if (rc || value < 0 || value > 2) return CP_UNKNOWN;
    return (CheckpointState)value;
}

typedef struct {
    CheckpointAction action;
    int busy;
} DrainResult;

static DrainResult drain_checkpoint(int invite) {
    struct { uint32_t ms, reserved; uint64_t padding[7]; } args = { .ms = 500 };
    int rc = call(I_cuCheckpointProcessLock, &args);
    CheckpointAction action = checkpoint_step(invite ? CP_OFFER : CP_DRAIN,
                                               observe_checkpoint(), 1, rc == 0);
    if (action == CP_CHECKPOINT) {
        rc = call(I_cuCheckpointProcessCheckpoint, NULL);
        action = checkpoint_step(CP_SAVE, observe_checkpoint(), 1, rc == 0);
    }
    return (DrainResult){action, rc == 600 || rc == 909};
}

/* A restore or unlock consumes this observation. Never replay an operation
 * based solely on its return code. On uncertainty the caller keeps the
 * lease and gate closed while waiting for a fresh driver observation. */
static CheckpointAction recover_checkpoint(void) {
    CheckpointAction step = checkpoint_step(CP_RECOVER, observe_checkpoint(), 1, 0);
    if (step == CP_RESTORE) {
        call(I_cuCheckpointProcessRestore, NULL);
        step = checkpoint_step(CP_RECOVER, observe_checkpoint(), 1, 0);
    }
    if (step == CP_UNLOCK) {
        call(I_cuCheckpointProcessUnlock, NULL);
        step = checkpoint_step(CP_RECOVER, observe_checkpoint(), 1, 0);
    }
    return step;
}
