/* Public Driver API entry points for x86_64 Linux. The vendor library is
 * an absolute DT_NEEDED dependency. Internal checkpoint calls go straight
 * to it. Calls obtained through cuGetProcAddress keep the exact version
 * and stream semantics that the installed driver selected. */
#if !defined(__linux__) || !defined(__x86_64__) || defined(__ILP32__)
#error Unsupported CUDA ABI
#endif
#include <time.h>
#include "auto_readers.h"
#include "auto_window_policy.h"
typedef unsigned char B;
typedef unsigned short H;
typedef unsigned U;
typedef uint64_t W;
typedef void *P;
typedef float F;
typedef struct { char bytes[64]; } Block;

#define KERNEL_API API
#define EXTENDED_API API
#define GRAPH_API API
#define UPLOAD_API API
#define DOWNLOAD_API API
#define VMM_API API
#define SIZED_API API
#define INFO_API API
#define MANAGED_API API
#define FREE_API API
#define API(name, params, args) int name params;
#include "cuda_abi.inc"
#undef API
int cuGetProcAddress(const char *, void **, int, W);
int cuGetProcAddress_v2(const char *, void **, int, W, int *);

enum {
#define API(name, params, args) I_##name,
#include "cuda_abi.inc"
#undef API
    I_cuGetProcAddress, I_cuGetProcAddress_v2, FUNCTIONS
};

enum { ORDINARY, CONTEXT, BEGIN_CAPTURE, END_CAPTURE, PIN };
static struct {
    const char *name;
    void *wrapper, *target;
    unsigned kind;
    int growth, retires;
} api[FUNCTIONS] = {
#define API(fn, params, args) {.name=#fn, .wrapper=(void *)fn},
#include "cuda_abi.inc"
    API(cuGetProcAddress, (), ())
    API(cuGetProcAddress_v2, (), ())
#undef API
};

static pthread_once_t linked = PTHREAD_ONCE_INIT;
static pthread_mutex_t gate = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t changed = PTHREAD_COND_INITIALIZER;
static _Thread_local unsigned depth;
static unsigned calls, captures, pending;
static int closed, ready, pinned, child, ended, requested, sized_allocation;
enum { DEINITIALIZED = 4 };
static uint64_t activity;

static uint64_t now_ms(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return (uint64_t)t.tv_sec * 1000 + t.tv_nsec / 1000000;
}

static void link_driver(void) {
    for (unsigned i = 0; i < FUNCTIONS; ++i) {
        const char *name = api[i].name;
        api[i].target = dlsym(RTLD_NEXT, name);
#define PREFIX(s) (!strncmp(name, s, sizeof(s)-1))
        if (PREFIX("cuStreamBeginCapture")) api[i].kind = BEGIN_CAPTURE;
        else if (PREFIX("cuStreamEndCapture")) api[i].kind = END_CAPTURE;
        else if (PREFIX("cuLaunchHostFunc") || PREFIX("cuStreamAddCallback") ||
                 PREFIX("cuGraphAddHostNode") || PREFIX("cuUserObjectCreate") ||
                 PREFIX("cuMemAllocManaged") || PREFIX("cuIpc") || PREFIX("cuImportExternal") ||
                 PREFIX("cuMemExport") || PREFIX("cuMemImport") || PREFIX("cuGraphics") ||
                 PREFIX("cuMulticast") || PREFIX("cuCheckpointProcess")) api[i].kind = PIN;
        else if (PREFIX("cuInit") || PREFIX("cuDevicePrimaryCtxRetain") || PREFIX("cuCtxCreate") ||
                 PREFIX("cuMemAlloc") || PREFIX("cuMemCreate") || PREFIX("cuLaunchKernel"))
            api[i].kind = CONTEXT;
        api[i].retires = PREFIX("cuCtxDestroy") || PREFIX("cuDevicePrimaryCtxReset") ||
            PREFIX("cuDevicePrimaryCtxRelease") || PREFIX("cuMemAdvise") ||
            PREFIX("cuStreamAttachMem") || PREFIX("cuMemPrefetch") || PREFIX("cuMemDiscard");
        api[i].growth = api[i].kind == PIN ||
            (PREFIX("cuMemAlloc") && !PREFIX("cuMemAllocHost")) || PREFIX("cuMemCreate") ||
            PREFIX("cuArrayCreate") || PREFIX("cuArray3DCreate") || PREFIX("cuMipmappedArrayCreate") ||
            PREFIX("cuCtxCreate") || PREFIX("cuMemPoolImport") || PREFIX("cuMemMapArray");
#undef PREFIX
    }
}

#include "elastic_linux.h"
static void recall_retire(unsigned index, W address);

static int enter_driver(unsigned index, uint64_t allocation) {
    pthread_once(&linked, link_driver);
    if (child || depth++) return 1;
    if (recall_enabled && api[index].retires) recall_retire(index, 0);
#ifdef VRAMSHIFT_GRAPH_PACING
    if (index == I_cuGraphLaunch || index == I_cuGraphLaunch_ptsz) {
        pthread_mutex_lock(&gate);
        unsigned delay = 0;
        if (ready && !closed && !pinned && !ended && !captures && !admission.capture_held && !calls && !requested)
            delay = pace_delay(now_ms());
        pthread_mutex_unlock(&gate);
        if (delay) usleep(1000u * delay);
    }
#endif
    /* The first successful context operation opens the stripes. Capture,
       symbol resolution, growth and opaque lifetimes always take gate. */
    int recheck = index == I_cuMemGetInfo_v2 && allocation;
    if (!recheck && index < I_cuGetProcAddress && api[index].kind <= CONTEXT &&
        !api[index].growth && try_reader()) return 1;
    pthread_mutex_lock(&gate);
    while (!ended) {
        if (closed) {
            ++pending;
            pthread_cond_broadcast(&changed);
            while (closed && !ended) pthread_cond_wait(&changed, &gate);
            --pending;
            continue;
        }
        if ((api[index].kind == BEGIN_CAPTURE && !can_capture()) ||
            ((recheck || api[index].growth) && !(api[index].growth && elastic_charge(allocation)) &&
             !admit_growth(api[index].growth, recheck, ready && !pinned && !captures,
                           allocation, auto_scratch_quantum))) {
            pthread_mutex_unlock(&gate);
            usleep(5000);
            pthread_mutex_lock(&gate);
            continue;
        }
        break;
    }
    if (ended) {
        --depth;
        pthread_mutex_unlock(&gate);
        return 0;
    }
    ++calls;
    pthread_mutex_unlock(&gate);
    return 1;
}

/* Both paths run under gate. A busy client may have only a few
 * microseconds between calls, so catch the next boundary on return. */
static void close_if_safe(void) {
    if (closed) return; /* A last-reader wake can arrive after closure. */
    int drop_capture = !calls && !captures && admission.capture_held;
    if (requested || drop_capture) {
        int drained = fence_readers() && !calls;
        if (drop_capture && drained) release_capture();
        if (auto_close[requested + 2 * ready + 4 * drained + 8 * !captures + 16 * !pinned])
            closed = 1;
    }
    if (ready && !requested && !(drop_capture && admission.capture_held)) open_readers();
}

static int leave_driver(unsigned i, int rc) {
    if (child || --depth) return rc;
    if (admitted_reader) {
        if (finish_reader()) {
            pthread_mutex_lock(&gate);
            close_if_safe();
            pthread_mutex_unlock(&gate);
        }
        return rc;
    }
    pthread_mutex_lock(&gate);
    if (!rc) {
        switch (api[i].kind) {
        case CONTEXT:
            if (i == I_cuMemAlloc || i == I_cuMemAlloc_v2 || i == I_cuMemCreate)
                sized_allocation = 1;
            ready = 1;
            break;
        case BEGIN_CAPTURE: ++captures; break;
        case END_CAPTURE: if (captures) --captures; break;
        case PIN:
            if (i == I_cuMemAllocManaged) ++managed_allocations;
            pinned = 1;
            break;
        }
    }
    activity = now_ms();
    --calls;
    close_if_safe();
    pthread_mutex_unlock(&gate);
    return rc;
}

#include "phase_linux.h"
#include "recall_linux.h"

#undef KERNEL_API
#undef EXTENDED_API
#undef GRAPH_API
#undef UPLOAD_API
#undef DOWNLOAD_API
#undef VMM_API
#undef SIZED_API
#undef INFO_API
#undef MANAGED_API
#undef FREE_API
/* Leave the first read before asking the scheduler for both seats.
 * Always return the vendor's actual reading, including a retry error.
 * The legacy 32-bit size ABI remains an unmodified driver call. */
#define INFO_API(name, params, args)
int cuMemGetInfo_v2(P available, P total) {
    unsigned i = I_cuMemGetInfo_v2;
    if (!enter_driver(i, 0)) return DEINITIALIZED;
    int (*fn)(P, P) = api[i].target;
    int rc = fn ? fn(available, total) : 801;
    if (rc || !available || !total || available == total || child || depth != 1)
        return leave_driver(i, rc);
    size_t bytes, capacity;
    memcpy(&bytes, available, sizeof bytes);
    memcpy(&capacity, total, sizeof capacity);
    if (!window_low(bytes, capacity)) return leave_driver(i, rc);
    pthread_mutex_lock(&gate);
    unsigned pending = preflight_shared(ready && !pinned && !captures && !ended) ? CONSOLIDATE : 0;
    pthread_mutex_unlock(&gate);
    leave_driver(i, rc);
    if (next_query(&pending, 1) != CONSOLIDATE) return rc;
    if (!enter_driver(i, 1)) return DEINITIALIZED;
    return leave_driver(i, fn(available, total));
}
/* Charge even host-targeted handles as device memory. Do not inspect
 * application-owned property pointers or assume a particular ABI layout. */
#define KERNEL_API(name, params, args) PH_CALL(name, params, args, PH_KERNEL, a8, 0, a0)
#define EXTENDED_API(name, params, args) PH_CALL(name, params, args, PH_KERNEL, launch_stream(a0), 0, a1)
#define GRAPH_API(name, params, args) PH_CALL(name, params, args, PH_GRAPH, a1, 0, a0)
#define UPLOAD_API(name, params, args) PH_CALL(name, params, args, PH_UPLOAD, a3, a2, 0)
#define DOWNLOAD_API(name, params, args) PH_CALL(name, params, args, PH_DOWNLOAD, a3, a2, 0)
#define MANAGED_API(name, params, args) \
    int name params { \
        if (!enter_driver(I_##name, 0)) return DEINITIALIZED; \
        int (*fn) params = api[I_##name].target; \
        int rc = fn ? fn args : 801; \
        if (!rc && recall_enabled && !child && depth == 1) recall_alloc(a0, a1, a2); \
        return leave_driver(I_##name, rc); \
    }
#define FREE_API(name, params, args) \
    int name params { \
        if (!enter_driver(I_##name, 0)) return DEINITIALIZED; \
        int (*fn) params = api[I_##name].target; \
        if (recall_enabled && !child && depth == 1) recall_retire(I_##name, a0); \
        return leave_driver(I_##name, fn ? fn args : 801); \
    }
#define PH_CALL(name, params, args, op, src, bytes, shape) \
    int name params { \
        if (!enter_driver(I_##name, 0)) return DEINITIALIZED; \
        void *fn = api[I_##name].target; \
        P stream = NULL; \
        int ticket = 0; \
        if (phase_mode && !child && depth == 1 && fn) { \
            stream = (src); \
            if (!stream) stream = strstr(#name, "_ptsz") ? CU_STREAM_PER_THREAD : CU_STREAM_LEGACY; \
            ticket = phase_before(op, stream, bytes); \
            if (ticket && recall_enabled && (op) < PH_UPLOAD) \
                recall_return(stream, ph.previous_compute); \
        } \
        int rc = fn ? ((int (*)params)fn) args : 801; \
        if (ticket && recall_enabled && !rc && (op) == PH_UPLOAD) recall_upload((W)a0, bytes); \
        if (ticket) phase_after(ticket, op, stream, (uintptr_t)(shape), rc); \
        return leave_driver(I_##name, rc); \
    }
#define VMM_API(name, params, args) DRIVER_CALL(name, params, args, a2 && !a3 ? a1 : 0)
#define SIZED_API(name, params, args) DRIVER_CALL(name, params, args, a1)
#define API(name, params, args) DRIVER_CALL(name, params, args, 0)
#define DRIVER_CALL(name, params, args, allocation) \
    int name params { \
        if (!enter_driver(I_##name, allocation)) return DEINITIALIZED; \
        void *fn = api[I_##name].target; \
        int rc = fn ? ((int (*)params)fn) args : 801; \
        return leave_driver(I_##name, rc); \
    }
#include "cuda_abi.inc"
#undef API
#undef SIZED_API
#undef INFO_API
#undef MANAGED_API
#undef FREE_API
#undef VMM_API
#undef KERNEL_API
#undef EXTENDED_API
#undef GRAPH_API
#undef UPLOAD_API
#undef DOWNLOAD_API
#undef PH_CALL
#undef DRIVER_CALL

static int wrap_result(unsigned i, const char *name, int rc, void **result) {
    if (!rc && result && *result) {
        for (unsigned j = 0; j < FUNCTIONS; ++j) {
            if (*result == api[j].target) {
                *result = api[j].wrapper;
                return leave_driver(i, rc);
            }
        }
        /* CUDART eagerly looks up unrelated graphics and profiler extensions.
         * An unfamiliar compute entry, however, could bypass our stream gate.
         * Keep the vendor pointer intact and retire from live scheduling. */
        if (!child && name && strncmp(name, "cuGL", 4) && strncmp(name, "cuEGL", 5) &&
            strncmp(name, "cuVDPAU", 7) && strncmp(name, "cuGraphics", 10) &&
            strncmp(name, "cuProfiler", 10)) {
            pthread_mutex_lock(&gate);
            pinned = 1;
            pthread_mutex_unlock(&gate);
        }
    }
    return leave_driver(i, rc);
}

int cuGetProcAddress(const char *name, void **out, int version, W flags) {
    if (!enter_driver(I_cuGetProcAddress, 0)) return DEINITIALIZED;
    int (*get)(const char *, void **, int, W) = api[I_cuGetProcAddress].target;
    int rc = get ? get(name, out, version, flags) : 801;
    return wrap_result(I_cuGetProcAddress, name, rc, out);
}

int cuGetProcAddress_v2(const char *name, void **out, int version, W flags, int *status) {
    if (!enter_driver(I_cuGetProcAddress_v2, 0)) return DEINITIALIZED;
    int (*get)(const char *, void **, int, W, int *) = api[I_cuGetProcAddress_v2].target;
    int rc = get ? get(name, out, version, flags, status) : 801;
    return wrap_result(I_cuGetProcAddress_v2, name, rc, out);
}
