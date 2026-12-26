/* Small synchronous requests can cost a whole device mapping apiece.
 * Keep a bounded set in CUDA's allocator instead. They retain CUDA's
 * pointer/free semantics, stay resident and never enter a snapshot.
 * All access under heap. One process owns one ledger. */
#pragma once
#include "automatic.h"
#include <stdint.h>

typedef struct {
    uint64_t ptr[auto_small_slots];
    unsigned live, spent;
} SmallLedger;

static inline int small_route(const SmallLedger *s, int enabled, int synchronous,
                              int safe, uint64_t n, uint64_t granularity) {
    int fits = n && n <= auto_small_bytes && n <= granularity / auto_small_ratio &&
               s->spent < auto_small_slots;
    return auto_small_route[!!enabled + 2 * !!synchronous + 4 * !!safe + 8 * fits];
}

/* Only called after admission and a successful native allocation in the
 * same critical section. Capacity is measured in worst-case payload slots,
 * never in estimated physical bytes. */
static inline void small_record(SmallLedger *s, uint64_t ptr) {
    s->ptr[s->live++] = ptr;
    ++s->spent;
}

/* A synchronous free returns its slot on success. For a queued free lose
 * the association before dropping heap, even on failure. The driver may
 * recycle the address before a later observation. Keep that slot charged
 * for the rest of the process and never wait for a stream here. */
static inline void small_forget(SmallLedger *s, uint64_t ptr, int confirmed) {
    for (unsigned i = s->live; i; --i) {
        if (s->ptr[i-1] != ptr) continue;
        s->ptr[i-1] = s->ptr[--s->live];
        if (confirmed) --s->spent;
        return;
    }
}
