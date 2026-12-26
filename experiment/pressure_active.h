/* Rebalance private synchronous mappings while the current process owns
 * the GPU. Keep the original handle through verification and remapping.
 * No access prediction: a surprise kernel can use either backing at the
 * same address, even through an already instantiated CUDA graph. */
#pragma once
#include "cover.h"
#include "auto_status.h"

/* The caller owns gate, heap and capture_guard. It is the only admitted
 * call and has not submitted work. Never block on a future submission
 * to get a fence. A timeout leaves the mapping unchanged. */
static int pressure_fenced(void) {
    CUcontext current = NULL;
    if (!record_context || !destroy_free || !context || !running || probing ||
        calls != 1 || captures || incompatible || incomplete_mapping() ||
        (submission_context && submission_context != context) ||
        real_CtxGetCurrent(&current) != CUDA_SUCCESS || current != context) return 0;
    CUevent event;
    if (real_EventCreate(&event, CU_EVENT_DISABLE_TIMING) != CUDA_SUCCESS) return 0;
    CUresult rc = record_context(current, event);
    if (rc == CUDA_SUCCESS) {
        LARGE_INTEGER start, now, freq;
        QueryPerformanceCounter(&start);
        QueryPerformanceFrequency(&freq);
        do {
            rc = real_EventQuery(event);
            if (rc != CUDA_ERROR_NOT_READY) break;
            QueryPerformanceCounter(&now);
        } while (now.QuadPart - start.QuadPart < freq.QuadPart / 500);
    }
    destroy_free(event);
    return pressure_allowed(!admission.seat || admission.seat == 3, calls == 1,
        !captures && !incompatible && !probing, rc == CUDA_SUCCESS);
}

/* All bytes are compared while both handles are still readable. The
 * scratch buffers never alias application pages or parked shadows. */
#define PRESSURE_TILE (4u << 20)
static int pressure_compare(CUdeviceptr dst, CUdeviceptr src, size_t n,
                            unsigned char *scratch) {
    for (size_t off = 0; off < n; off += PRESSURE_TILE) {
        size_t part = n-off < PRESSURE_TILE ? n-off : PRESSURE_TILE;
        if (real_MemcpyDtoH(scratch, src+off, part) != CUDA_SUCCESS ||
            real_MemcpyDtoH(scratch+PRESSURE_TILE, dst+off, part) != CUDA_SUCCESS ||
            memcmp(scratch, scratch+PRESSURE_TILE, part)) return 0;
    }
    return 1;
}

static MemoryResult pressure_move(Block *b, unsigned char *scratch) {
    CUmemGenericAllocationHandle old, fresh;
    CUdeviceptr tmp;
    MemoryResult result = MEM_FAILED;
    if (!b->in_ram && !pressure_host_fits(b->span)) return MEM_NO_CREDIT;
    int retained_old = real_MemRetainAllocationHandle(&old, (void *)(uintptr_t)b->ptr) == CUDA_SUCCESS;
    if (!retained_old) return MEM_UNSAFE;
    if (real_MemCreate(&fresh, b->span, b->in_ram ? &prop : &host_prop, 0) != CUDA_SUCCESS)
        goto release_old;
    if (real_MemAddressReserve(&tmp, b->span, 0, 0, 0) != CUDA_SUCCESS) goto release_new;
    int mapped = remote_alias(tmp, b->span, fresh, prop.location);
    int copied = mapped && real_MemcpyDtoD(tmp, b->ptr, b->request) == CUDA_SUCCESS &&
        real_CtxSynchronize() == CUDA_SUCCESS;
    int compared = copied && pressure_compare(tmp, b->ptr, b->request, scratch);
    if (mapped) CUDA(real_MemUnmap(tmp, b->span));
    CUDA(real_MemAddressFree(tmp, b->span));
    if (!pressure_verified(retained_old, copied, compared, mapped)) goto release_new;
    if (real_MemUnmap(b->ptr, b->span) != CUDA_SUCCESS) goto release_new;
    if (!remote_alias(b->ptr, b->span, fresh, prop.location)) {
        if (!remote_alias(b->ptr, b->span, old, prop.location)) fault("active-rollback", -1);
        result = MEM_ROLLBACK;
        goto release_new;
    }
    if (b->in_ram) pressure_forget(b);
    else {
        b->in_ram = 1;
        ram_mapped += b->span;
    }
    result = MEM_RECOVERED;
release_new:
    CUDA(real_MemRelease(fresh));
release_old:
    CUDA(real_MemRelease(old));
    return result;
}

static Block *pressure_select(CoverPlan *plan, size_t need, size_t credit, int promote) {
    _Static_assert(MAX_BLOCKS <= UINT16_MAX, "physical row index");
    if (!gran || !need || credit < gran) return NULL;
    cover_start(plan, credit/gran);
    for (size_t i = 0; i < count; ++i) {
        Block *b = blocks+i;
        if (!may_move(b->movable && !b->direct && !b->page && !b->host_handle,
                      b->origin == context && b->in_ram == promote,
                      !b->peer_read && !b->peer_write && !b->remote && !b->retirement,
                      b->span <= credit && b->span >= (2u << 20))) continue;
        if (!(b->span % gran)) cover_add(plan, b->span/gran, (unsigned)i);
    }
    CoverChoice next = cover_pick(plan, promote ? UINT64_MAX : 1+(need-1)/gran);
    return next.units ? blocks+next.row : NULL;
}

/* Called only with no other locks held, from an admitted caller. A
 * recheck of physical free memory after each move is authoritative.
 * Stop at the first failed transaction or when the byte budget is spent.
 * Promotion has hysteresis so a marginal reading cannot cause ping-pong. */
static CUresult pressure_balance(size_t *free_now, size_t *total, int promote) {
    CUresult rc = CUDA_SUCCESS;
    MemoryResult outcome = MEM_BUSY;
    if (!TryAcquireSRWLockExclusive(&gate)) goto done;
    if (!TryAcquireSRWLockExclusive(&capture_guard)) goto leave_gate;
    if (!TryAcquireSRWLockExclusive(&heap)) goto leave_capture;
    if (calls != 1 || probing || (admission.seat && admission.seat != 3)) goto leave_heap;
    outcome = MEM_UNSUPPORTED;
    if (!record_context || !destroy_free) goto leave_heap;
    outcome = MEM_UNSAFE;
    if (!pressure_eligible(1) || incomplete_mapping()) goto leave_heap;
    outcome = MEM_FENCE;
    if (!pressure_fenced()) goto leave_heap;
    outcome = MEM_LIMIT;
    drain_async();
    rc = real_MemGetInfo(free_now, total);
    unsigned char *scratch = NULL;
    CoverPlan *plan = NULL;
    size_t initial = ram_mapped, budget = 0;
    for (size_t tries = 0; rc == CUDA_SUCCESS && tries < count; ++tries) {
        size_t limit = window_limit(*total);
        if (!limit || *free_now > *total) break;
        size_t target = *total - (limit << 20);
        size_t want = promote ? pressure_promotable(CAP, charge, ram_mapped, *free_now)
                              : pressure_left(target, *free_now);
        if (!want) { outcome = MEM_RECOVERED; break; }
        if (!tries) budget = promote ? want : pressure_budget(target, *free_now);
        size_t room = promote ? want : pressure_room();
        if (room > budget) room = budget;
        if (!room) { outcome = budget ? MEM_NO_CREDIT : MEM_BUDGET; break; }
        if (!plan && !(plan = malloc(sizeof *plan))) { outcome = MEM_NO_SCRATCH; break; }
        Block *pick = pressure_select(plan, want, room, promote);
        if (!pick) { outcome = MEM_NO_MAPPING; break; }
        if (!scratch && real_MemAllocHost((void **)&scratch, 2*PRESSURE_TILE) != CUDA_SUCCESS) {
            outcome = MEM_NO_SCRATCH;
            break;
        }
#ifdef VRAMSHIFT_TRACE_PRESSURE
        size_t before = *free_now;
#endif
        outcome = pressure_move(pick, scratch);
        if (outcome != MEM_RECOVERED) break;
        budget -= pick->span;
        rc = real_MemGetInfo(free_now, total);
        if (rc == CUDA_SUCCESS && !promote && window_low(*free_now, *total))
            outcome = budget ? MEM_LIMIT : MEM_BUDGET;
#ifdef VRAMSHIFT_TRACE_PRESSURE
        fprintf(stderr, "PRESSURE %s span=%zu host=%zu before=%zu after=%zu rc=%d\n",
                promote ? "promote" : "spill", pick->span>>20, ram_mapped>>20,
                before>>20, *free_now>>20, (int)rc);
#endif
    }
    if (!promote && ram_mapped > initial) pressure_anchor = pressure_peak = charge;
    free(plan);
    if (scratch) CUDA(real_MemFreeHost(scratch));
leave_heap:
    ReleaseSRWLockExclusive(&heap);
leave_capture:
    ReleaseSRWLockExclusive(&capture_guard);
leave_gate:
    ReleaseSRWLockExclusive(&gate);
done:
    if (!promote) record_recovery(rc == CUDA_SUCCESS ? outcome : MEM_DRIVER);
    return rc;
}
