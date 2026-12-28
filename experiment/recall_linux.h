/* Optional first-use migration of one dense, globally attached managed
 * region. The address stays private to this process. No allocator changes,
 * host reads, persistent advice, background stream or CUDA synchronization.
 * The timing channel only indicates contention. It supplies no address. */
#pragma once
#include "recall_policy.h"

enum { RECALL_SLOTS = 8, ATTACH_GLOBAL = 1, ATTR_CONCURRENT_MANAGED = 89,
       POINTER_CONTEXT = 1, POINTER_BUFFER_ID = 7, POINTER_MANAGED = 8 };
typedef struct {
    W base, bytes, id;
    P context;
    UploadCoverage upload;
} RecallRange;

static struct {
    pthread_mutex_t lock;
    RecallRange ranges[RECALL_SLOTS];
    int disabled;
} recall = { .lock = PTHREAD_MUTEX_INITIALIZER };

/* No scheduler lock is held while waiting for this mutex or calling CUDA.
 * A free racing a hint must retire its record before entering the driver.
 * When an app chooses its own migration policy, stop suggesting placement. */
static void recall_retire(unsigned index, W address) {
    pthread_mutex_lock(&recall.lock);
    if (index == I_cuMemFree || index == I_cuMemFree_v2 ||
        index == I_cuMemFreeAsync || index == I_cuMemFreeAsync_ptsz) {
        for (unsigned i=0; i<RECALL_SLOTS; ++i)
            if (recall.ranges[i].base == address) recall.ranges[i] = (RecallRange){0};
    } else {
        memset(recall.ranges, 0, sizeof recall.ranges);
        recall.disabled = 1;
    }
    pthread_mutex_unlock(&recall.lock);
}

static int recall_identity(W base, P ctx, W *id) {
    int (*query)(U, P, P, W) = api[I_cuPointerGetAttributes].target;
    int is_managed = 0;
    P owner = NULL;
    U keys[] = { POINTER_CONTEXT, POINTER_BUFFER_ID, POINTER_MANAGED };
    P results[] = { &owner, id, &is_managed };
    return query && !query(3, keys, results, base) && owner == ctx && *id && is_managed == 1;
}

/* Learn size and association only from a successful allocation. The
 * caller has not yet received the new pointer. */
static void recall_alloc(P output, W bytes, U flags) {
    if (!output || flags != ATTACH_GLOBAL || bytes < RECALL_MIN || bytes > RECALL_MAX) return;
    W base, id = 0;
    P ctx = NULL;
    memcpy(&base, output, sizeof base);
    if (!base || bytes > UINT64_MAX-base || real_CtxGetCurrent(&ctx) || !ctx ||
        !recall_identity(base, ctx, &id) || pthread_mutex_trylock(&recall.lock)) return;
    if (!recall.disabled) {
        for (unsigned i=0; i<RECALL_SLOTS; ++i) {
            RecallRange *r = &recall.ranges[i];
            if (r->base) continue;
            *r = (RecallRange){ .base=base, .bytes=bytes, .id=id, .context=ctx };
            break;
        }
    }
    pthread_mutex_unlock(&recall.lock);
}

static void recall_upload(W dst, W bytes) {
    if (pthread_mutex_trylock(&recall.lock)) return;
    for (unsigned i=0; i<RECALL_SLOTS; ++i) {
        RecallRange *r = &recall.ranges[i];
        if (r->base && dst >= r->base && r->context == ph.context)
            r->upload = recall_note(r->upload, r->bytes, dst-r->base, bytes);
    }
    pthread_mutex_unlock(&recall.lock);
}

/* phase_before has accepted the same context, one visible device (0)
 * and a non-capturing stream. The caller holds the local sampling ticket. */
static void recall_return(P stream, uint64_t prior) {
    if (!ph.peer || !recall_due(prior, ph.last_compute) || stream == CU_STREAM_LEGACY) return;
    uint64_t now = phase_clock();
    uint64_t peer_priority = phase_read(&ph.other->priority);
    if (peer_priority > 3 || !phase_lower((unsigned)peer_priority, ph.priority, 0) ||
        !phase_recent(now, phase_read(&ph.other->compute), PH_STALE) ||
        !phase_live() ||
        !phase_permitted() || !phase_capture_free(stream)) return;
    int (*attr)(int *, U, U) = api[I_cuDeviceGetAttribute].target;
    int (*total)(size_t *, U) = api[I_cuDeviceTotalMem_v2].target;
    int (*prefetch)(W, W, U, P) = api[I_cuMemPrefetchAsync].target;
    size_t capacity = 0;
    int concurrent = 0;
    if (!attr || !total || !prefetch || attr(&concurrent, ATTR_CONCURRENT_MANAGED, 0) ||
        concurrent != 1 || total(&capacity, 0) || pthread_mutex_trylock(&recall.lock)) return;
    RecallRange *best = NULL;
    for (unsigned i=0; i<RECALL_SLOTS; ++i) {
        RecallRange *r = &recall.ranges[i];
        if (r->context == ph.context && recall_dense(r->bytes, r->upload.covered, capacity) &&
            (!best || best->upload.covered < r->upload.covered)) best = r;
    }
    if (best && !recall.disabled && ph.peer == phase_read(&ph.other->generation)) {
        W id = 0;
        if (!recall_identity(best->base, ph.context, &id) || best->id != id) {
            *best = (RecallRange){0};
            ++recall_skips;
        } else if (prefetch(best->base, best->bytes, 0, stream)) {
            recall.disabled = 1;
            ++recall_skips;
        } else {
            ++recall_calls;
            recall_bytes += best->bytes;
            /* The driver may have blocked long enough to expire our pulse. */
            now = phase_clock();
            phase_store(&ph.me->seen, now);
            phase_store(&ph.me->compute, now);
            ph.last_compute = now;
        }
    }
    pthread_mutex_unlock(&recall.lock);
}
