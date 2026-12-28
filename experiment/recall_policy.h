/* Local evidence for a dense upload. Only count bytes past the furthest
 * observed end. Gaps and replays never add coverage. Out-of-order writes
 * can undercount. None of this implies that a page is clean or discardable. */
#pragma once
#include <stdint.h>

typedef struct { uint64_t end, covered; } UploadCoverage;
static inline UploadCoverage recall_note(UploadCoverage c, uint64_t span,
                                         uint64_t offset, uint64_t bytes) {
    if (!bytes || offset >= span || bytes > span - offset || c.covered > c.end ||
        c.end > span || offset + bytes <= c.end) return c;
    uint64_t begin = offset > c.end ? offset : c.end;
    c.end = offset + bytes;
    c.covered += c.end - begin;
    return c;
}

/* One bounded hint per return. Leave at least half the device outside
 * this request. CUDA decides what is resident and what actually moves. */
#define RECALL_MIN (256ull << 20)
#define RECALL_MAX (4ull << 30)
#define RECALL_IDLE 750000
static inline int recall_due(uint64_t prior, uint64_t now) {
    return prior && now >= prior && now - prior >= RECALL_IDLE;
}
static inline int recall_dense(uint64_t span, uint64_t covered, uint64_t capacity) {
    return span >= RECALL_MIN && span <= RECALL_MAX && span <= capacity / 2 &&
        covered <= span && covered >= span - span / 2;
}
