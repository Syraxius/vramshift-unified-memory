/* Pure policy. The driver adapter normalizes CUDA process states before
 * indexing this table. A future driver state never authorizes a change. */
#pragma once
#include "automatic.h"

typedef enum { CP_DRAIN, CP_OFFER, CP_SAVE, CP_RECOVER } CheckpointPhase;
typedef enum { CP_RUNNING, CP_LOCKED, CP_PARKED, CP_UNKNOWN, CP_ENDED } CheckpointState;
typedef enum {
    CP_HOLD, CP_CHECKPOINT, CP_INVITE, CP_RELEASE, CP_RESTORE, CP_UNLOCK, CP_ADMIT, CP_FINISH
} CheckpointAction;

static inline CheckpointAction checkpoint_step(CheckpointPhase phase,
        CheckpointState status, int owner, int ack) {
    if ((unsigned)phase > CP_RECOVER || (unsigned)status > CP_ENDED) return CP_HOLD;
    return (CheckpointAction)auto_checkpoint_step[20u * phase + 4u * status + 2u * !!owner + !!ack];
}
