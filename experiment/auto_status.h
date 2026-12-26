/* Only the controller publishes rows. Reader threads can record a
   completed recovery without acquiring a lock or doing file I/O. */
#pragma once
#include <stdatomic.h>
typedef enum {
    MEM_NONE, MEM_RECOVERED, MEM_BUSY, MEM_UNSAFE, MEM_FENCE, MEM_UNSUPPORTED,
    MEM_BUDGET, MEM_NO_CREDIT, MEM_NO_MAPPING, MEM_NO_SCRATCH, MEM_FAILED,
    MEM_ROLLBACK, MEM_DRIVER, MEM_LIMIT
} MemoryResult;
static _Atomic unsigned last_recovery;
static inline unsigned recovery_result(void) {
    return atomic_load_explicit(&last_recovery, memory_order_relaxed);
}
static inline void record_recovery(MemoryResult result) {
    atomic_store_explicit(&last_recovery, result, memory_order_relaxed);
}
static inline const char *recovery_label(unsigned value) {
    static const char *const names[] = {
        "-", "recovered", "contention", "unsafe_mapping", "incomplete_fence",
        "unsupported", "budget_exhausted", "capacity", "no_candidate", "scratch",
        "move_failed", "rolled_back", "driver_error", "below_target"
    };
    _Static_assert(sizeof names / sizeof *names == MEM_LIMIT+1, "memory outcomes");
    return names[value];
}
