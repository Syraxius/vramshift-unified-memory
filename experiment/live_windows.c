/*
 * Explicit launches pass anonymous pipes. In automatic mode each process
 * drives the same transitions using a local, crash-released file lease.
 * A managed group preserves CUDA ordinal order, original contexts and device placement.
 */
#include <windows.h>
#include <shellapi.h>
#include <cuda.h>
#include <cudaTypedefs.h>
#ifndef NVSB_BENCH
#include <MinHook.h>
#endif
#include <stdio.h>
#include <stdlib.h>
#include <stdint.h>
#include <string.h>

#ifdef NVSB_APP
#include "compact.h"
#include <setjmp.h>
#include "auto_native.h"
#include "auto_small.h"
static SmallLedger small_ledger;
static HANDLE wake;
static jmp_buf setup_failure;
static DWORD setup_thread;
static int prepared_hooks;
#else
#define automatic 0
#endif

#ifdef NVSB_INFERENCE
/* Separate full-model qualification build. Only for the local test harness. */
static size_t capacity = (size_t)20 << 30;
#define CAP capacity
#define MAX_BLOCKS 4096
#else
#define CAP ((size_t)96 << 20)
#define MAX_BLOCKS 256
#endif
typedef unsigned long long U64;
typedef struct {
    CUdeviceptr ptr;
    CUcontext origin;
    CUdevice device;
    U64 peer_read, peer_write;
    size_t request, span;
    unsigned char *snapshot;
    int pinned, skip, valid, readonly;
    U64 generation;
#ifdef NVSB_APP
    CUmemGenericAllocationHandle handle;
    CUmemGenericAllocationHandle physical;
    size_t handle_refs;
    int private_handle;
    int direct, released, accessible;
    CUdeviceptr allocation;
    CUevent retirement; /* Only the base block of a pending stream-ordered free. */
    PackedPage *page;
    size_t *sparse;
    void *tags;
    unsigned char *actions;
    U64 *disk;
    size_t cost, heat;
    CUmemGenericAllocationHandle host_handle;
    size_t accessed;
    unsigned remote_age;
    int previous_light, candidate, remote;
#ifdef VRAMSHIFT_RETURN_WINDOW
    int movable, in_ram;
    unsigned phase_returns;
    uint64_t retention_value;
#endif
#endif
} Block;
static Block blocks[MAX_BLOCKS];
static size_t count, charge, bytes, gran;
#ifdef VRAMSHIFT_RETURN_WINDOW
#include "pressure_policy.h"
/* Logical charge includes both tiers. This counter includes only live
   GPU-accessible host mappings and never credits ordinary snapshots. */
static size_t ram_mapped;
#endif
static size_t pinned_bytes, pin_limit, cold_bytes;
static int extended_reports, fast_save, incremental;
#ifdef NVSB_APP
static int adaptive;
#endif
static size_t copied_bytes;
static U64 mutations;
enum TransferMode { SERIAL, VECTOR, STAGED, PARALLEL };
static enum TransferMode transfer_mode = PARALLEL;
static CUcontext context, submission_context;
static SRWLOCK capture_guard = SRWLOCK_INIT;
static HANDLE input, output;
static SRWLOCK gate = SRWLOCK_INIT, heap = SRWLOCK_INIT;
static CONDITION_VARIABLE changed = CONDITION_VARIABLE_INIT;
static unsigned calls;
static int running, requested, test_pressure, probing;
#define PROBE_MS 64
static volatile LONG captures, incompatible;

static void hold_residency(const char *reason) {
    if (!InterlockedExchange(&incompatible, 1)) {
        fprintf(stderr, "VRAMShift: cannot park (%s)\n", reason);
        fflush(stderr);
    }
}

static U64 epoch, last, submissions, queries;
static volatile LONG64 graphs;
static const CUmemAllocationProp prop = {
    .type = CU_MEM_ALLOCATION_TYPE_PINNED,
    .location = { .type = CU_MEM_LOCATION_TYPE_DEVICE, .id = 0 }
};

static void send_line(const char *s) {
#ifdef NVSB_APP
    if (automatic) {
        if (!strcmp(s, "need\n")) SetEvent(wake);
        return;
    }
#endif
    DWORD written;
    DWORD n = (DWORD)strlen(s);
    if (!WriteFile(output, s, n, &written, NULL) || written != n) _Exit(71);
}

/* Test processes only. No success message follows an uncertain driver result. */
static _Noreturn void fault(const char *what, int code) {
#ifdef NVSB_APP
    if (automatic && setup_thread == GetCurrentThreadId()) longjmp(setup_failure, 1);
#endif
#ifdef NVSB_BENCH
    fprintf(stderr, "CUDA failure at %s: %d\n", what, code);
    fflush(stderr);
    _Exit(70);
#else
    char msg[256];
    snprintf(msg, sizeof msg, "fault %s %d\n", what, code);
    send_line(msg);
    _Exit(70);
#endif
}
#define CUDA(call) do { CUresult rc_ = (call); if (rc_ != CUDA_SUCCESS) fault(#call, rc_); } while (0)
#define MH(call) do { MH_STATUS ms_ = (call); if (ms_ != MH_OK) fault(#call, ms_); } while (0)

static PFN_cuGetProcAddress query;
static void *entry(const char *name, int version) {
    CUdriverProcAddressQueryResult status;
    void *fn = NULL;
    CUDA(query(name, &fn, version, CU_GET_PROC_ADDRESS_LEGACY_STREAM, &status));
    if (!fn || status != CU_GET_PROC_ADDRESS_SUCCESS) fault(name, status);
    return fn;
}

#define PLAIN(X) \
 X(DeviceGetUuid,11040) X(CtxGetCurrent,4000) X(CtxGetDevice,2000) X(CtxPushCurrent,4000) X(CtxPopCurrent,4000) \
 X(MemAllocHost,3020) X(MemFreeHost,2000) X(StreamCreate,2000) X(StreamQuery,2000) X(StreamDestroy,4000) X(StreamSynchronize,2000) \
 X(EventCreate,2000) X(EventQuery,2000) \
 X(CtxSynchronize,2000) X(MemGetAllocationGranularity,10020) X(MemAddressReserve,10020) \
 X(MemAddressFree,10020) X(MemCreate,10020) X(MemMap,10020) X(MemRelease,10020) \
 X(MemSetAccess,10020) X(MemGetAccess,10020) X(MemUnmap,10020) X(MemRetainAllocationHandle,11000)
#define TRACKED(X) \
 X(MemAlloc,3020) X(MemFree,3020) X(MemGetInfo,3020) \
 SUBMIT(X)
#define SUBMIT(X) \
 X(LaunchCooperativeKernel,9000) \
 X(MemsetD2D8,3020) X(MemsetD2D8Async,3020) X(MemsetD2D16,3020) X(MemsetD2D16Async,3020) \
 X(MemsetD2D32,3020) X(MemsetD2D32Async,3020) \
 X(LaunchKernel,4000) X(LaunchKernelEx,11060) X(GraphLaunch,10000) \
 X(MemcpyPeer,4000) X(MemcpyPeerAsync,4000) X(Memcpy3DPeer,4000) X(Memcpy3DPeerAsync,4000) \
 X(Memcpy,4000) X(MemcpyAsync,4000) \
 X(MemcpyHtoD,3020) X(MemcpyHtoDAsync,3020) X(MemcpyDtoH,3020) X(MemcpyDtoHAsync,3020) \
 X(MemcpyDtoD,3020) X(MemcpyDtoDAsync,3020) X(Memcpy2D,3020) X(Memcpy2DAsync,3020) \
 X(Memcpy3D,3020) X(Memcpy3DAsync,3020) X(MemsetD8,3020) X(MemsetD8Async,3020) \
 X(MemsetD16,3020) X(MemsetD16Async,3020) X(MemsetD32,3020) X(MemsetD32Async,3020)
#define DECLARE(name,v) static PFN_cu##name real_##name;
PLAIN(DECLARE)
TRACKED(DECLARE)

#include "gpu_identity.h"
#ifdef VRAMSHIFT_RETURN_WINDOW
#include "auto_window.h"
#include "phase_windows.h"
#endif
static void observe_context(CUcontext ctx);
#include "transfer.h"
#ifdef NVSB_APP
#include "remote.h"
#endif

/* Only the separately compiled profiling DLL times API calls. The normal
 * build has no per-call clock, logging or extra environment switches. */
#ifdef NVSB_COSTS
static volatile LONG64 gate_ticks, context_ticks, snapshot_ticks, map_ticks,
    release_ticks, query_ticks, poll_ticks, transfer_ticks;
static LONG64 tick(void) {
    LARGE_INTEGER now;
    QueryPerformanceCounter(&now);
    return now.QuadPart;
}
#define START(var) LONG64 var = tick()
#define END(var, counter) InterlockedAdd64(&counter##_ticks, tick() - var)
static void print_costs(void) {
    LARGE_INTEGER freq;
    QueryPerformanceFrequency(&freq);
    /* Query counters are protected by the heap lock, not the submission
       gate. Skip a busy sample instead of waiting while holding the gate. */
    if (!TryAcquireSRWLockShared(&heap)) return;
    U64 query_count = queries;
    ReleaseSRWLockShared(&heap);
    fprintf(stderr, "VRAMSHIFT_COSTS %lld %lld %lld %lld %lld %lld %lld %lld %lld %llu %llu\n",
        freq.QuadPart, gate_ticks, context_ticks, snapshot_ticks, map_ticks,
        release_ticks, query_ticks, poll_ticks, transfer_ticks, submissions, query_count);
    fflush(stderr);
}
#else
#define START(var) ((void)0)
#define END(var,counter) ((void)0)
#endif

/* Gate held on entry, released on return. */
static void admit_call(int may_write) {
    START(context_time);
    /* The marker must cover every intercepted submission, including work
       before the first tracked allocation and after the last free. */
    CUcontext current = NULL;
    if (real_CtxGetCurrent(&current) != CUDA_SUCCESS ||
        (gpu_count==1 && submission_context && current && submission_context != current))
        hold_residency("submission context");
    if (gpu_count>1) observe_context(current);
    if (current && !submission_context) submission_context = current;
    END(context_time, context);
    calls++;
    if (may_write && !++mutations) fault("mutation-wrap", -1);
    if (!++submissions) fault("submission-wrap", -1);
    ReleaseSRWLockExclusive(&gate);
}

enum CallType { CALL_RANGE, CALL_OPAQUE, CALL_GROW, CALL_CAPTURE, CALL_GRAPH, CALL_RECHECK, CALL_ASYNC };
#ifdef VRAMSHIFT_RETURN_WINDOW
static int elastic_growth(size_t n, int async);
#endif
#ifdef NVSB_APP
/* Snapshotted only at a drained single-device sample. */
static size_t auto_gran;
#endif
static void begin_observed(int may_write, enum CallType kind, size_t allocation) {
    START(entry_time);
    AcquireSRWLockExclusive(&gate);
    END(entry_time, gate);
#ifdef VRAMSHIFT_GRAPH_PACING
    if (kind == CALL_GRAPH && automatic && running && !incompatible && !probing &&
        !captures && !admission.capture_held && !calls && (admission.seat == 1 || admission.seat == 2)) {
        DWORD delay = pace_delay(GetTickCount64());
        if (delay) SleepConditionVariableSRW(&changed, &gate, delay, 0);
    }
#endif
    /* Give queued GPU work one short chance to drain. A timeout, a
       spurious wake or a racing retry MUST let this call through if still
       running. A graph may depend on precisely this host submission. */
    if (running && probing)
        SleepConditionVariableSRW(&changed, &gate, PROBE_MS + 16, 0);
#ifdef NVSB_APP
    if (kind != CALL_RANGE && remote_mode) remote_opaque = 1;
#else
    (void)kind;
    (void)allocation;
#endif
    for (;;) {
        if (running) {
#ifdef NVSB_APP
            int growing = kind == CALL_GROW || kind == CALL_ASYNC;
#ifdef VRAMSHIFT_RETURN_WINDOW
            if (growing && admission.elastic && elastic_growth(allocation, kind == CALL_ASYNC)) break;
#endif
            if (((kind == CALL_RECHECK || growing) &&
                 !admit_growth(growing, kind == CALL_RECHECK,
                               automatic && !incompatible && !captures,
                               kind == CALL_ASYNC ? 0 : allocation, auto_gran)) ||
                (kind == CALL_CAPTURE && !can_capture())) {
                /* Leave admission open while requesting space. The control
                   thread must be able to drain us and release our slot. */
                SleepConditionVariableSRW(&changed, &gate, 10, 0);
                continue;
            }
#endif
            break;
        }
        if (!requested) {
            requested = 1;
            send_line("need\n");
        }
        if (!SleepConditionVariableSRW(&changed, &gate, INFINITE, 0)) fault("wait", GetLastError());
    }
    admit_call(may_write);
}

static void begin_call(int may_write) { begin_observed(may_write, CALL_RANGE, 0); }
static void enter(void) { begin_observed(1, CALL_OPAQUE, 0); }
#ifdef NVSB_APP
static void grow(void) {
    begin_observed(1, CALL_GROW, 0);
#ifdef VRAMSHIFT_RETURN_WINDOW
    if (automatic) {
        AcquireSRWLockExclusive(&heap);
        window_growth(0);
        ReleaseSRWLockExclusive(&heap);
    }
#endif
}
static void grow_vmm(size_t n) { begin_observed(1, CALL_GROW, n); }
#endif

static void leave(void) {
    START(exit_time);
    AcquireSRWLockExclusive(&gate);
    last = GetTickCount64();
    --calls;
#ifdef NVSB_APP
    if (!calls && !captures && admission.capture_held) release_capture();
#endif
    ReleaseSRWLockExclusive(&gate);
    END(exit_time, gate);
}

#ifdef NVSB_APP
#define THREAD_WRAP(name, signature, args) \
 static PFN_cu##name thread_##name; \
 static CUresult CUDAAPI per_thread_##name signature { \
     enter(); CUresult result = thread_##name args; leave(); return result; \
 }
#else
#define THREAD_WRAP(name, signature, args)
#endif
#define WRAP(name, signature, args) \
 THREAD_WRAP(name, signature, args) \
 static CUresult CUDAAPI track_##name signature { \
     enter(); CUresult result = real_##name args; leave(); return result; \
 }
WRAP(LaunchCooperativeKernel,(CUfunction f,unsigned x,unsigned y,unsigned z,unsigned a,unsigned b,
                  unsigned c,unsigned m,CUstream s,void **p),(f,x,y,z,a,b,c,m,s,p))
#ifdef VRAMSHIFT_RETURN_WINDOW
/* Driver-backed sessions opt in before any allocation. Managed calls
 * pin an ordinary in-flight reference before any CUDA timing probe and
 * keep it until after recording. No scheduler lock is held in between. */
#define PH_IMPL(prefix,fn,name,sig,args,op,stream,n,shape,admit,implicit) \
 static CUresult CUDAAPI prefix##name sig { \
    CUstream boundary = phase_mode ? (stream) : NULL; \
    if (!boundary) boundary = implicit; \
    if (!phase_driver()) { admit; } \
    int sample = phase_mode ? phase_before(op,boundary,n) : 0; \
    CUresult rc = fn##name args; \
    if (sample) phase_after(sample,op,boundary,(uintptr_t)(shape),rc); \
    if (!phase_driver()) { \
        if ((op) == PH_GRAPH && rc == CUDA_SUCCESS) InterlockedIncrement64(&graphs); \
        leave(); \
    } \
    return rc; \
 }
#define PH_WRAP(name,sig,args,op,stream,n,shape,admit) \
 static PFN_cu##name thread_##name; \
 PH_IMPL(track_,real_,name,sig,args,op,stream,n,shape,admit,CU_STREAM_LEGACY) \
 PH_IMPL(per_thread_,thread_,name,sig,args,op,stream,n,shape,admit,CU_STREAM_PER_THREAD)
PH_WRAP(LaunchKernel,(CUfunction f,unsigned x,unsigned y,unsigned z,unsigned a,unsigned b,unsigned c,
        unsigned m,CUstream s,void **p,void **e),(f,x,y,z,a,b,c,m,s,p,e),PH_KERNEL,s,0,f,enter())
PH_WRAP(LaunchKernelEx,(const CUlaunchConfig *config,CUfunction f,void **p,void **e),
        (config,f,p,e),PH_KERNEL,(config ? config->hStream : NULL),0,f,enter())
PH_WRAP(GraphLaunch,(CUgraphExec g,CUstream s),(g,s),PH_GRAPH,s,0,g,begin_observed(1,CALL_GRAPH,0))
#else
WRAP(LaunchKernel,(CUfunction f,unsigned x,unsigned y,unsigned z,unsigned a,unsigned b,unsigned c,
                  unsigned m,CUstream s,void **p,void **e),(f,x,y,z,a,b,c,m,s,p,e))
WRAP(LaunchKernelEx,(const CUlaunchConfig *config,CUfunction f,void **p,void **e),(config,f,p,e))
#ifdef VRAMSHIFT_GRAPH_PACING
static PFN_cuGraphLaunch thread_GraphLaunch;
static CUresult CUDAAPI per_thread_GraphLaunch(CUgraphExec g, CUstream s) {
    begin_observed(1, CALL_GRAPH, 0);
    CUresult result = thread_GraphLaunch(g, s);
    leave();
    return result;
}
#else
THREAD_WRAP(GraphLaunch,(CUgraphExec g,CUstream s),(g,s))
#endif
static CUresult CUDAAPI track_GraphLaunch(CUgraphExec g, CUstream s) {
#ifdef VRAMSHIFT_GRAPH_PACING
    begin_observed(1, CALL_GRAPH, 0);
#else
    enter();
#endif
    CUresult rc = real_GraphLaunch(g, s);
    if (rc == CUDA_SUCCESS) InterlockedIncrement64(&graphs);
    leave();
    return rc;
}
#endif
/* One-dimensional copies and fills have explicit access ranges. All
 * other ordinary launches take the opaque path, including graph replay. */
#ifdef NVSB_APP
#define ACCESS(p,n) remote_access((CUdeviceptr)(uintptr_t)(p), (n))
#else
#define ACCESS(p,n) ((void)0)
#endif
#define RANGE_IMPL(prefix, fn, name, signature, args, write, ranges) \
 static CUresult CUDAAPI prefix##name signature { \
    begin_call(write); ranges; CUresult rc = fn##name args; leave(); return rc; \
 }
#ifdef NVSB_APP
#define RANGE_THREAD(name, signature, args, write, ranges) \
 static PFN_cu##name thread_##name; \
 RANGE_IMPL(per_thread_,thread_,name,signature,args,write,ranges)
#else
#define RANGE_THREAD(name, signature, args, write, ranges)
#endif
#define RANGE_PAIR(name,dst,src,write,ranges) \
 RANGE_THREAD(name,(dst d,src p,size_t n),(d,p,n),write,ranges) \
 RANGE_IMPL(track_,real_,name,(dst d,src p,size_t n),(d,p,n),write,ranges) \
 RANGE_THREAD(name##Async,(dst d,src p,size_t n,CUstream s),(d,p,n,s),write,ranges) \
 RANGE_IMPL(track_,real_,name##Async,(dst d,src p,size_t n,CUstream s),(d,p,n,s),write,ranges)
#ifdef VRAMSHIFT_TRACE_VOLUME
/* Counts submitted one-dimensional copy requests, including async requests.
 * No pointers or payloads. Graph-internal copies do not pass this boundary.
 * Compare cumulative snapshots only at quiescent request boundaries. */
static volatile LONG64 copy_calls[4], copy_bytes[4];
static void copy_volume(unsigned direction, size_t bytes) {
    InterlockedIncrement64(&copy_calls[direction]);
    InterlockedAdd64(&copy_bytes[direction], (LONG64)bytes);
}
static void print_volume(void) {
    fprintf(stderr, "VRAMSHIFT_VOLUME %lld %lld %lld %lld %lld %lld %lld %lld\n",
            copy_calls[0], copy_bytes[0], copy_calls[1], copy_bytes[1],
            copy_calls[2], copy_bytes[2], copy_calls[3], copy_bytes[3]);
    fflush(stderr);
}
#else
#define copy_volume(direction, bytes) ((void)0)
#endif
#ifdef VRAMSHIFT_TRACE_COPIES
/* Profiling build only. The private application log records a process-local
 * source ID, never a pointer or the contents of a buffer. A recycled pointer
 * can denote different data. These observations cannot authorize reuse. */
static void trace_copy(char kind, uintptr_t source, size_t bytes) {
    static SRWLOCK lock = SRWLOCK_INIT;
    static uintptr_t sources[16384];
    static unsigned ids[16384], count_sources, events;
    if (!source || bytes < 65536) return;
    AcquireSRWLockExclusive(&lock);
    if (events < 100000 && count_sources < 8192) {
        size_t i = ((source >> 8) ^ (source >> 22)) & 16383;
        while (sources[i] && sources[i] != source) i = (i + 1) & 16383;
        if (!sources[i]) {
            sources[i] = source;
            ids[i] = ++count_sources;
        }
        fprintf(stderr, "vrs-copy %c %u %zu\n", kind, ids[i], bytes);
        ++events;
        if (events == 100000 || count_sources == 8192) fprintf(stderr, "vrs-copy truncated\n");
    }
    ReleaseSRWLockExclusive(&lock);
}
#define TRACE_COPY(kind,p,n) trace_copy(kind,(uintptr_t)(p),(n))
#else
#define TRACE_COPY(kind,p,n) ((void)0)
#endif
RANGE_PAIR(Memcpy,CUdeviceptr,CUdeviceptr,1,ACCESS(d,n); ACCESS(p,n); TRACE_COPY('U',p,n); copy_volume(3,n))
RANGE_PAIR(MemcpyDtoD,CUdeviceptr,CUdeviceptr,1,ACCESS(d,n); ACCESS(p,n); copy_volume(2,n))
#ifdef VRAMSHIFT_FIXED_INPUT
#include "fixed_input_windows.h"
#else
#define fixed_upload(p,n) ((void)0)
#endif
#ifdef VRAMSHIFT_RETURN_WINDOW
#define PH_COPY(name,dst,src,write,ranges,op) \
 RANGE_THREAD(name,(dst d,src p,size_t n),(d,p,n),write,ranges) \
 RANGE_IMPL(track_,real_,name,(dst d,src p,size_t n),(d,p,n),write,ranges) \
 PH_WRAP(name##Async,(dst d,src p,size_t n,CUstream s),(d,p,n,s),op,s,n,0,begin_call(write);ranges)
PH_COPY(MemcpyHtoD,CUdeviceptr,const void *,1,ACCESS(d,n); TRACE_COPY('H',p,n); copy_volume(0,n); fixed_upload(p,n),PH_UPLOAD)
PH_COPY(MemcpyDtoH,void *,CUdeviceptr,0,ACCESS(p,n);copy_volume(1,n),PH_DOWNLOAD)
#undef PH_COPY
#undef PH_IMPL
#undef PH_WRAP
#else
RANGE_PAIR(MemcpyHtoD,CUdeviceptr,const void *,1,ACCESS(d,n); TRACE_COPY('H',p,n); copy_volume(0,n); fixed_upload(p,n))
RANGE_PAIR(MemcpyDtoH,void *,CUdeviceptr,0,ACCESS(p,n); copy_volume(1,n))
#endif
#undef fixed_upload
#undef TRACE_COPY
RANGE_PAIR(MemsetD8,CUdeviceptr,unsigned char,1,ACCESS(d,n))
RANGE_PAIR(MemsetD16,CUdeviceptr,unsigned short,1,ACCESS(d,n > SIZE_MAX/2 ? SIZE_MAX : n*2))
RANGE_PAIR(MemsetD32,CUdeviceptr,unsigned int,1,ACCESS(d,n > SIZE_MAX/4 ? SIZE_MAX : n*4))
#define FILL_2D(name,t) \
 WRAP(name,(CUdeviceptr d,size_t pitch,t value,size_t w,size_t h),(d,pitch,value,w,h)) \
 WRAP(name##Async,(CUdeviceptr d,size_t pitch,t value,size_t w,size_t h,CUstream s),(d,pitch,value,w,h,s))
FILL_2D(MemsetD2D8,unsigned char)
FILL_2D(MemsetD2D16,unsigned short)
FILL_2D(MemsetD2D32,unsigned int)
WRAP(Memcpy2D,(const CUDA_MEMCPY2D *p),(p))
WRAP(Memcpy2DAsync,(const CUDA_MEMCPY2D *p,CUstream s),(p,s))
/* Peer copies may be submitted with neither endpoint current. Include
   both in the same generation, including per-thread default streams. */
static void observe_peers(CUcontext a, CUcontext b) {
    AcquireSRWLockExclusive(&gate);
    if (gpu_count == 1 || !a || !b) hold_residency("untracked peer context");
    else { observe_context(a); observe_context(b); }
    ReleaseSRWLockExclusive(&gate);
}
#ifdef NVSB_APP
#define PEER_THREAD(name,sig,src,dst,args) \
 static PFN_cu##name thread_##name; \
 static CUresult CUDAAPI per_thread_##name sig { \
    enter(); observe_peers(src,dst); CUresult rc=thread_##name args; leave(); return rc; \
 }
#else
#define PEER_THREAD(name,sig,src,dst,args)
#endif
#define PEER(name,sig,src,dst,args) \
 PEER_THREAD(name,sig,src,dst,args) \
 static CUresult CUDAAPI track_##name sig { \
    enter(); observe_peers(src,dst); CUresult rc=real_##name args; leave(); return rc; \
 }
PEER(MemcpyPeer,(CUdeviceptr d,CUcontext dc,CUdeviceptr s,CUcontext sc,size_t n),sc,dc,(d,dc,s,sc,n))
PEER(MemcpyPeerAsync,(CUdeviceptr d,CUcontext dc,CUdeviceptr s,CUcontext sc,size_t n,CUstream t),sc,dc,(d,dc,s,sc,n,t))
PEER(Memcpy3DPeer,(const CUDA_MEMCPY3D_PEER *p),p?p->srcContext:NULL,p?p->dstContext:NULL,(p))
PEER(Memcpy3DPeerAsync,(const CUDA_MEMCPY3D_PEER *p,CUstream t),p?p->srcContext:NULL,p?p->dstContext:NULL,(p,t))
WRAP(Memcpy3D,(const CUDA_MEMCPY3D *p),(p))
WRAP(Memcpy3DAsync,(const CUDA_MEMCPY3D *p,CUstream s),(p,s))

#ifdef NVSB_APP
/* Unknown lifetimes cannot be parked. Leave automatic scheduling only
   after a successful call. An explicit supervisor retains its hold. */
#define HOLD(name, version, signature, args) \
    static PFN_cu##name thread_##name; \
    static CUresult CUDAAPI per_thread_##name signature { \
        grow(); CUresult rc = thread_##name args; \
        if (!automatic || rc == CUDA_SUCCESS) hold_residency("cu" #name); \
        leave(); return rc; \
    } \
    static PFN_cu##name original_##name; \
    static CUresult CUDAAPI hold_##name signature { \
        grow(); CUresult rc = original_##name args; \
        if (!automatic || rc == CUDA_SUCCESS) hold_residency("cu" #name); \
        leave(); return rc; \
    }
HOLD(MemAllocManaged,6000,(CUdeviceptr *p,size_t n,unsigned f),(p,n,f))
HOLD(LaunchHostFunc,10000,(CUstream s,CUhostFn f,void *p),(s,f,p))
HOLD(StreamAddCallback,5000,(CUstream s,CUstreamCallback f,void *p,unsigned flags),(s,f,p,flags))
#endif

/* New capture starts are the only submissions serialized with the probe.
   Counting the call before taking capture_guard also invalidates a racing
   marker. A successful begin remains visible until its matching end. */
#define BEGIN_CAPTURE(prefix, impl, name, signature, args) \
 static PFN_cu##name impl##name; \
 static CUresult CUDAAPI prefix##name signature { \
    begin_observed(1, CALL_CAPTURE, 0); \
    AcquireSRWLockShared(&capture_guard); \
    CUresult rc = impl##name args; \
    if (rc == CUDA_SUCCESS) InterlockedIncrement(&captures); \
    ReleaseSRWLockShared(&capture_guard); \
    leave(); return rc; \
 }
#define CAPTURE_HOOKS(prefix, impl) \
 BEGIN_CAPTURE(prefix,impl,StreamBeginCapture,(CUstream s,CUstreamCaptureMode m),(s,m)) \
 BEGIN_CAPTURE(prefix,impl,StreamBeginCaptureToGraph,(CUstream s,CUgraph g,const CUgraphNode *deps, \
    const CUgraphEdgeData *edges,size_t n,CUstreamCaptureMode m),(s,g,deps,edges,n,m)) \
 static PFN_cuStreamEndCapture impl##StreamEndCapture; \
 static CUresult CUDAAPI prefix##StreamEndCapture(CUstream s, CUgraph *graph) { \
    enter(); \
    CUresult rc = impl##StreamEndCapture(s, graph); \
    if (rc != CUDA_SUCCESS || InterlockedDecrement(&captures) < 0) hold_residency("incomplete capture"); \
    leave(); return rc; \
 }
#ifndef NVSB_BENCH
CAPTURE_HOOKS(hold_, original_)
CAPTURE_HOOKS(per_thread_, thread_)
#endif

#include "group_map.h"

static void drop_snapshot(Block *b) {
#ifdef NVSB_APP
    forget_tiles(b);
    free(b->sparse);
    if (b->page) {
        /* Snapshot capacity is fixed even when the live prefix shrinks. */
        b->request = b->span;
        free(b->page);
        b->page = NULL;
    }
    if (b->host_handle) { remote_drop(b); return; }
    if (b->disk) {
        free(b->disk);
        if (!VirtualFree(b->snapshot, 0, MEM_RELEASE)) fault("file-release", -1);
        return;
    }
#endif
    if (b->pinned) {
        CUDA(real_MemFreeHost(b->snapshot));
        pinned_bytes -= b->request;
    } else free(b->snapshot);
}

static CUresult make_snapshot(Block *b) {
    size_t n = b->request;
#ifdef NVSB_APP
    /* Automatic mode reserves transfer storage only at a handoff.
       Keep GPU allocations independent of host commit until a real handoff. */
    if (automatic) return CUDA_SUCCESS;
    if (remote_snapshot(b)) return CUDA_SUCCESS;
#endif
    if (pin_limit && n <= pin_limit - pinned_bytes - cold_bytes) {
        CUresult host_rc = real_MemAllocHost((void **)&b->snapshot, n);
        if (host_rc == CUDA_SUCCESS) {
            b->pinned = 1;
            pinned_bytes += n;
        } else if (host_rc != CUDA_ERROR_OUT_OF_MEMORY) return host_rc;
    }
#ifdef NVSB_APP
    if (!b->page && !b->pinned && backing.threshold && n >= TILE_BYTES) {
        b->disk = calloc(n / TILE_BYTES, sizeof(U64) * 2); /* active offsets, then search hints */
        if (b->disk) {
            b->snapshot = VirtualAlloc(NULL, n, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
            if (b->snapshot) return CUDA_SUCCESS;
            free(b->disk);
            b->disk = NULL;
        }
    }
#endif
    if (!b->pinned) b->snapshot = malloc(n);
    if (!b->snapshot) return CUDA_ERROR_OUT_OF_MEMORY;
    return CUDA_SUCCESS;
}

#ifdef NVSB_APP
#include "app_vmm.h"
#include "host_extension.h"

/* The reserved host backing covers a whole page. Transfer only to the end
 * of the last live allocation. A layout change invalidates even same-sized
 * tile descriptors and old generation shortcuts. */
static void pack_changed(Block *b) {
    forget_tiles(b);
    b->valid = b->skip = 0;
    b->heat = 0;
    bytes = bytes - b->request + b->page->end;
    b->request = b->page->end;
}

static int pack_existing(CUdeviceptr *ptr, size_t n, CUcontext ctx, CUdevice device) {
    Block *winner = NULL;
    size_t best = SIZE_MAX, offset = 0;
    for (size_t i = count; i; --i) {
        Block *b = &blocks[i-1];
        if (!b->page || b->origin != ctx || b->device != device || b->span != gran) continue;
        size_t off = pack_find(b->page, gran, n);
        if (off == gran) continue;
        size_t score = pack_score(b->page, gran, off, n);
        if (score < best) {
            best = score;
            winner = b;
            offset = off;
            if (!best) break;
        }
    }
    if (!winner) return 0;
    pack_insert(winner->page, offset, n);
    pack_changed(winner);
    *ptr = winner->ptr + offset;
    return 1;
}

/* Last free destroys the entire mapping, even when slot zero was released
 * earlier. Never forward an interior pointer to the device allocator. */
static CUresult free_packed(size_t i, CUdeviceptr ptr) {
    Block *b = &blocks[i];
    size_t offset = ptr - b->ptr;
    if (!pack_live(b->page, offset)) return CUDA_ERROR_INVALID_VALUE;
    CUcontext ctx;
    CUDA(real_CtxGetCurrent(&ctx));
    if (ctx != b->origin) return CUDA_ERROR_INVALID_CONTEXT;
    CUDA(real_CtxSynchronize());
    if (!pack_remove(b->page, offset)) fault("packed-free", -1);
    if (b->page->used) {
        pack_changed(b);
    } else {
        CUDA(real_MemUnmap(b->ptr, b->span));
        CUDA(real_MemAddressFree(b->ptr, b->span));
        bytes -= b->request;
        device_charge[b->device] -= b->span;
        charge -= b->span;
        drop_snapshot(b);
        *b = blocks[--count];
        if (!count && pool.chunk) pool_destroy();
    }
    return CUDA_SUCCESS;
}
#else
#define incomplete_mapping() 0
#define split_backing() ((void)0)
#define join_backing() ((void)0)
#endif

#ifdef NVSB_APP
static void drain_async(void);
#endif
#include "safe_point.h"
#include "group_pause.h"
static U64 peers[MAX_GPUS];
#ifdef NVSB_APP
#include "peer_access.h"
#endif
#ifdef VRAMSHIFT_RETURN_WINDOW
#include "pressure_map.h"
#else
#define map_private(b, sync, due) map_block(b)
#define pressure_forget(b) ((void)0)
#endif

static CUresult allocate(CUdeviceptr *ptr, size_t n, int synchronous) {
    if (!ptr || !n) return CUDA_ERROR_INVALID_VALUE;
    CUcontext current;
    CUdevice device;
    CUDA(real_CtxGetCurrent(&current));
    CUDA(real_CtxGetDevice(&device));
    if (!current || !allowed_device(device) || (gpu_count == 1 && context && context != current)) {
        hold_residency("allocation context");
        return CUDA_ERROR_NOT_SUPPORTED;
    }
    if (!gran || gpu_count > 1) {
        CUmemAllocationProp home = prop;
        home.location.id = device;
        CUDA(real_MemGetAllocationGranularity(&gran, &home, CU_MEM_ALLOC_GRANULARITY_MINIMUM));
    }
    if (!gran || gran > CAP || n > SIZE_MAX - gran) return CUDA_ERROR_OUT_OF_MEMORY;
    size_t span = ((n + gran - 1) / gran) * gran;
#ifdef NVSB_APP
    if (small_route(&small_ledger, automatic, synchronous,
                    gpu_count == 1 && !captures && !incompatible, n, gran)) {
#ifdef VRAMSHIFT_RETURN_WINDOW
        /* Driver growth has no known physical bound. Return any optional
           cache before entering CUDA and never count this as parked space. */
        window_growth(0);
#endif
        CUresult rc = real_MemAlloc(ptr, n);
        if (rc == CUDA_SUCCESS) small_record(&small_ledger, *ptr);
        return rc;
    }
    /* A fit in a paid-for page needs neither table space nor new credit. */
    int pack = compact_pages && gpu_count == 1 && !remote_mode && !host_limit &&
        !captures && !incompatible && !peers[device] && pack_eligible(gran, n);
    if (pack && pack_existing(ptr, n, current, device)) return CUDA_SUCCESS;
    if (host_limit) {
        size_t prefix = device_prefix(device, span);
        if (prefix < span) {
            CUresult rc = extend_allocation(ptr, span, prefix, current, device);
            if (rc == CUDA_SUCCESS || span > remaining(device)) return rc;
            /* Optional headroom failed. A normal allocation still fits. */
        }
    }
#else
    (void)synchronous;
#endif
    if (count == MAX_BLOCKS) return CUDA_ERROR_OUT_OF_MEMORY;
#ifdef VRAMSHIFT_RETURN_WINDOW
    window_growth(span);
    size_t room = remaining(device);
    if (span > room && (!pressure_eligible(synchronous) || span - room > pressure_room()))
        return CUDA_ERROR_OUT_OF_MEMORY;
#else
    if (span > remaining(device)) return CUDA_ERROR_OUT_OF_MEMORY;
#endif
#ifdef NVSB_APP
    /* One client reservation, many independently reclaimable mappings.
       Never split handles created or owned by the application. */
    size_t width = ((64ull << 20) / gran) * gran;
#ifdef VRAMSHIFT_RETURN_WINDOW
    if (automatic) width = ((256ull << 20) / gran) * gran;
#endif
    if (split_allocations && width && span > width &&
        (span + width - 1) / width <= MAX_BLOCKS - count) {
        CUdeviceptr base;
        CUresult rc = real_MemAddressReserve(&base, span, 0, 0, 0);
        if (rc != CUDA_SUCCESS) return rc;
        size_t original = count;
        for (size_t offset = 0; offset < span; offset += width) {
            Block part = { .origin=current, .device=device, .peer_write=peers[device], .allocation = base, .ptr = base + offset,
                .request = n - offset < width ? n - offset : width,
                .span = span - offset < width ? span - offset : width };
            rc = make_snapshot(&part);
            if (rc == CUDA_SUCCESS) {
                rc = map_private(&part, synchronous, offset);
                if (rc != CUDA_SUCCESS) drop_snapshot(&part);
            }
            if (rc != CUDA_SUCCESS) {
                while (count > original) {
                    Block *prev = &blocks[--count];
                    CUDA(real_MemUnmap(prev->ptr, prev->span));
                    pressure_forget(prev);
                    drop_snapshot(prev);
                }
                CUDA(real_MemAddressFree(base, span));
                return rc;
            }
            blocks[count++] = part;
        }
        context = current;
        device_charge[device] += span;
        charge += span;
        bytes += n;
        *ptr = base;
        return CUDA_SUCCESS;
    }
#endif
    Block b = { .origin=current, .device=device, .peer_write=peers[device], .request = n, .span = span };
    START(snap_time);
    CUresult host;
#ifdef NVSB_APP
    if (pack && (b.page = calloc(1, sizeof(*b.page)))) {
        b.request = span;
        host = make_snapshot(&b);
        b.request = n;
        if (host == CUDA_SUCCESS) pack_insert(b.page, 0, n);
        else {
            free(b.page);
            b.page = NULL;
            if (host == CUDA_ERROR_OUT_OF_MEMORY) host = make_snapshot(&b);
        }
    } else
#endif
    host = make_snapshot(&b);
    END(snap_time, snapshot);
    if (host != CUDA_SUCCESS) return host;
    START(map_time);
    CUresult rc = real_MemAddressReserve(&b.ptr, span, 0, 0, 0);
    if (rc == CUDA_SUCCESS) {
        rc = map_private(&b, synchronous, 0);
        if (rc != CUDA_SUCCESS) CUDA(real_MemAddressFree(b.ptr, span));
    }
    END(map_time, map);
    if (rc != CUDA_SUCCESS) { drop_snapshot(&b); return rc; }
    context = current;
    device_charge[device] += span;
    charge += span;
    bytes += n;
    blocks[count++] = b;
    *ptr = b.ptr;
    return CUDA_SUCCESS;
}

#ifdef NVSB_APP
static void retire_ready(void);
#endif
static CUresult CUDAAPI track_MemAlloc(CUdeviceptr *ptr, size_t n) {
    begin_observed(1, CALL_GROW, n);
    AcquireSRWLockExclusive(&heap);
#ifdef NVSB_APP
    if (automatic) retire_ready();
#endif
    int native = automatic && incompatible;
#ifdef VRAMSHIFT_RETURN_WINDOW
    if (native) window_growth(0);
#endif
    CUresult rc = native ? real_MemAlloc(ptr, n) : allocate(ptr, n, 1);
    if (automatic && !native && rc == CUDA_ERROR_NOT_SUPPORTED) {
        hold_residency("unsupported allocation");
        rc = real_MemAlloc(ptr, n);
    }
#ifdef VRAMSHIFT_RETURN_WINDOW
    if (rc == CUDA_SUCCESS) window_observe();
#endif
    ReleaseSRWLockExclusive(&heap);
    leave();
    return rc;
}

static size_t find_mapping(CUdeviceptr ptr) {
    size_t i = 0;
    if (count && ptr && blocks[count-1].ptr == ptr) i = count-1;
    while (i < count && blocks[i].ptr != ptr) {
#ifdef NVSB_APP
        if (blocks[i].page && ptr > blocks[i].ptr && ptr - blocks[i].ptr < blocks[i].span) break;
#endif
        ++i;
    }
    return i;
}

/* Caller holds heap. A completed stream event supplies the fence only
   for its own allocation. A synchronous free retains its original fence. */
static CUresult release_mapping(size_t i, CUdeviceptr ptr, int ordered) {
    CUresult rc = CUDA_SUCCESS;
#ifdef NVSB_APP
    size_t ext = extension_index(ptr);
    if (i < count && blocks[i].retirement && !ordered) return CUDA_ERROR_INVALID_VALUE;
    if (ext < extension_count) free_extension(ext);
    else if (i < count && blocks[i].page) rc = free_packed(i, ptr);
    else if (i < count && blocks[i].allocation == ptr && ptr) {
        if (!ordered) CUDA(real_CtxSynchronize());
        size_t total = 0;
        for (size_t j = 0; j < count;) {
            if (blocks[j].allocation != ptr) { j++; continue; }
            Block part = blocks[j];
            CUDA(real_MemUnmap(part.ptr, part.span));
            pressure_forget(&part);
            device_charge[part.device] -= part.span;
            total += part.span;
            bytes -= part.request;
            drop_snapshot(&part);
            blocks[j] = blocks[--count];
        }
        charge -= total;
        CUDA(real_MemAddressFree(ptr, total));
        if (!count && pool.chunk) pool_destroy();
    }
    else if (i < count && (blocks[i].direct || blocks[i].allocation)) rc = CUDA_ERROR_INVALID_VALUE;
    else
#endif
    if (i == count) {
        rc = real_MemFree(ptr);
#ifdef NVSB_APP
        if (automatic && rc == CUDA_SUCCESS) small_forget(&small_ledger, ptr, 1);
#endif
    }
    else {
        Block b = blocks[i];
        if (!ordered) CUDA(real_CtxSynchronize());
        CUDA(real_MemUnmap(b.ptr, b.span));
        pressure_forget(&b);
        CUDA(real_MemAddressFree(b.ptr, b.span));
        drop_snapshot(&b);
        device_charge[b.device] -= b.span;
        charge -= b.span;
        bytes -= b.request;
        blocks[i] = blocks[--count];
        if (!count && pool.chunk) pool_destroy();
    }
    return rc;
}

#ifdef NVSB_APP
#include "auto_async.h"
#ifdef VRAMSHIFT_RETURN_WINDOW
/* Gate held. No other admitted call may spend the same sample. Native
 * pool pages are charged even when idle, never presumed released just
 * because a stream-ordered free has been submitted. */
static int elastic_growth(size_t n, int async) {
    if (!n || !automatic || incompatible || captures || admission.capture_held ||
        admission.solo || admission.seat != 2 || gpu_count != 1 || !pool_attr || calls) return 0;
    CUcontext current = NULL;
    CUdevice device;
    CUmemoryPool pool = NULL, selected = NULL;
    cuuint64_t reserved = 0;
    size_t available = 0, total = 0;
    if (real_CtxGetCurrent(&current) || !current || (context && current != context) ||
        real_CtxGetDevice(&device) || device != 0 || default_pool(&pool, device) || !pool ||
        (async && (current_pool(&selected, device) || selected != pool)) ||
        pool_attr(pool, CU_MEMPOOL_ATTR_RESERVED_MEM_CURRENT, &reserved) ||
        real_MemGetInfo(&available, &total) || available > total || total > INT64_MAX ||
        total < auto_margin || admission.elastic > total - auto_margin ||
        !TryAcquireSRWLockShared(&heap)) return 0;
    size_t unit = gran;
    int known = unit || !real_MemGetAllocationGranularity(&unit, &prop, CU_MEM_ALLOC_GRANULARITY_MINIMUM);
    size_t small = (size_t)small_ledger.spent * auto_small_bytes;
    int fits = known && reserved <= UINT64_MAX - small &&
        elastic_fits(admission.elastic, charge, reserved + small, available, n, unit);
    if (fits && charge + reserved + small > pair_stats.peak)
        pair_stats.peak = charge + reserved + small;
#ifdef VRAMSHIFT_TRACE_PRESSURE
    if (!fits) fprintf(stderr, "ELASTIC growth: n=%zu tracked=%zu reserved=%llu free=%zu\n",
        n, charge>>20, (unsigned long long)(reserved>>20), available>>20);
#endif
    ReleaseSRWLockShared(&heap);
    return fits;
}
#endif
#endif
#ifdef VRAMSHIFT_RETURN_WINDOW
#include "pressure_active.h"
#endif

static CUresult CUDAAPI track_MemFree(CUdeviceptr ptr) {
    enter();
    AcquireSRWLockExclusive(&heap);
#ifdef VRAMSHIFT_RETURN_WINDOW
    size_t prior_charge = charge;
#endif
    START(release_time);
    CUresult rc = release_mapping(find_mapping(ptr), ptr, 0);
    END(release_time, release);
#ifdef VRAMSHIFT_RETURN_WINDOW
    if (ram_mapped && pressure_anchor && prior_charge > pressure_peak) pressure_peak = prior_charge;
    int promote = automatic && rc == CUDA_SUCCESS && ram_mapped && !captures && !incompatible &&
        charge < prior_charge && pressure_return_due(pressure_anchor, pressure_peak, charge);
#ifdef VRAMSHIFT_TRACE_PRESSURE
    if (ram_mapped && prior_charge != charge)
        fprintf(stderr, "RETURN anchor=%zu prior=%zu now=%zu promote=%d\n",
            pressure_anchor>>20, prior_charge>>20, charge>>20, promote);
#endif
#endif
    ReleaseSRWLockExclusive(&heap);
#ifdef VRAMSHIFT_RETURN_WINDOW
    if (promote) {
        size_t free_now, total;
        pressure_balance(&free_now, &total, 1);
    }
#endif
    leave();
    return rc;
}

#ifdef VRAMSHIFT_PRESSURE_LAB
#include "pressure_lab.h"
#endif
static CUresult CUDAAPI track_MemGetInfo(size_t *available, size_t *total) {
    /* Ask the driver after gaining the GPU. This includes non-scheduled
       allocations and avoids reporting a hard-coded board capacity. */
    if (automatic) {
        begin_call(0);
#ifdef NVSB_APP
        AcquireSRWLockExclusive(&heap);
        retire_ready();
        ReleaseSRWLockExclusive(&heap);
#endif
        CUresult actual = real_MemGetInfo(available, total);
#ifdef VRAMSHIFT_RETURN_WINDOW
        /* Leave the reader before asking for both seats. A waiting reader
           must never prevent the very checkpoint that would unblock it.
           Re-sample after each stage. Never add projected free space. */
        unsigned pending = CONSOLIDATE | RECALL | RELOCATE;
        int recovering = 0;
        while (actual == CUDA_SUCCESS && available && total && available != total) {
            QueryStep step = next_query(&pending, window_low(*available, *total));
            if (step == REPORT) break;
            recovering = 1;
            if (step == CONSOLIDATE) {
                AcquireSRWLockShared(&gate);
                int shared = preflight_shared(!incompatible && !captures);
                ReleaseSRWLockShared(&gate);
                if (!shared) continue;
                if (pair_elastic && pool_attr && TryAcquireSRWLockExclusive(&capture_guard)) {
                    AcquireSRWLockExclusive(&heap);
                    if (scratch_pool && !captures && !incompatible) trim_pool(scratch_pool, 0);
                    ReleaseSRWLockExclusive(&heap);
                    ReleaseSRWLockExclusive(&capture_guard);
                    actual = real_MemGetInfo(available, total);
                    if (actual != CUDA_SUCCESS || !window_low(*available, *total)) continue;
#ifdef VRAMSHIFT_TRACE_PRESSURE
                    fprintf(stderr, "ELASTIC low: free=%zu total=%zu\n", *available>>20, *total>>20);
#endif
                }
                leave();
                begin_observed(0, CALL_RECHECK, 0);
                actual = real_MemGetInfo(available, total);
            } else if (step == RECALL) {
                AcquireSRWLockExclusive(&heap);
                unsigned recall = auto_recall_query[facts(*available <= *total,
                    !!window_allowance, !captures && !incompatible, 1)];
                if (recall) window_growth(0);
                ReleaseSRWLockExclusive(&heap);
                if (recall) actual = real_MemGetInfo(available, total);
            } else {
                actual = pressure_balance(available, total, 0);
            }
        }
        if (actual != CUDA_SUCCESS) record_recovery(MEM_DRIVER);
        else if (recovering && (pending & RELOCATE)) record_recovery(MEM_RECOVERED);
#endif
        leave();
#ifdef VRAMSHIFT_PRESSURE_LAB
        if (actual == CUDA_SUCCESS && available && total && available != total)
            pressure_query(available, *total);
#endif
        return actual;
    }
    START(query_time);
    CUresult rc = real_MemGetInfo(available, total);
    if (rc == CUDA_SUCCESS && available && total) {
        AcquireSRWLockExclusive(&heap);
        CUdevice device = 0;
        if (gpu_count == 1 || (real_CtxGetDevice(&device) == CUDA_SUCCESS && allowed_device(device))) {
            *total = gpu_count == 1 ? CAP : limits[device];
            *available = remaining(device);
#ifdef NVSB_APP
            if (host_limit) {
                *total += host_limit;
                *available += extension_room();
            }
#endif
        } else hold_residency("unknown memory device");
        queries++;
        ReleaseSRWLockExclusive(&heap);
    }
    END(query_time, query);
    return rc;
}

/* Only the control thread maps or unmaps during handoffs. GPU calls wait
 * until the broker has accepted the restoration. Each next stage requires
 * a matching command and a completed preceding stage. */
static void report(const char *name) {
    if (automatic) return;
    char line[256];
    /* Never wait for an allocator while holding the submission gate. A
       concurrent heap update makes the current reclaim estimate unknown. */
    if (!running || !calls) AcquireSRWLockShared(&heap);
    else if (!TryAcquireSRWLockShared(&heap)) {
        snprintf(line, sizeof line, "%s %llu 0 0 0 %llu 0 %llu %llu%s\n", name, epoch,
                 submissions, GetTickCount64() - last, (U64)graphs, extended_reports ? " 0 0 0" : "");
        send_line(line);
        return;
    }
    size_t num = count, saved = bytes, span = charge;
#ifdef NVSB_APP
    reclaimable(&num, &saved, &span);
#endif
    snprintf(line, sizeof line, "%s %llu %zu %zu %zu %llu %llu %llu %llu\n",
             name, epoch, num, saved, span, submissions, queries, GetTickCount64() - last, (U64)graphs);
#ifdef NVSB_APP
    if (extended_reports) {
        size_t n = strlen(line) - 1;
        snprintf(line+n, sizeof(line)-n, " %zu %zu %zu\n", charge, pinned_bytes,
                 !strcmp(name, "copied") ? copied_bytes : 0);
        if (remote_mode && !strcmp(name, "status")) {
            n = strlen(line) - 1;
            snprintf(line+n, sizeof(line)-n, " %zu %zu\n", remote_bytes(), host_used);
        }
        if (adaptive && !strcmp(name, "copied")) {
            n = strlen(line) - 1;
            snprintf(line+n, sizeof(line)-n, " %llu %llu %llu %llu %llu\n",
                     stats.compared, stats.unchanged, stats.zeros, stats.filled, stats.delta);
        }
        if (adaptive && !strcmp(name, "restored")) {
            n = strlen(line) - 1;
            snprintf(line+n, sizeof(line)-n, " %llu %llu %llu\n",
                     stats.checked, stats.early, stats.filled);
        }
        if (backing.threshold && (!strcmp(name, "copied") || !strcmp(name, "restored") || !strcmp(name, "backed"))) {
            n = strlen(line) - 1;
            snprintf(line+n, sizeof(line)-n, " %zu\n", file_bytes());
        }
        if (remote_mode && !strcmp(name, "restored") && remote_bytes()) {
            n = strlen(line) - 1;
            snprintf(line+n, sizeof(line)-n, " 0 %zu\n", remote_bytes());
        }
        /* Measure after the gate closes, bypassing our synthetic memory
           view. Unknown headroom means zero optional retention. */
        if (adaptive && !strcmp(name, "drained")) {
            size_t free_vram = 0, total_vram = 0;
            if (gpu_count > 1 || !num || real_MemGetInfo(&free_vram, &total_vram) != CUDA_SUCCESS ||
                free_vram > total_vram) free_vram = total_vram = 0;
            n = strlen(line) - 1;
            snprintf(line+n, sizeof(line)-n, " %zu %zu\n", free_vram >> 20, total_vram >> 20);
            if (remote_mode) {
                n = strlen(line) - 1;
                snprintf(line+n, sizeof(line)-n, " %zu %zu\n", remote_bytes(), host_used);
            }
        }
    }
#endif
    ReleaseSRWLockShared(&heap);
    send_line(line);
}

/* Roll back every newly mapped block on pressure. The authoritative
 * snapshots and virtual reservations survive a retry of the same grant. */
static void unmap_checked(Block *b) {
    CUDA(real_MemUnmap(b->ptr, b->span));
    pressure_forget(b);
#ifdef NVSB_APP
    if (b->private_handle && !b->released) {
        if (b->handle_refs != 1 || !b->physical) fault("handle-ownership", -1);
        CUDA(real_MemRelease(b->physical));
        b->physical = 0;
    }
#endif
    CUmemGenericAllocationHandle probe;
    CUresult rc = real_MemRetainAllocationHandle(&probe, (void *)(uintptr_t)b->ptr);
    if (rc == CUDA_SUCCESS) {
        CUDA(real_MemRelease(probe));
        fault("mapping-still-present", -1);
    }
    if (rc != CUDA_ERROR_INVALID_VALUE && rc != CUDA_ERROR_NOT_FOUND) fault("mapping-probe", rc);
#ifdef NVSB_APP
    b->remote = 0;
#endif
}

static void save_serial(void) {
    size_t first = 0, end = count;
#ifdef NVSB_APP
    first = saving_first;
    end = saving_end;
#endif
    for (size_t i = first; i < end; i++) {
        Block *b = blocks + i;
        if (b->skip) continue;
#ifdef NVSB_APP
        if (b->sparse) {
            for (size_t off = 0; off < b->request; off += TILE_BYTES) {
                if (shadow_zero(b, off)) continue;
                size_t n = b->request - off;
                if (n > TILE_BYTES) n = TILE_BYTES;
                CUDA(real_MemcpyDtoH(shadow_at(b, off), b->ptr + off, n));
            }
            continue;
        }
#endif
        CUDA(real_MemcpyDtoH(b->snapshot, b->ptr, b->request));
    }
}

static int map_range(size_t first, size_t end) {
    for (size_t i = first; i < end; i++) {
        CUresult rc;
        if (test_pressure && i == 1) {
            test_pressure = 0;
            rc = CUDA_ERROR_OUT_OF_MEMORY;
        }
#ifdef NVSB_APP
        else if (remote_restore(&blocks[i])) rc = CUDA_SUCCESS;
#endif
        else {
            rc = map_block(&blocks[i]);
#ifdef VRAMSHIFT_RETURN_WINDOW
            if (rc == CUDA_ERROR_OUT_OF_MEMORY && blocks[i].movable)
                rc = pressure_map_host(&blocks[i]);
#endif
        }
        if (rc == CUDA_ERROR_OUT_OF_MEMORY) {
            while (i) unmap_checked(&blocks[--i]);
            return 0;
        }
        if (rc != CUDA_SUCCESS) fault("restore-map", rc);
    }
    return 1;
}

static int map_all(void) {
    size_t first = 0;
#ifdef NVSB_APP
    first = preloaded;
#endif
    return map_range(first, count);
}

static void upload_serial(void) {
    size_t first = 0;
#ifdef NVSB_APP
    first = restoring_first;
#endif
    for (size_t i = first; i < count; i++) {
#ifdef NVSB_APP
        Block *b = blocks + i;
        if (b->remote) continue;
        if (b->sparse) {
            for (size_t off = 0; off < b->request; off += TILE_BYTES) {
                size_t n = b->request - off;
                if (n > TILE_BYTES) n = TILE_BYTES;
                CUDA(real_MemcpyHtoD(b->ptr + off, shadow_at(b, off), n));
            }
            continue;
        }
#endif
        CUDA(real_MemcpyHtoD(blocks[i].ptr, blocks[i].snapshot, blocks[i].request));
    }
    CUDA(real_CtxSynchronize());
}

static VOID CALLBACK copy_lane(PTP_CALLBACK_INSTANCE instance, PVOID arg, PTP_WORK work) {
    (void)instance; (void)work;
    CUDA(real_CtxPushCurrent(context));
    size_t lane = (size_t)arg;
    if (lane < TRANSFER_SLOTS) pipeline(lane);
    else save_lane(lane - TRANSFER_SLOTS);
    CUcontext popped;
    CUDA(real_CtxPopCurrent(&popped));
}

static void parallel_copy(int saving) {
    PTP_WORK workers[TRANSFER_SLOTS - 1];
    for (size_t i = 0; i < TRANSFER_SLOTS - 1; ++i) {
        workers[i] = CreateThreadpoolWork(copy_lane, (void *)(i + (saving ? TRANSFER_SLOTS : 0)), NULL);
        if (!workers[i]) {
            while (i) CloseThreadpoolWork(workers[--i]);
            if (saving) {
                for (size_t lane = 0; lane < TRANSFER_SLOTS; ++lane) save_lane(lane);
            } else pipeline(TRANSFER_SLOTS);
            return;
        }
    }
    for (size_t i = 0; i < TRANSFER_SLOTS - 1; ++i) SubmitThreadpoolWork(workers[i]);
    if (saving) save_lane(TRANSFER_SLOTS - 1); else pipeline(TRANSFER_SLOTS - 1);
    for (size_t i = 0; i < TRANSFER_SLOTS - 1; ++i) {
        WaitForThreadpoolWorkCallbacks(workers[i], FALSE);
        CloseThreadpoolWork(workers[i]);
    }
}

static void save_range(size_t first, size_t end) {
    if (first == end) return;
#ifdef NVSB_APP
    saving_first = first;
    saving_end = end;
#endif
    for (size_t i = first; i < end; ++i) {
        Block *b = blocks+i;
#ifdef NVSB_APP
        unsigned state = !!b->valid + 2 * !!b->readonly + 4 * (b->generation == mutations);
        /* The desktop only reuses a protected direct mapping. The broader
           generation shortcut stays isolated in the reference experiment. */
        b->skip = b->remote || (reusable[state] && (incremental || (adaptive && b->direct && b->readonly)));
#else
        b->skip = 0;
        if (!b->skip) copied_bytes += b->request;
#endif
    }
#ifdef NVSB_APP
    if (automatic) {
        /* The save plan was built before reserving host space. */
        for (size_t i = first; i < end; ++i)
            if (!blocks[i].skip) copied_bytes += shadow_bytes(blocks+i);
    } else for (size_t i = first; i < end;) {
        size_t used, cursor = 0;
        size_t stop = scan_batch(i, end, MAX_TAGS, &used);
        for (; i < stop; i++) {
            Block *b = blocks + i;
            size_t tags = used ? save_tags(b) : 0;
            if (tags > used - cursor) fault("scan-range", -1);
            int observed = delta_tiles && b->valid && b->tags;
            size_t moved = plan_save(b, tags ? scratch_tags + cursor : NULL);
            cursor += tags; /* Consume even if this block lacked metadata memory. */
            /* Heat orders candidates but never authorizes skipping a copy. */
            b->heat = b->heat / 2 + (observed && b->tags && moved ? 512 : 0);
            copied_bytes += moved;
            invalidate_written_tiles(b);
        }
        if (cursor != used) fault("scan-length", -1);
    }
#endif
    int lanes = fast_save && copied_bytes >= chunk_bytes * TRANSFER_SLOTS;
#ifdef NVSB_APP
    lanes |= inspect_tiles || skip_zero || delta_tiles || gpu_check;
#endif
    if (lanes && pool_init()) {
        parallel_copy(1);
#ifdef NVSB_APP
        for (size_t i = 0; i < pool.width; i++) {
            stats.compared += pool.slots[i].compared;
            stats.unchanged += pool.slots[i].unchanged;
            stats.zeros += pool.slots[i].zeros;
        }
#endif
    } else save_serial();
    CUDA(real_CtxSynchronize());
    for (size_t i = first; i < end; ++i) {
        blocks[i].valid = 1;
        blocks[i].generation = mutations;
    }
}

static void save_group(void);
static void save_snapshot(void) {
    if (gpu_count > 1) { save_group(); return; }
#ifdef NVSB_APP
    save_range(spilled, count);
#else
    copied_bytes = 0;
    save_range(0, count);
#endif
}

#ifdef NVSB_APP
/* Retained blocks are the first part of the held suffix. Only these
   optional blocks can be reclaimed after parking. Recheck release authority. */
static void trim_parked(void) {
    discard_prepared();
    CUDA(real_CtxPushCurrent(context));
    for (size_t i = count; i < count + retained; ++i) {
        Block *b = &blocks[i];
        if (disposition(b) != 1) fault("trim-handle", -1);
        forget_tiles(b);
        if (b->disk) memset(b->disk, 0, b->request / TILE_BYTES * sizeof(U64));
        CUDA(real_MemcpyDtoH(b->snapshot, b->ptr, b->request));
        b->valid = 1;
        b->generation = mutations;
    }
    CUDA(real_CtxSynchronize());
    for (size_t i = count; i < count + retained; ++i) unmap_checked(&blocks[i]);
    count += retained;
    held -= retained;
    retained = 0;
    CUcontext popped;
    CUDA(real_CtxPopCurrent(&popped));
}
#endif

static void protect_range(size_t first, size_t end) {
    CUmemAccessDesc access = { .location = prop.location, .flags = CU_MEM_ACCESS_FLAGS_PROT_READ };
    for (size_t i = first; i < end; ++i) {
        access.location.id = blocks[i].device;
        if (blocks[i].readonly) CUDA(real_MemSetAccess(blocks[i].ptr, blocks[i].span, &access, 1));
    }
}
#include "group_memory.h"

#ifdef NVSB_APP
#include "cold.h"
#include "layer_restore.h"
#endif

#ifdef NVSB_APP
static int prefill_zeros(size_t first, size_t end);
#endif
static int restore(void) {
    if (!count) return 1;
    if (gpu_count > 1) return restore_group();
    CUDA(real_CtxPushCurrent(context));
    /* Map first so a failed allocation never races an in-flight upload. */
#ifdef NVSB_APP
    restoring_first = preloaded;
    restoring_end = count;
    int allow_layers = !compact_pages && !remote_mode && layer_inputs && !split_allocations && !preloaded && !backing.threshold;
    backing.failed = 0;
    if (backing.threshold && !commit_for_next_save()) {
        CUcontext popped;
        CUDA(real_CtxPopCurrent(&popped));
        return 0;
    }
    size_t first = allow_layers ? prioritize_layer(0) : 0;
#endif
#ifdef NVSB_APP
    if (remote_mode && layer_inputs) {
        for (size_t i = 0; i < count; i++)
            for (size_t j = 0; j < layer_inputs; j++)
                if (blocks[i].ptr == layer_first[j]) blocks[i].candidate = 0;
    }
#endif
    int mapped = map_all();
#ifdef NVSB_APP
    preloaded = 0; /* map_range also rolls back any preloaded prefix. */
    if (!mapped) stats.checked = stats.early = 0;
    if (mapped && allow_layers && count > 1 && first < count && pool_init()) {
        restore_layers(first);
    } else
#endif
    if (mapped) {
        /* A single small plain mapping costs less to upload and read
         * back directly than to register a cold 32 MiB transfer ring. */
        int staged = transfer_mode >= STAGED;
#ifdef NVSB_APP
        if (compact_pages && !pool.chunk && !preloaded && count == 1 &&
            blocks[0].request <= TILE_BYTES && !blocks[0].actions &&
            !backing.threshold && !restoring_first) staged = 0;
#endif
        if (staged && pool_init()) {
#ifdef NVSB_APP
            verified_fills = automatic && prefill_zeros(restoring_first, restoring_end);
#endif
            if (transfer_mode == PARALLEL && bytes >= pool.chunk * TRANSFER_SLOTS) parallel_copy(0);
            else pipeline(TRANSFER_SLOTS);
#ifdef NVSB_APP
            verified_fills = 0;
#endif
            CUDA(real_CtxSynchronize());
        } else {
            upload_serial();
            verify_serial(transfer_mode != SERIAL);
        }
#ifdef NVSB_APP
        if (backing.failed) {
            for (size_t i = count; i; --i) unmap_checked(&blocks[i-1]);
            stats.checked = stats.early = 0;
            CUcontext popped;
            CUDA(real_CtxPopCurrent(&popped));
            return 0;
        }
        check_tags(restoring_first, count);
#endif
        protect_range(0, count);
    }
    CUcontext popped;
    CUDA(real_CtxPopCurrent(&popped));
    return mapped;
}

static void park(void) {
    if (gpu_count>1) { unmap_group(count); return; }
    size_t first = 0;
#ifdef NVSB_APP
    first = spilled;
    spilled = 0;
#endif
    for (size_t i = first; i < count; i++) unmap_checked(&blocks[i]);
    if (count) {
        CUcontext popped;
        CUDA(real_CtxPopCurrent(&popped));
    }
}

enum Phase { PARKED, RETRY, RESTORED, ACTIVE, DRAINED, PARTIAL, COPIED };
typedef enum {
    CMD_RESTORE, CMD_OPEN, CMD_PAUSE, CMD_COPY, CMD_UNMAP, CMD_STATUS, CMD_BACK,
    CMD_WINDOW, CMD_LOADTO, CMD_SPILL, CMD_PRELOAD, CMD_DISCARD, CMD_PREPARE, CMD_TRIM, CMD_KEEP
} CommandOp;

typedef struct { CommandOp op; U64 id; unsigned keep_mib; } Command;
typedef enum { DONE, BUSY_GATE, PROBE_ONLY, HOST_PRESSURE } Effect;
typedef struct { enum Phase phase; Effect effect; } Outcome;
static Outcome execute(enum Phase phase, Command cmd);

#ifdef NVSB_APP
#include "duplex.h"
#include "auto_windows.h"
#endif
static void explicit_setup(void) {
    fast_save = getenv("NVSB_LAB_SAVE") != NULL;
    incremental = getenv("NVSB_LAB_DELTA") != NULL;
    extended_reports = getenv("NVSB_REPORT_V2") != NULL;
#ifdef NVSB_APP
    adaptive = extended_reports && getenv("NVSB_ADAPTIVE") != NULL;
    if (gpu_count == 1) {
        tile_options();
        backing_options();
        const char *tiles = getenv("NVSB_TILES");
        remote_mode = adaptive && !backing.threshold && tiles && !strcmp(tiles, "128");
        const char *host = getenv("NVSB_HOST_MIB");
        if (remote_mode && host && strlen(host) <= 5 && strspn(host, "0123456789") == strlen(host)) {
            unsigned long mib = strtoul(host, NULL, 10);
            if (mib >= 2 && mib <= 16384 && !(mib % 2)) host_limit = (size_t)mib << 20;
        }
        /* Two banks of 2 MiB slots stay inside the old 32 MiB pin budget.
           This does not opt into speculative release or weaker checks. */
        if (adaptive && fast_save && chunk_bytes == DEFAULT_CHUNK) {
            prefetch_banks = 1;
            chunk_bytes = TILE_BYTES;
        }
    }
#endif
    send_line("ready\n");
}

static void pipe_command(char *line, size_t capacity_bytes) {
    size_t len = 0;
    for (;;) {
        char ch;
        DWORD got;
        if (!ReadFile(input, &ch, 1, &got, NULL) || got != 1) _Exit(71);
        if (ch == '\n') break;
        if (len >= capacity_bytes-1) fault("length", -1);
        line[len++] = ch;
    }
    line[len] = 0;
}

static Command read_command(void) {
    static const char *const names[] = {
        "restore", "open", "pause", "copy", "unmap", "status", "back", "window",
        "loadto", "spill", "preload", "discard", "prepare", "trim", "keep"
    };
    char line[80], op[16] = {0}, extra;
    pipe_command(line, sizeof line);
    U64 id = 0;
    unsigned keep_mib = 0;
    if (strchr(line, '-')) fault("protocol", -1);
    if (sscanf(line, "%15[a-z] %llu%c", op, &id, &extra) != 2) {
        if (!extended_reports || (strcmp(op, "pause") && strcmp(op, "keep") && strcmp(op, "preload") &&
            strcmp(op, "window") && strcmp(op, "loadto")) ||
            sscanf(line, "%15[a-z] %llu %u%c", op, &id, &keep_mib, &extra) != 3 ||
            keep_mib > 20480) fault("protocol", -1);
    }
    for (unsigned i = 0; i < sizeof names / sizeof *names; ++i)
        if (!strcmp(op, names[i])) return (Command){(CommandOp)i, id, keep_mib};
    fault("protocol", -1);
}

/* The device executor never chooses the next operation. Only explicit
 * sessions use wire epochs and transfer extensions. A busy gate, a probe
 * and host pressure all leave the current grant intact. */
static Outcome execute(enum Phase phase, Command cmd) {
    CommandOp op = cmd.op;
    U64 id = cmd.id;
#ifdef NVSB_APP
    unsigned keep_mib = cmd.keep_mib;
#endif
    AcquireSRWLockExclusive(&gate);
    if (op == CMD_RESTORE &&
        (automatic || (phase == PARKED && id > epoch) || (phase == RETRY && id >= epoch))) {
        if (!automatic) epoch = id;
#ifdef NVSB_APP
        join_matcher();
        issued_bytes = 0;
#endif
        START(restore_time);
        int success = restore();
        discard_prepared();
        END(restore_time, transfer);
        if (success) {
            phase = RESTORED;
#ifdef NVSB_APP
            if (!automatic && InterlockedExchange(&repaired, 0) && getenv("NVSB_RECOVERY")) {
                char notice[64];
                snprintf(notice, sizeof notice, "repaired %llu\n", epoch);
                send_line(notice);
            }
#endif
            report("restored");
        } else {
            phase = RETRY;
#ifdef NVSB_APP
            if (backing.failed && getenv("NVSB_RECOVERY")) report("backing");
            else
#endif
                report("pressure");
        }
    } else if (!automatic && epoch != id) fault("epoch", -1);
#ifdef NVSB_APP
    else if (backing.threshold && op == CMD_BACK && phase == PARKED && epoch && !preloaded) {
        reclaim_host(1);
        report("backed");
    }
    else if (overlap && double_buffer && op == CMD_WINDOW &&
             (phase == DRAINED || phase == PARTIAL) && keep_mib && count > 1) {
        size_t released = spill_window((size_t)keep_mib << 20);
        char reply[96];
        snprintf(reply, sizeof reply, "windowed %llu %u %zu\n", epoch, keep_mib, released);
        send_line(reply);
        phase = PARTIAL;
    } else if (overlap && double_buffer && op == CMD_LOADTO &&
               phase == PARKED && epoch && count && ((size_t)keep_mib << 20) > issued_bytes) {
        issued_bytes = (size_t)keep_mib << 20;
        size_t used = preload_prefix(issued_bytes);
        char reply[96];
        snprintf(reply, sizeof reply, "loaded %llu %u %zu\n", epoch, keep_mib, used);
        send_line(reply);
    } else if (overlap && op == CMD_SPILL && phase == DRAINED && !spilled && count > 1) {
        size_t released = spill_prefix();
        char reply[96];
        snprintf(reply, sizeof reply, "spilled %llu %zu\n", epoch, released);
        send_line(reply);
        if (spilled) phase = PARTIAL;
    } else if (overlap && op == CMD_PRELOAD && phase == PARKED && epoch && count && keep_mib && !preloaded) {
        size_t used = preload_prefix((size_t)keep_mib << 20);
        char reply[96];
        snprintf(reply, sizeof reply, "preloaded %llu %zu\n", epoch, used);
        send_line(reply);
    } else if (overlap && op == CMD_DISCARD && phase == PARKED) {
        cancel_preload();
        report("discarded");
    } else if (adaptive && op == CMD_PREPARE && phase == PARKED && epoch && count) {
        char prepared[80];
        snprintf(prepared, sizeof prepared, "prepared %llu %zu\n", epoch, prepare_uploads());
        send_line(prepared);
    } else if (adaptive && op == CMD_TRIM && (phase == PARKED || phase == RETRY) && retained) {
        join_matcher();
        cancel_preload();
        trim_parked();
        report("trimmed");
    } else if (adaptive && op == CMD_KEEP && phase == DRAINED && count && !retained && keep_mib) {
        retain_backing((size_t)keep_mib << 20);
        if (!count) {
            CUcontext popped;
            CUDA(real_CtxPopCurrent(&popped));
        }
        report("kept");
    }
#endif
    else if (op == CMD_OPEN && phase == RESTORED) {
        phase = ACTIVE;
        running = 1;
        requested = 0;
#ifdef NVSB_APP
        layer_inputs = 0;
#endif
        last = GetTickCount64();
        WakeAllConditionVariable(&changed);
        report("opened");
        join_backing();
    } else if (op == CMD_STATUS && phase == ACTIVE) {
        START(poll_time);
        report(incompatible ? "blocked" : "status");
        END(poll_time, poll);
#ifdef VRAMSHIFT_TRACE_VOLUME
        print_volume();
#endif
#ifdef NVSB_COSTS
        print_costs();
#endif
    } else if (op == CMD_PAUSE && phase == ACTIVE) {
        if (!(gpu_count > 1 ? try_group_pause() : try_pause())) {
#ifdef NVSB_APP
            if (automatic) admission.initial_idle = (IdleProbe){ .tried = 1 };
#endif
            report(incompatible ? "blocked" : "busy");
            ReleaseSRWLockExclusive(&gate);
            return (Outcome){phase, BUSY_GATE};
        }
#ifdef NVSB_APP
        WarmSample prior = {0};
        if (automatic) {
            if (schedule.active_pause) {
                /* The context marker has completed. Only release a
                   reservation here. Never save or unmap this process. */
                admission.initial_idle = (IdleProbe){ .tried = 1 };
                WarmSample sample = active_prior(&admission.active_probe);
                size_t available = 0, total = 0;
                if (count && real_MemGetInfo(&available, &total) == CUDA_SUCCESS)
                    observe_warm(&sample, total, available, charge);
                else sample = (WarmSample){0};
                unsigned result = active_step(&admission.active_probe, sample, still_requested(), GetTickCount64());
                if (result == VALIDATE_ACTIVE) {
                    auto_gran = gran;
                    if (!share_here(&sample)) decline_offer();
                } else if (result == REFUSE_ACTIVE) decline_offer();
                reopen_idle_windows();
                ReleaseSRWLockExclusive(&gate);
                return (Outcome){phase, PROBE_ONLY};
            }
            if (probe_idle_windows()) {
                ReleaseSRWLockExclusive(&gate);
                return (Outcome){phase, PROBE_ONLY};
            }
            /* Consume before any fallible host reservation. */
            prior = idle_prior(&admission.initial_idle, admission.warm, first_writer(), submissions, GetTickCount64());
            WarmSample candidate = {0};
            if (admission.both && prior.peak && count && joining()) {
                size_t available = 0, total = 0;
                candidate = prior;
                if (real_MemGetInfo(&available, &total) == CUDA_SUCCESS)
                    observe_warm(&candidate, total, available, charge);
                else prior = admission.warm;
            }
            unsigned action = standby_action(candidate.proven);
            if (action != PARK) {
                auto_gran = gran;
                if (action != INVITE || !share_here(&candidate)) decline_offer();
                reopen_idle_windows();
                ReleaseSRWLockExclusive(&gate);
                return (Outcome){phase, PROBE_ONLY};
            }
        }
        remote_drain();
#endif
        if (count) {
            split_backing();
#ifdef NVSB_APP
            retain_backing((size_t)keep_mib << 20);
            if (automatic && !prepare_shadows(blocks, count)) {
                /* Nothing has been copied or unmapped. Restore the table
                   and keep the lease. The application can free memory. */
                CUcontext popped;
                CUDA(real_CtxPopCurrent(&popped));
                join_backing();
                running = 1;
                WakeAllConditionVariable(&changed);
                ReleaseSRWLockExclusive(&gate);
                return (Outcome){phase, HOST_PRESSURE};
            }
#endif
#ifdef VRAMSHIFT_RETURN_WINDOW
            if (automatic) {
                window_keep();
                window_pin();
            }
#endif
            if (!count && gpu_count==1) {
                CUcontext popped;
                CUDA(real_CtxPopCurrent(&popped));
            }
        }
#ifdef NVSB_APP
        /* A failed reservation retries this same lease. Count only
           the final sample, with a fully backed, drained working set. */
        if (automatic) {
            size_t available = 0, total = 0;
            if (!may_sample() || !count || real_MemGetInfo(&available, &total) != CUDA_SUCCESS)
                admission.warm = (WarmSample){0};
            else {
                observe_warm(&prior, total, available, charge);
                auto_gran = gran;
                admission.warm = prior;
            }
#ifdef VRAMSHIFT_RETURN_WINDOW
            if (window_blocks_pair(pair_adaptive, retained != 0, window_limit(CAP), window_peak, charge))
                admission.warm = (WarmSample){0};
#endif
        }
#endif
        copied_bytes = 0;
#ifdef NVSB_APP
        stats = (TileStats){0};
        backing.attempted = 0;
        spilled_bytes = 0;
#endif
        phase = DRAINED;
        report("drained");
    } else if (op == CMD_COPY && (phase == DRAINED || phase == PARTIAL)) {
        START(save_time);
        save_snapshot();
#ifdef NVSB_APP
        reclaim_host(0);
#endif
        END(save_time, transfer);
        phase = COPIED;
        report("copied");
    } else if (op == CMD_UNMAP && phase == COPIED) {
        park();
        phase = PARKED;
        report("parked");
#ifdef NVSB_APP
        if (double_buffer) reclaim_host(1);
#endif
    } else fault("transition", -1);
    ReleaseSRWLockExclusive(&gate);
    return (Outcome){phase, DONE};
}

static DWORD WINAPI control(void *arg) {
    (void)arg;
#ifdef NVSB_APP
    if (automatic) return automatic_loop();
#endif
    explicit_setup();
    enum Phase phase = PARKED;
    for (;;) phase = execute(phase, read_command()).phase;
}

#ifndef NVSB_BENCH
static int allowed(void) {
    int argc;
    LPWSTR *args = CommandLineToArgvW(GetCommandLineW(), &argc);
    if (!args) return 0;
    const wchar_t *base = wcsrchr(args[0], L'\\');
    base = base ? base + 1 : args[0];
    int ok = 0;
#ifdef NVSB_APP
    // The launcher explicitly supplies one absolute executable path for a
    // fresh CUDA child. Never activate for a wrapper's unrelated descendants.
    WCHAR expected[32768], actual[32768];
    DWORD n = GetEnvironmentVariableW(L"NVSB_APP_TARGET", expected, 32768);
    DWORD m = GetModuleFileNameW(NULL, actual, 32768);
    ok = n && n < 32768 && m == n && !_wcsicmp(expected, actual) && !_wcsicmp(base,
         wcsrchr(actual, L'\\') ? wcsrchr(actual, L'\\') + 1 : actual);
#elif defined(NVSB_INFERENCE)
    if (argc > 10 && !_wcsicmp(base, L"python.exe") && !wcscmp(args[1], L"-B") &&
        !wcscmp(args[2], L"main.py") && !wcscmp(args[3], L"--listen") &&
        !wcscmp(args[4], L"127.0.0.1") && !wcscmp(args[5], L"--port") &&
        !wcscmp(args[7], L"--disable-all-custom-nodes") &&
        !wcscmp(args[8], L"--disable-api-nodes") &&
        !wcscmp(args[9], L"--disable-cuda-malloc") &&
        !wcscmp(args[10], L"--disable-auto-launch")) ok = 1;
    if (argc > 6 && !_wcsicmp(base, L"llama-server.exe") && !wcscmp(args[1], L"-m") &&
        !wcscmp(args[2], L"Muse-Glimmer-1.5-30B-INT4-Q4_K.gguf") && !wcscmp(args[3], L"--host") &&
        !wcscmp(args[4], L"127.0.0.1") && !wcscmp(args[5], L"--port")) ok = 1;
#else
    if (argc == 3 && !_wcsicmp(base, L"python.exe") && !wcscmp(args[1], L"-B")) {
        const wchar_t *script = wcsrchr(args[2], L'\\');
        ok = script && !wcscmp(script + 1, L"live_client.py");
    }
    if (argc > 6 && !_wcsicmp(base, L"llama-server.exe") && !wcscmp(args[1], L"-m") &&
        !wcscmp(args[2], L"nvsb-micro.gguf") && !wcscmp(args[3], L"--host") &&
        !wcscmp(args[4], L"127.0.0.1") && !wcscmp(args[5], L"--port")) ok = 1;
#endif
    LocalFree(args);
    return ok;
}

static int launcher_handles(const char *rd, const char *wr) {
#ifdef NVSB_INFERENCE
    const char *budget = getenv("NVSB_CAP_MIB");
    if (budget) {
        if (strlen(budget) > 7 || strspn(budget, "0123456789") != strlen(budget)) return 0;
        unsigned long mib = strtoul(budget, NULL, 10);
        if (mib < 256 || mib > 20480 * MAX_GPUS) return 0;
        capacity = (size_t)mib << 20;
    }
#endif
    if (!gpu_plan(getenv("NVSB_GPU_IDS"),getenv("NVSB_GPU_CAPS")) ||
        (!identified && (CAP >> 20) > 20480)) fault("gpu-plan", -1);
    test_pressure = getenv("NVSB_LAB_PRESSURE") != NULL;
    /* Default to pageable snapshots with a 32 MiB pinned scratch pool.
       Explicit per-process opt-in for machines with sufficient physical RAM. */
    const char *limit = getenv("NVSB_PINNED_MIB");
    if (limit && *limit && strspn(limit, "0123456789") == strlen(limit)) {
        unsigned long mib = strtoul(limit, NULL, 10);
        if (mib <= (CAP >> 20)) pin_limit = (size_t)mib << 20;
    }
    input = (HANDLE)(uintptr_t)strtoull(rd, NULL, 10);
    output = (HANDLE)(uintptr_t)strtoull(wr, NULL, 10);
    if (GetFileType(input) != FILE_TYPE_PIPE || GetFileType(output) != FILE_TYPE_PIPE) return 0;
#ifdef NVSB_APP
    SetHandleInformation(input, HANDLE_FLAG_INHERIT, 0);
    SetHandleInformation(output, HANDLE_FLAG_INHERIT, 0);
    SetEnvironmentVariableW(L"CUDA_INJECTION64_PATH", NULL);
    SetEnvironmentVariableW(L"NVSB_APP_TARGET", NULL);
    SetEnvironmentVariableW(L"NVSB_READ", NULL);
    SetEnvironmentVariableW(L"NVSB_WRITE", NULL);
#endif
    return 1;
}

__declspec(dllexport) int InitializeInjection(void) {
    static LONG initialized;
    const char *rd = getenv("NVSB_READ"), *wr = getenv("NVSB_WRITE");
#ifdef NVSB_APP
    if (!rd && !wr && !getenv("NVSB_APP_TARGET")) {
        if (initialized) return 1;
        if (!registration() || !(wake = CreateEventW(NULL, FALSE, FALSE, NULL))) {
            detach_files();
            return 1;
        }
        /* Before publishing any hooks, incompatible CUDA versions and
           existing tools can opt us out without terminating the host. */
        if (setjmp(setup_failure)) {
            setup_thread = 0;
            if (prepared_hooks) MH_Uninitialize();
            CloseHandle(wake);
            detach_files();
            return 1;
        }
        setup_thread = GetCurrentThreadId();
    } else
#endif
    if (!rd || !wr || !allowed()) return 0;
    if (InterlockedExchange(&initialized, 1)) return 1;
    if (!automatic && !launcher_handles(rd, wr)) return 0;
    query = (PFN_cuGetProcAddress)(void *)GetProcAddress(GetModuleHandleW(L"nvcuda.dll"), "cuGetProcAddress_v2");
    if (!query) fault("query", -1);
#define LOAD(n,v) real_##n = (PFN_cu##n)entry("cu" #n, v);
    PLAIN(LOAD)
    record_context = (RecordContext)(void *)GetProcAddress(GetModuleHandleW(L"nvcuda.dll"), "cuCtxRecordEvent");
    if (automatic && !record_context) fault("context-marker", -1);
    MH(MH_Initialize());
#ifdef NVSB_APP
    prepared_hooks = 1;
#endif
#define OBSERVE(n,v) MH(MH_CreateHook(entry("cu" #n, v), (void *)track_##n, (void **)&real_##n));
#ifdef VRAMSHIFT_RETURN_WINDOW
    if (phase_mode) {
        phase_record = (PFN_cuEventRecord)entry("cuEventRecord", 2000);
        phase_capturing = (PFN_cuStreamIsCapturing)entry("cuStreamIsCapturing", 10000);
    }
    if (phase_driver()) {
        /* No allocator, capture, memory query or synchronization hooks.
         * This worker never owns a VMM mapping or a swap lease. */
#define PH_SUBMISSIONS(X) X(LaunchKernel,4000) X(LaunchKernelEx,11060) X(GraphLaunch,10000) \
        X(MemcpyHtoDAsync,3020) X(MemcpyDtoHAsync,3020)
        PH_SUBMISSIONS(OBSERVE)
        goto phase_threads;
    }
#endif
    TRACKED(OBSERVE)
#ifdef NVSB_APP
#define WATCH(n,v) MH(MH_CreateHook(entry("cu" #n, v), (void *)hold_##n, (void **)&original_##n))
    if (gpu_count>1) {
        OBSERVE(CtxEnablePeerAccess,4000)
        OBSERVE(CtxDisablePeerAccess,4000)
    }
    OBSERVE(MemCreate,10020)
    OBSERVE(MemMap,10020)
    OBSERVE(MemSetAccess,10020)
    OBSERVE(MemRelease,10020)
    OBSERVE(MemUnmap,10020)
    OBSERVE(MemRetainAllocationHandle,11000)
    if (automatic) {
        OBSERVE(MemGetAllocationPropertiesFromHandle,10020)
        OBSERVE(MemExportToShareableHandle,10020)
        OBSERVE(MemGetHandleForAddressRange,11070)
    }
    WATCH(MemAllocManaged,6000);
    if (automatic) init_async();
    WATCH(MemAllocAsync,11020);
    WATCH(MemAllocFromPoolAsync,11020);
    if (automatic) WATCH(MemFreeAsync,11020);
    WATCH(LaunchHostFunc,10000);
    WATCH(StreamAddCallback,5000);
#endif
#define CAPTURE_WATCH(n,v) MH(MH_CreateHook(entry("cu" #n, v), (void *)hold_##n, (void **)&original_##n))
    CAPTURE_WATCH(StreamBeginCapture,10010);
    if (record_context) CAPTURE_WATCH(StreamBeginCaptureToGraph,12030);
    CAPTURE_WATCH(StreamEndCapture,10000);
    /* Never replace a per-thread entry with a legacy trampoline. Some
       driver versions return one address for both modes. */
#define THREAD_HOOK(n,v) do { \
    CUdriverProcAddressQueryResult qr; void *fn = NULL; \
    CUDA(query("cu" #n, &fn, (v) < 7000 ? 7000 : (v), CU_GET_PROC_ADDRESS_PER_THREAD_DEFAULT_STREAM, &qr)); \
    if (!fn || qr != CU_GET_PROC_ADDRESS_SUCCESS) fault("per-thread-" #n, qr); \
    if (fn != entry("cu" #n, v)) \
        MH(MH_CreateHook(fn, (void *)per_thread_##n, (void **)&thread_##n)); \
} while (0);
    THREAD_HOOK(StreamBeginCapture,10010)
    if (record_context) { THREAD_HOOK(StreamBeginCaptureToGraph,12030) }
    THREAD_HOOK(StreamEndCapture,10000)
#ifdef NVSB_APP
    SUBMIT(THREAD_HOOK)
    THREAD_HOOK(MemAllocAsync,11020)
    THREAD_HOOK(MemAllocFromPoolAsync,11020)
    if (automatic) { THREAD_HOOK(MemFreeAsync,11020) }
    THREAD_HOOK(StreamAddCallback,5000)
    THREAD_HOOK(LaunchHostFunc,10000)
    THREAD_HOOK(MemAllocManaged,6000)
#endif
#ifdef VRAMSHIFT_RETURN_WINDOW
    goto enable_all;
phase_threads:
    PH_SUBMISSIONS(THREAD_HOOK)
    show_state("active", 0);
enable_all:
#endif
    MH(MH_EnableHook(MH_ALL_HOOKS));
#ifdef NVSB_APP
    setup_thread = 0;
#endif
#ifdef VRAMSHIFT_RETURN_WINDOW
    if (phase_driver()) return 1;
#endif
    HANDLE thread = CreateThread(NULL, 0, control, NULL, 0, NULL);
#ifdef NVSB_APP
    if (!thread && automatic) {
        hold_residency("no control thread");
        AcquireSRWLockExclusive(&gate);
        running = 1;
        WakeAllConditionVariable(&changed);
        ReleaseSRWLockExclusive(&gate);
        detach_files();
        return 1;
    }
#endif
    if (!thread) fault("control-thread", GetLastError());
    CloseHandle(thread);
    return 1;
}
#endif
