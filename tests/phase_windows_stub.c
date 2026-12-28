/* Deterministic CUDA and Win32 faults at the actual submission boundary.
 * No GPU, other processes, sleep or wall clock needed. */
#include <assert.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <wchar.h>
#include "../experiment/phase_policy.h"

typedef int LONG, CUdevice, CUresult, CUstreamCaptureStatus, AutoFile;
typedef int64_t LONG64, LONGLONG;
typedef unsigned DWORD;
typedef uintptr_t HANDLE, CUstream, CUevent;
typedef void *CUcontext;
typedef struct { char bytes[16]; } CUuuid;
typedef struct { LONGLONG QuadPart; } LARGE_INTEGER;
typedef int (*PFN_cuDeviceGetCount)(int *);
typedef int (*PFN_cuEventRecord)(CUevent, CUstream);
typedef int (*PFN_cuStreamIsCapturing)(CUstream, CUstreamCaptureStatus *);
enum { CU_STREAM_LEGACY=1, CU_STREAM_PER_THREAD=2, CUDA_SUCCESS=0, CUDA_ERROR_NOT_READY=600,
       CU_EVENT_DISABLE_TIMING=2, CU_STREAM_CAPTURE_STATUS_NONE=0, FALSE=0 };
#define FILE_OK(x) ((x) != 0)
#define AUTO_OPEN(s) 1
#define CreateFileMappingW(...) 1
#define CreateWaitableTimerExW(...) 1
#define CloseHandle(h) ((void)(h))
#define GetProcAddress(m,n) device_count
static unsigned char shared[1024] __attribute__((aligned(64)));
#define MapViewOfFile(...) ((void*)shared)
static const wchar_t directory[] = L"test";
static const char priority[] = "normal";
static enum PhaseMode phase_mode;
static int phase_pressure(void) { return phase_mode == PH_PRESSURE; }
static int phase_driver(void) { return phase_mode != PH_MANAGED; }
static uint64_t phase_samples, phase_yields, phase_delay_us, phase_offsets, phase_matches, phase_collisions;
static uint64_t phase_clear, phase_pending, phase_brakes, phase_brake_us;
static int gate, running=1, probing, incompatible, captures, calls=1, pressure_claim;
static struct { int capture_held, solo, seat; } admission={.seat=1};
static CUcontext context=(void *)11;
static int devices=1, live=1, query, capturing, records, fail_record, slots;
static uint64_t now, delay, requested;
static int early;
static void (*on_tick)(void);

static int device_count(int *n) { *n=devices; return 0; }
static int real_CtxGetDevice(int *d) { *d=0; return 0; }
static int real_DeviceGetUuid(CUuuid *u,int d) { assert(!d); memset(u,0,sizeof(*u)); return 0; }
static int real_CtxGetCurrent(CUcontext *out) { *out=context; return 0; }
static DWORD tid;
static int pending, queries;
static DWORD GetCurrentThreadId(void) { return tid; }
static int real_StreamQuery(CUstream s) { assert(s && !capturing); ++queries; return pending; }
static int real_EventQuery(CUevent marker) { assert(marker); return query; }
static int real_EventCreate(CUevent *e,int flags) { assert(flags==2); *e=1; return 0; }
static int record(CUevent e,CUstream s) { assert(e && s!=CU_STREAM_LEGACY); records++; return fail_record; }
static int capture(CUstream s,int *active) { assert(s); *active=capturing; return capturing<0; }
static void show_state(const char *state,size_t n) { assert(!strcmp(state,"active") && !n); }
static int QueryPerformanceCounter(LARGE_INTEGER *v) { v->QuadPart=now; return 1; }
static int QueryPerformanceFrequency(LARGE_INTEGER *v) { v->QuadPart=1000000; return 1; }
static int window_lock(int f, uint64_t side,int n,int hold) {
    assert(f && n==1 && side<2);
    return hold ? (slots++ == 0) : !live;
}
static void window_close(int *f) { *f=0; }
static int TryAcquireSRWLockShared(int *p) { return !*p; }
static void ReleaseSRWLockShared(int *p) { assert(!*p); }
static int InterlockedCompareExchange(int *p,int v,int old) {
    __atomic_compare_exchange_n(p,&old,v,0,__ATOMIC_SEQ_CST,__ATOMIC_SEQ_CST); return old;
}
static int InterlockedExchange(int *p,int v) { return __atomic_exchange_n(p,v,__ATOMIC_SEQ_CST); }
static LONG64 InterlockedCompareExchange64(volatile LONG64 *p,LONG64 v,LONG64 old) {
    __atomic_compare_exchange_n(p,&old,v,0,__ATOMIC_SEQ_CST,__ATOMIC_SEQ_CST); return old;
}
static LONG64 InterlockedExchange64(volatile LONG64 *p,LONG64 v) {
    return __atomic_exchange_n(p,v,__ATOMIC_SEQ_CST);
}
static int SetWaitableTimer(HANDLE h,LARGE_INTEGER *t,int a,void *b,void *c,int d) {
    assert(h && !a && !b && !c && !d && t->QuadPart<0);
    delay=-t->QuadPart/10; return 1;
}
static void WaitForSingleObject(HANDLE h, DWORD ms) {
    assert(h && ms && delay>0 && delay<=750);
    requested+=delay;
    now+=early ? 1 : delay;
    if (on_tick) on_tick();
}
#include "../experiment/phase_windows.h"

static void reset(enum PhaseMode mode) {
    phase_capturing=capture;
    phase_record=record;
    memset(shared,0,sizeof shared);
    memset(&ph,0,sizeof ph);
    now=1000000;
    context=(void *)11;
    phase_mode=mode;
    slots=records=capturing=query=fail_record=0;
    phase_clear=phase_pending=phase_brakes=phase_brake_us=0;
    tid=1;
    pending=queries=early=0;
    requested=0;
    phase_offsets=phase_yields=phase_samples=phase_matches=phase_delay_us=phase_collisions=0;
    live=1;
    on_tick=NULL;
    assert(phase_before(PH_KERNEL,CU_STREAM_LEGACY,0));
    phase_after(1,PH_KERNEL,CU_STREAM_LEGACY,0,0);
    assert(!records && ph.channel && !ph.busy);
    now+=500;
    *ph.other=(PhasePulse){.seen=now,.compute=now,.priority=3,.generation=now-5};
}
static void handoff(void) { ++ph.other->generation; }
static void lost_peer(void) { live=0; }
static void completed(void) { ph.channel->uploading=0; }
static void peer_reuses_claim(void) { ph.channel->uploading=2*now+1; }
static void kernel(void) {
    int t=phase_before(PH_KERNEL,CU_STREAM_LEGACY,0);
    phase_after(t,PH_KERNEL,CU_STREAM_LEGACY,0,0);
    assert(!ph.busy && !records);
}
static void upload(int result) {
    int t=phase_before(PH_UPLOAD,3,PH_MIN_BYTES);
    phase_after(t,PH_UPLOAD,3,0,result);
    assert(t && !ph.busy);
}
static void offered(CUstream stream, int status) {
    now+=500;
    int sample=phase_before(PH_KERNEL,stream,0);
    phase_after(sample,PH_KERNEL,stream,0,status);
    assert(!ph.busy);
}
static void fill_lead(CUstream stream) {
    reset(PH_PRESSURE);
    now+=PH_STALE;
    pending=CUDA_ERROR_NOT_READY;
    for (unsigned i=0; i<PH_LEAD_SAMPLES; ++i) offered(stream,0);
    assert(!queries && !ph.budget.spent);
}
static void peer_wakes(void) { ph.other->compute=ph.other->seen=now; }
static void drain(void) { pending=CUDA_SUCCESS; }
static void capture_begins(void) { capturing=1; }

static void pressure_checks(void) {
    fill_lead(CU_STREAM_LEGACY);
    offered(CU_STREAM_LEGACY,0);
    assert(phase_pending==1 && phase_brakes==1 && !phase_yields && !records);
    assert(phase_brake_us==PH_LEAD_WAIT && ph.budget.spent<=PH_PROBE_CAP);
    pending=CUDA_SUCCESS;
    offered(CU_STREAM_LEGACY,0);
    assert(phase_clear==1 && !records && ph.lead.samples==1 && phase_brakes==1);
    fill_lead(CU_STREAM_LEGACY);
    early=1;
    offered(CU_STREAM_LEGACY,0);
    assert(requested==PH_LEAD_WAIT && phase_brake_us<PH_LEAD_WAIT);
    fill_lead(CU_STREAM_LEGACY);
    on_tick=drain;
    offered(CU_STREAM_LEGACY,0);
    assert(phase_brake_us==PH_LEAD_TICK && phase_clear==1 && queries==2);
    fill_lead(CU_STREAM_LEGACY);
    on_tick=peer_wakes;
    offered(CU_STREAM_LEGACY,0);
    assert(phase_brake_us==PH_LEAD_TICK && !phase_yields);
    offered(CU_STREAM_LEGACY,0);
    assert(phase_yields==1 && phase_delay_us==4000);
    /* Prior quiet probes cannot consume an interactive turn. */
    fill_lead(CU_STREAM_LEGACY);
    ph.budget=(WaitBudget){now,PH_PROBE_CAP};
    peer_wakes();
    offered(CU_STREAM_LEGACY,0);
    assert(phase_yields==1 && phase_delay_us==4000 && !queries);
    fill_lead(CU_STREAM_LEGACY);
    on_tick=lost_peer;
    offered(CU_STREAM_LEGACY,0);
    assert(queries==1 && phase_brake_us==PH_LEAD_TICK);
    offered(CU_STREAM_LEGACY,0);
    assert(queries==1);
    fill_lead(CU_STREAM_LEGACY);
    on_tick=handoff;
    offered(CU_STREAM_LEGACY,0);
    assert(phase_brake_us==PH_LEAD_TICK);
    offered(CU_STREAM_LEGACY,0);
    assert(ph.lead.samples==1 && phase_brakes==1);
    fill_lead(CU_STREAM_LEGACY);
    on_tick=capture_begins;
    offered(CU_STREAM_LEGACY,0);
    assert(phase_brake_us==PH_LEAD_TICK && queries==1);
    fill_lead(CU_STREAM_LEGACY);
    pending=-1;
    offered(CU_STREAM_LEGACY,0);
    assert(ph.disabled && !phase_brakes && !ph.me->generation);
    fill_lead(CU_STREAM_LEGACY);
    pending=0;
    offered(CU_STREAM_LEGACY,1);
    assert(!ph.lead.samples);
    fill_lead(CU_STREAM_LEGACY);
    ph.other->priority=2;
    offered(CU_STREAM_LEGACY,0);
    assert(!queries && !ph.budget.spent);
    fill_lead(CU_STREAM_LEGACY);
    now+=PH_STALE;
    offered(CU_STREAM_LEGACY,0);
    assert(!queries);
    fill_lead(CU_STREAM_PER_THREAD);
    ++tid;
    offered(CU_STREAM_PER_THREAD,0);
    assert(!queries && ph.lead.samples==1);
    fill_lead(3);
    offered(4,0);
    assert(!queries && ph.lead.samples==1);
    fill_lead(3);
    ph.budget=(WaitBudget){now,PH_CAP};
    offered(3,0);
    assert(!phase_brake_us && !phase_brakes);
    assert(ph.budget.spent==PH_CAP-500*PH_REFILL);
    for(int mode=PH_OBSERVE;mode<=PH_MANAGED;mode++) {
        reset(mode);
        now+=PH_STALE;
        for(int i=0;i<20;i++) offered(CU_STREAM_LEGACY,0);
        assert(!queries && !phase_brakes);
    }
}
int main(void) {
    pressure_checks();
    reset(PH_OBSERVE);
    kernel();
    assert(phase_collisions==1 && !phase_yields && !ph.budget.spent);
    reset(PH_DRIVER);
    capturing=1;
    kernel();
    capturing=-1;
    kernel();
    capturing=0;
    assert(!phase_yields && !phase_before(PH_UPLOAD,3,PH_MIN_BYTES-1));
    ph.busy=1;
    assert(!phase_before(PH_KERNEL,3,0) && ph.busy);
    ph.busy=0;
    on_tick=handoff;
    kernel();
    assert(phase_delay_us==750 && ph.budget.spent==PH_SLICE);
    reset(PH_DRIVER);
    on_tick=lost_peer;
    kernel();
    assert(phase_delay_us==750);
    reset(PH_DRIVER);
    now+=PH_STALE;
    kernel();
    assert(!phase_yields);
    reset(PH_MANAGED);
    calls=2;
    kernel();
    calls=1;
    pressure_claim=1;
    kernel();
    pressure_claim=0;
    assert(!phase_yields);
    kernel();
    assert(phase_delay_us==PH_SLICE);
    reset(PH_ONCE);
    kernel();
    assert(!phase_yields);
    ph.channel->uploading=now*2+1;
    on_tick=completed;
    upload(0);
    assert(phase_delay_us==160 && phase_offsets==1);
    ph.channel->uploading=now*2+1;
    upload(0);
    assert(phase_offsets==1);
    reset(PH_ONCE);
    upload(0);
    assert(ph.claim && ph.marked && records==1);
    query=CUDA_ERROR_NOT_READY;
    upload(0);
    assert(ph.claim && records==1);
    peer_reuses_claim();
    query=0;
    upload(0);
    assert(!ph.claim && ph.channel->uploading==(LONG64)(now*2+1));
    reset(PH_DRIVER);
    upload(1);
    assert(!ph.claim && !records);
    reset(PH_DRIVER);
    fail_record=1;
    upload(0);
    assert(ph.disabled && !ph.claim && !ph.me->generation);
    reset(PH_DRIVER);
    context=(void *)12;
    kernel();
    assert(ph.disabled && !ph.me->generation);
    reset(PH_DRIVER);
    ph.other->priority=1;
    ph.channel->uploading=now*2+1;
    upload(0);
    assert(!phase_yields);
    reset(PH_OBSERVE);
    ph.other->compute=0;
    for (int i=0; i<10; ++i) {
        if (i>=5) ph.other->compute=ph.other->seen=now;
        assert(phase_before(PH_GRAPH,3,0));
        phase_after(1,PH_GRAPH,3,0x1234,0);
        now+=i>=5 ? 2000 : 1000;
    }
    assert(phase_matches && !phase_yields);
    return 0;
}
