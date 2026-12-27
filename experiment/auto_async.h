/* Automatic Windows worker only. Stream-ordered scratch and graph memory
 * belong to CUDA. Large private allocations from the default pool can use
 * our ordinary address-stable mappings. A submitted free is still live
 * until its stream event completes, including across a handoff. */
#pragma once

static PFN_cuMemAllocAsync original_MemAllocAsync, thread_MemAllocAsync;
static PFN_cuMemAllocFromPoolAsync original_MemAllocFromPoolAsync, thread_MemAllocFromPoolAsync;
static PFN_cuMemFreeAsync original_MemFreeAsync, thread_MemFreeAsync;
static PFN_cuEventRecord record_free;
static PFN_cuEventDestroy destroy_free;
static PFN_cuStreamGetCtx stream_context;
static PFN_cuStreamIsCapturing stream_capture;
static PFN_cuDeviceGetMemPool current_pool;
static PFN_cuDeviceGetDefaultMemPool default_pool;
static PFN_cuMemPoolTrimTo trim_pool;
static PFN_cuMemPoolGetAttribute pool_attr;
static size_t pending_frees;
static CUmemoryPool scratch_pool;

static int pool_budget(uint64_t used, size_t n) {
#ifdef VRAMSHIFT_RETURN_WINDOW
    if (pair_elastic) return elastic_pool_fits(CAP, used, n);
#endif
    return pool_fits(used, n);
}

static void init_async(void) {
    const char *trial = getenv("VRAMSHIFT_POOL_TRIAL");
    int enabled = pair_adaptive && trial && !strcmp(trial, "1");
#ifdef VRAMSHIFT_RETURN_WINDOW
    enabled |= pair_elastic;
#endif
    if (enabled) {
        CUdriverProcAddressQueryResult status;
        void *fn = NULL;
        if (query("cuMemPoolGetAttribute", &fn, 11020, CU_GET_PROC_ADDRESS_LEGACY_STREAM, &status) == CUDA_SUCCESS &&
            status == CU_GET_PROC_ADDRESS_SUCCESS) pool_attr = (PFN_cuMemPoolGetAttribute)fn;
    }
    record_free = (PFN_cuEventRecord)entry("cuEventRecord", 2000);
    destroy_free = (PFN_cuEventDestroy)entry("cuEventDestroy", 4000);
    stream_context = (PFN_cuStreamGetCtx)entry("cuStreamGetCtx", 9020);
    stream_capture = (PFN_cuStreamIsCapturing)entry("cuStreamIsCapturing", 10000);
    current_pool = (PFN_cuDeviceGetMemPool)entry("cuDeviceGetMemPool", 11020);
    default_pool = (PFN_cuDeviceGetDefaultMemPool)entry("cuDeviceGetDefaultMemPool", 11020);
    trim_pool = (PFN_cuMemPoolTrimTo)entry("cuMemPoolTrimTo", 11020);
}

static CUstream actual_stream(CUstream stream, int thread) {
    return thread && !stream ? CU_STREAM_PER_THREAD : stream;
}

static int same_stream_context(CUstream stream, CUcontext current) {
    CUcontext owner = NULL;
    return current && (!stream || stream == CU_STREAM_LEGACY || stream == CU_STREAM_PER_THREAD ||
        (stream_context(stream, &owner) == CUDA_SUCCESS && owner == current));
}

static int outside_capture(CUstream stream) {
    CUstreamCaptureStatus status;
    return stream_capture(stream, &status) == CUDA_SUCCESS && status == CU_STREAM_CAPTURE_STATUS_NONE;
}

#include "auto_retire.h"

/* Only called by the controller after a successful, unchanged context
 * marker. Even for native scratch, CUDA releases only unused pool pages. */
static void drain_async(void) {
    retire_ready();
    if (scratch_pool) trim_pool(scratch_pool, 0);
}

static CUresult pool_allocate(CUdeviceptr *out, size_t n, CUmemoryPool selected,
                              CUstream stream, int explicit_pool, int thread) {
    if (explicit_pool) {
        PFN_cuMemAllocFromPoolAsync fn = thread ? thread_MemAllocFromPoolAsync : original_MemAllocFromPoolAsync;
        return fn(out, n, selected, stream);
    }
    PFN_cuMemAllocAsync fn = thread ? thread_MemAllocAsync : original_MemAllocAsync;
    return fn(out, n, stream);
}

static CUresult async_allocate(CUdeviceptr *out, size_t n, CUmemoryPool selected,
                               CUstream stream, int explicit_pool, int thread) {
    /* Unknown growth cannot spend a shared scratch allowance. */
#ifdef VRAMSHIFT_RETURN_WINDOW
    if (pair_elastic && !explicit_pool) {
        begin_observed(1, CALL_ASYNC, n);
        AcquireSRWLockExclusive(&heap);
        window_growth(0);
        ReleaseSRWLockExclusive(&heap);
    } else
#endif
        grow();
    CUresult rc = CUDA_ERROR_NOT_SUPPORTED;
    int managed = 0, local = 0;
    unsigned retries = 0;
    U64 start = 0;
    while (automatic && !incompatible && out && n && !captures) {
        /* Keep this call admitted, but drop both locks between attempts.
           A stream event can depend on a later submission by another thread.
           Re-read the context, pool and capture state after every wait. */
        CUmemoryPool pool_handle = NULL;
        int ordinary = 0;
        rc = CUDA_ERROR_NOT_SUPPORTED;
        AcquireSRWLockExclusive(&capture_guard);
        CUcontext current = NULL;
        CUdevice device = -1;
        CUstream s = actual_stream(stream, thread);
        int same = !real_CtxGetCurrent(&current) && same_stream_context(s, current) &&
                   !real_CtxGetDevice(&device) && allowed_device(device);
        int outside = same && !captures && outside_capture(s);
        if (outside && !default_pool(&pool_handle, device) && pool_handle &&
            (explicit_pool || !current_pool(&selected, device))) ordinary = selected == pool_handle;
        AcquireSRWLockExclusive(&heap);
        retire_ready();
        int enabled = n >= auto_async_min && !incompatible && !captures;
        if (auto_async_mapping[enabled + 2 * ordinary + 4 * same + 8 * outside]) {
            /* Research mode only. Growth is already admitted. Serialize
               sample and enqueue with the capture guard, and never hold
               the heap across the native call. CUDA owns this pointer
               through its entire lifetime. Never replay a failed enqueue. */
            cuuint64_t used = 0;
            if (pool_attr && gpu_count == 1 && pool_budget(0, n) &&
                pool_attr(pool_handle, CU_MEMPOOL_ATTR_USED_MEM_CURRENT, &used) == CUDA_SUCCESS &&
                pool_budget(used, n)) {
                scratch_pool = pool_handle;
                ReleaseSRWLockExclusive(&heap);
                rc = pool_allocate(out, n, selected, stream, explicit_pool, thread);
                if (rc == CUDA_SUCCESS) ++pool_routed;
                ReleaseSRWLockExclusive(&capture_guard);
                leave();
                return rc;
            }
            rc = allocate(out, n, 0);
            managed = rc != CUDA_ERROR_NOT_SUPPORTED && rc != CUDA_ERROR_OUT_OF_MEMORY;
#ifdef VRAMSHIFT_RETURN_WINDOW
            if (rc == CUDA_SUCCESS) window_observe();
#endif
        }
        int pressure = rc == CUDA_ERROR_OUT_OF_MEMORY;
        if (pressure && !retries) {
            start = GetTickCount64();
            /* CUDA only returns unused pages. No byte credit for trimming. */
            trim_pool(pool_handle, 0);
        }
        int useful = pressure && (!retries || pending_frees) && n <= CAP;
        int retry = pressure && auto_retry_pool[pressure + 2 * useful +
            4 * (retries < auto_retry_limit) + 8 * (GetTickCount64() - start < auto_retry_ms)];
        if (!managed && ordinary) scratch_pool = pool_handle;
        ReleaseSRWLockExclusive(&heap);
        ReleaseSRWLockExclusive(&capture_guard);
        if (!retry) {
            /* A transient private mapping OOM can still fit in the default
               pool. CUDA owns only that pointer, as for small scratch. */
            local = auto_pool_local[ordinary + 2 * outside + 4 * (n < auto_async_min) + 8 * pressure];
            break;
        }
        if (++retries > 1) Sleep(1);
    }
    if (!managed) {
        rc = pool_allocate(out, n, selected, stream, explicit_pool, thread);
        if (!automatic || (rc == CUDA_SUCCESS && n && !local))
            hold_residency("native stream-ordered allocation");
    }
    leave();
    return rc;
}

static CUresult async_free(CUdeviceptr ptr, CUstream stream, int thread) {
    enter();
    /* Never accidentally record the retirement event into a new graph. */
    AcquireSRWLockExclusive(&capture_guard);
    AcquireSRWLockExclusive(&heap);
    retire_ready();
    size_t i = find_mapping(ptr);
    if (!ptr || i == count) {
        if (ptr && automatic) small_forget(&small_ledger, ptr, 0);
        ReleaseSRWLockExclusive(&heap);
        ReleaseSRWLockExclusive(&capture_guard);
        PFN_cuMemFreeAsync fn = thread ? thread_MemFreeAsync : original_MemFreeAsync;
        CUresult rc = fn(ptr, stream);
        leave();
        return rc;
    }
    Block *b = blocks + i;
    CUstream s = actual_stream(stream, thread);
    CUcontext current = NULL;
    CUresult rc = CUDA_ERROR_INVALID_VALUE;
    if (!b->retirement && !b->direct && !b->page && (!b->allocation || b->allocation == ptr)) {
        if (real_CtxGetCurrent(&current) || current != b->origin || !same_stream_context(s, current))
            rc = CUDA_ERROR_INVALID_CONTEXT;
        else if (!outside_capture(s)) rc = CUDA_ERROR_STREAM_CAPTURE_UNSUPPORTED;
        else {
            CUevent event;
            rc = real_EventCreate(&event, CU_EVENT_DISABLE_TIMING);
            if (rc == CUDA_SUCCESS) {
                rc = record_free(event, s);
                if (rc == CUDA_SUCCESS) {
                    b->retirement = event;
                    ++pending_frees;
                    if (incompatible) SetEvent(wake);
                } else destroy_free(event);
            }
        }
    }
    ReleaseSRWLockExclusive(&heap);
    ReleaseSRWLockExclusive(&capture_guard);
    leave();
    return rc;
}

#define STREAM_ALLOCATORS(prefix, thread) \
    static CUresult CUDAAPI prefix##MemAllocAsync(CUdeviceptr *p, size_t n, CUstream s) { \
        return async_allocate(p, n, NULL, s, 0, thread); \
    } \
    static CUresult CUDAAPI prefix##MemAllocFromPoolAsync(CUdeviceptr *p, size_t n, CUmemoryPool pool_, CUstream s) { \
        return async_allocate(p, n, pool_, s, 1, thread); \
    } \
    static CUresult CUDAAPI prefix##MemFreeAsync(CUdeviceptr p, CUstream s) { \
        return async_free(p, s, thread); \
    }
STREAM_ALLOCATORS(hold_, 0)
STREAM_ALLOCATORS(per_thread_, 1)
#undef STREAM_ALLOCATORS
