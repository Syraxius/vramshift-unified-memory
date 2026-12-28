/* Local history and the shared, address-free timing channel. */
#pragma once
typedef struct {
    PhaseWord seen, compute, priority, slow, copy, generation;
} PhasePulse;
typedef struct {
    PhasePulse side[2];
    PhaseWord uploading;
} PhaseChannel;

typedef struct {
    uintptr_t shape;
    CUstream stream;
    PhaseAverage alone, together;
} PhaseHistory;

static struct {
    PhaseBusy busy;
    CUcontext context;
    PhaseChannel *channel;
    PhasePulse *me, *other;
    uint64_t hz, side, last_upload, last_status;
    uint64_t generation, peer, marker_at, claim, last_sample, last_compute, previous_compute;
    uintptr_t marker_shape;
    CUstream marker_stream;
    int disabled, priority, marked, joined, peer_compute;
    WaitBudget budget;
    struct {
        CUstream stream;
        uint64_t thread;
        unsigned samples;
    } lead;
    PhaseHistory graph[8];
    CUevent marker;
    PhaseTimer timer;
    AutoFile slot;
} ph;
