/* Compile the controller's real early-restore path against injected lock,
 * pressure, wakeup and mapper outcomes. No CUDA or system handles. */
#include <assert.h>
#include <stddef.h>
#include "../experiment/phase_policy.h"
typedef uint64_t U64;
typedef int AutoFile;
typedef struct {
    size_t span, request;
    int in_ram, remote, retirement, disk, snapshot;
} Block;
static Block blocks[2];
static size_t count, charge;
static struct { size_t peak; int proven; } sample;
static struct { int solo, seat; typeof(sample) warm; } admission;
static struct { size_t reserved; } pair_stats;
static struct { AutoFile extent[2]; } budget_locks;
static struct { int threshold; } backing;
static struct { size_t early, checked; } stats;
static struct Peer { U64 compute, generation; } peer;
static struct { int busy, disabled; struct Peer *other; } ph;
static enum PhaseMode phase_mode;
static int pair_adaptive, turns, pending_unlock, held, retained, ram_mapped;
static size_t preloaded;
static int context, incompatible, captures, remote_mode, calls, requested, running;
static int gate, wake, lease, seats[2], restoring;
static int pressure, fail_at, unlocks, cancels, issued;
static U64 ms, wake_at, phase_early;

#define FILE_OK(f) ((f) > 0)
#define AUTO_OPEN(s) 1
#define WAIT_OBJECT_0 0
static int trial_ready(typeof(sample) *s) { return s->proven; }
static int InterlockedExchange(int *x,int v) { int old=*x; *x=v; return old; }
static int InterlockedCompareExchange(int *x,int v,int c) {
    return *x == c ? InterlockedExchange(x,v) : *x;
}
static U64 phase_read(U64 *p) { return *p; }
static U64 phase_clock(void) { return 400000; }
static int window_lock(int l, int a, int n, int h) {
    assert(l && !a && n == auto_window_max && !h);
    return fail_at == 2 ? -1 : 1;
}
static void window_close(int *p) { *p = 0; }
static size_t shadow_bytes(Block *b) { return b->request; }
static int ordinary_waiter(void) { return pressure || (fail_at == 8 && ms >= 8); }
static int acquire(int f, int w, int block) {
    assert(f == lease && !w && !block);
    return fail_at != 1;
}
static void reserve_seat(int cold) {
    assert(!cold);
    if (fail_at == 3) return;
    admission.seat = 1;
    budget_locks.extent[0] = 1;
    budget_locks.extent[1] = fail_at != 4;
    pair_stats.reserved = charge - (fail_at == 5);
    restoring = 1;
}
static int probe_lock(int f,int w) { assert(f == seats[1] && !w); return fail_at != 6; }
static void AcquireSRWLockExclusive(int *p) { assert(!*p); *p=1; }
static void ReleaseSRWLockExclusive(int *p) { assert(*p); *p=0; }
/* Use the same mapping selection, verification and cancellation code as
 * the live controller. The mock driver rejects even a transient overrun. */
typedef int CUcontext;
static int pushed, copied, synchronized;
static size_t spilled, restoring_first, restoring_end, live_bytes;
#define CUDA(expr) do { int rc = (expr); assert(!rc); } while (0)
static void fault(const char *reason, int code) { (void)reason; (void)code; assert(0); }
static void save_range(size_t first,size_t end) { (void)first; (void)end; assert(0); }
static int real_CtxPushCurrent(CUcontext c) {
    assert(!pushed && gate && admission.seat && restoring && !running && !calls);
    pushed=c;
    return 0;
}
static int real_CtxPopCurrent(CUcontext *c) { assert(pushed); *c=pushed; pushed=0; return 0; }
static int pool_init(void) { return fail_at != 9; }
static int map_range(size_t first,size_t end) {
    assert(pushed && end>first && end<=count && !live_bytes);
    if (fail_at == 7) return 0;
    for (size_t i=first;i<end;i++) live_bytes+=blocks[i].span;
    assert(live_bytes <= (256u<<20) && live_bytes <= pair_stats.reserved);
    issued++;
    return 1;
}
static void parallel_copy(int saving) {
    assert(!saving && pushed && live_bytes && !restoring_first && restoring_end);
    copied=1;
}
static int real_CtxSynchronize(void) { assert(copied && pushed); synchronized=1; return 0; }
static void check_tags(size_t start, size_t end) {
    assert(pushed && synchronized && start==restoring_first && end==restoring_end);
    stats.checked=live_bytes;
}
static void unmap_checked(Block *b) {
    assert(gate && admission.seat && pushed && !running && live_bytes >= b->span);
    live_bytes-=b->span;
    cancels++;
}
#define NVSB_APP
#include "../experiment/duplex.h"
static U64 GetTickCount64(void) { return ms; }
static void Sleep(int t) { assert(!gate); ms+=t; }
static int WaitForSingleObject(int w,int t) {
    assert(w == wake && !gate && preloaded && admission.seat && !pushed);
    assert(stats.checked && stats.checked == live_bytes && stats.early);
    ms+=t;
    return ms >= wake_at ? 0 : 1;
}
static int end_turn(void) {
    assert(!preloaded && !gate && !live_bytes && !pushed && (!issued || !running));
    if (++unlocks == 1) return 0;
    admission.seat = restoring = 0;
    return 1;
}
#include "../experiment/phase_restore.h"

static void reset(void) {
    held = retained = ram_mapped = requested = calls = running = captures = pressure = 0;
    incompatible = remote_mode = backing.threshold = pending_unlock = 0;
    phase_mode=PH_MANAGED;
    pair_adaptive=context=1;
    turns=2;
    count=2;
    blocks[0]=(Block){.span=128u<<20,.request=127u<<20,.snapshot=1};
    blocks[1]=(Block){.span=256u<<20,.request=256u<<20,.snapshot=1};
    charge=blocks[0].span+blocks[1].span;
    admission=(typeof(admission)){.warm={charge,1}};
    peer=(struct Peer){.compute=399900,.generation=1};
    ph=(typeof(ph)){.other=&peer};
    seats[1]=2;
    wake_at=UINT64_MAX;
    fail_at=issued=unlocks=cancels=preloaded=restoring=gate=0;
    copied=synchronized=pushed=0;
    stats.early=stats.checked=live_bytes=0;
    phase_early=ms=0;
}
int main(void) {
    (void)spill_prefix;
    (void)spill_window;
    for (int i=1;i<=9;++i) {
        reset();
        fail_at=i;
        assert(!phase_try_standby());
        assert(!preloaded && !gate && !admission.seat && !phase_early);
        assert(issued == (i==8) && cancels == issued);
        assert(unlocks == (i==1 ? 0 : 2));
    }
#define REJECT(field,value) do {reset(); field=value; assert(!phase_try_standby() && !issued && !gate);} while (0)
    REJECT(phase_mode,PH_DRIVER);
    REJECT(pressure,1);
    REJECT(captures,1);
    REJECT(retained,1);
    REJECT(held,1);
    REJECT(backing.threshold,1);
    REJECT(pending_unlock,1);
    REJECT(ph.busy,1);
    REJECT(peer.generation,0);
    REJECT(peer.compute,300000);
    REJECT(peer.compute,500000);
    REJECT(running,1);
    REJECT(calls,1);
    REJECT(requested,1);
    REJECT(admission.warm.proven,0);
    REJECT(admission.solo,1);
    REJECT(blocks[0].snapshot,0);
    REJECT(blocks[0].request,0);
    REJECT(blocks[1].span,SIZE_MAX);
    REJECT(blocks[1].retirement,1);
    REJECT(blocks[1].remote,1);
    REJECT(blocks[1].disk,1);
    REJECT(blocks[1].in_ram,1);
    REJECT(charge,charge-1);
    reset();
    assert(!phase_try_standby() && cancels==1 && unlocks==2);
    assert(ms >= PH_STANDBY_MS && !preloaded && !phase_early);
    reset();
    blocks[0].span=300u<<20;
    admission.warm.peak=charge=blocks[0].span+blocks[1].span;
    assert(!phase_try_standby() && blocks[0].span==(256u<<20) && cancels==1);
    assert(!live_bytes && !stats.early && !stats.checked);
    reset();
    wake_at=16;
    assert(phase_try_standby() && !cancels && !unlocks && preloaded && !gate);
    assert(admission.seat && restoring && phase_early == blocks[0].request && !running);
    assert(live_bytes==blocks[0].span && stats.checked==live_bytes);
    return 0;
}
