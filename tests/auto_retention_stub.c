/* Exercise the worker's partition, spill ordering and host ownership
 * without a CUDA device. The Windows fixture checks real range locks. */
#include <assert.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include "../experiment/auto_window_policy.h"
#include "../experiment/auto_elastic.h"
#include "../experiment/phase_policy.h"
static enum PhaseMode phase_mode;
static uint64_t phase_kept;
static int pair_elastic;

typedef uint64_t U64;
typedef int AutoFile;
typedef int CUcontext;
typedef struct {
    size_t dwLength;
    U64 ullAvailPhys, ullAvailPageFile;
} MEMORYSTATUSEX;
typedef struct {
    size_t ptr, span, request;
    unsigned char *snapshot;
    int skip, sparse, direct, pinned, valid;
    uint64_t retention_value;
    unsigned phase_returns;
} Block;
static size_t shadow_bytes(Block *b) { return b->sparse ? 0 : b->request; }

#define CAP (24564ull << 20)
#define AUTO_OPEN(x) 1
#define INVALID_HANDLE_VALUE 0
#define FILE_OK(x) ((x) == 1)
#define CUDA_SUCCESS 0
#define CUDA(x) assert((x)==CUDA_SUCCESS)
#define ERROR_LOCK_VIOLATION 33
#define GetLastError() ERROR_LOCK_VIOLATION
#define Sleep(n) ((void)(n))
#define fault(k, e) abort()
static AutoFile window_space, window_signal;
static size_t count, held, retained, charge, window_peak, copied_bytes;
static struct { int seat, solo, after_growth; } admission;
static int running, calls, gate, context = 1;
static unsigned quantum;
static Block blocks[6];
static U64 window_since, now, peer;
static unsigned char staging[4096];
static int spill, unmaps, waiting, recall, room, fail, freed, pressure;
static void window_close(AutoFile *f) {
    if (f == &window_space && spill) assert(unmaps == spill);
    *f = 0;
}
static U64 GetTickCount64(void) { return now; }
static int ordinary_waiter(void) { return waiting; }
static U64 window_peer(U64 limit) { (void)limit; return peer; }
static int probe_lock(AutoFile f, int exclusive) {
    assert(f && !exclusive);
    return recall;
}
static int window_edge(AutoFile f, U64 n, U64 bytes, int hold) {
    assert(f && hold && bytes <= n);
    return room;
}
static int GlobalMemoryStatusEx(MEMORYSTATUSEX *m) {
    m->ullAvailPhys = (U64)64 << 30;
    m->ullAvailPageFile = pressure ? 0 : m->ullAvailPhys;
    return 1;
}
static int real_MemAllocHost(void **host, U64 size) {
    assert(size <= auto_window_pin && size <= ((U64)64<<30)/6);
    if (fail) return 1;
    *host = staging;
    return 0;
}
static int real_MemFreeHost(void *host) { assert(host==staging); ++freed; return 0; }
static int real_CtxPushCurrent(CUcontext ctx) { assert(ctx==context); return 0; }
static int real_CtxPopCurrent(CUcontext *p) { *p=context; return 0; }
static void AcquireSRWLockExclusive(int *p) { assert(!*p); *p=1; }
static void ReleaseSRWLockExclusive(int *p) { assert(*p); *p=0; }
static void save_range(size_t first, size_t last) {
    assert(gate && !running && !spill && last==count && last>first);
    spill=(int)(last-first);
}
static void unmap_checked(Block *b) { assert(gate && spill && !b->pinned); ++unmaps; }
static unsigned disposition(const Block *b) { return b->direct ? 2 : 1; }
static int acquire(AutoFile f, int exclusive, int wait) {
    assert(f && exclusive);
    return wait;
}

#include "../experiment/auto_retention.h"

int main(void) {
    /* A 16 GiB owner and an 18 GiB returning peer. Keep just three
     * dense GiB. The others include a sparse block and a direct mapping. */
    charge = window_peak = 16ull << 30;
    count = 6;
    for (size_t i=0; i<count; ++i) {
        blocks[i] = (Block){.ptr=i, .span=(i<4?3ull:2ull)<<30, .request=128,
                            .snapshot=malloc(128), .sparse=i==5, .direct=i==4};
        assert(blocks[i].snapshot);
    }
    room = waiting = 1;
    window_keep();
    assert(!retained);
    peer=18*1024;
    admission.seat=1;
    window_keep();
    assert(!retained);
    admission.seat=0;
    room=0;
    window_keep();
    assert(!retained && !window_signal && !window_space);
    room=1;
    window_keep();
    assert(count==5 && retained==1 && held==1 && blocks[count].ptr==0);
    quantum=auto_quantum[2];
    pressure=1;
    window_reserve(2ull<<30);
    window_pin();
    assert(!host_stage && !host_slot);
    pressure=0;
    fail=1;
    window_reserve(2ull<<30);
    window_pin();
    assert(!host_stage && !host_slot);
    fail=0;
    window_reserve(2ull<<30);
    window_pin();
    assert(host_used==384 && host_slot && host_stage);
    size_t end=0;
    for (size_t i=0; i<count; ++i) {
        Block *b=blocks+i;
        assert(b->pinned==(!b->sparse && !b->direct));
        if (b->pinned) {
            assert(b->snapshot==staging+end && !b->valid);
            memset(b->snapshot, (int)b->ptr, b->request);
            end+=b->request;
        }
    }
    now=auto_window_ttl-1;
    window_service(0);
    assert(retained && !spill);
    recall=1;
    assert(window_queue(1,1));
    assert(!gate && count==6 && spill==1 && unmaps==1 && !window_space);
    /* A restore retry must keep its only backing. */
    window_retire();
    assert(host_used==384 && !freed);
    for (size_t i=0; i<count; ++i)
        if (blocks[i].pinned) assert(blocks[i].snapshot[127]==blocks[i].ptr);
    window_detach();
    window_retire();
    assert(!host_stage && !host_used && !host_slot && freed==1);
    for (size_t i=0; i<count; ++i) {
        Block *b=blocks+i;
        assert(!b->pinned);
        if (b->sparse || b->direct || !b->ptr) assert(b->snapshot);
        else assert(!b->snapshot);
        free(b->snapshot);
        b->snapshot=NULL;
    }
    /* Empty scratch space after a large peak. No slices are live. */
    charge=1024;
    window_prepare();
    assert(host_stage && !host_used);
    window_retire();
    window_retire();
    assert(freed==2 && !host_slot);
    /* First handoff, before a peer has advertised its size. No reservation
     * in VRAM is necessary to borrow the host buffer. */
    count = 1;
    charge = window_peak;
    blocks[0] = (Block){.request=128, .span=128, .snapshot=malloc(128)};
    assert(blocks[0].snapshot);
    window_reserve(2ull<<30);
    admission.seat=1;
    window_pin();
    assert(!host_used && !blocks[0].pinned);
    admission.seat=0;
    admission.after_growth=1;
    window_pin();
    assert(!host_used && !blocks[0].pinned);
    admission.after_growth=0;
    window_pin();
    assert(host_used==128 && blocks[0].pinned && !window_space && !held && !retained);
    window_retire();
    assert(freed==2 && host_stage);
    window_detach();
    window_retire();
    assert(freed==3 && !host_slot && !blocks[0].snapshot);
    /* A non-transferable suffix can coexist with optional pages. It
       consumes credit and must never be included in the recall. */
    count=2;
    held=1;
    retained=0;
    spill=unmaps=0;
    charge=window_peak=3ull<<30;
    for (size_t i=0; i<3; ++i)
        blocks[i]=(Block){.ptr=i+1, .span=1ull<<30, .request=128};
    peer=3600;
    admission.after_growth=1;
    window_keep();
    assert(count==2 && held==1 && !retained);
    pair_elastic=1;
    window_keep();
    assert(!retained); /* Outstanding recall still blocks caching. */
    recall=0;
    window_keep();
    assert(!count && held==3 && retained==2 && blocks[2].ptr==3);
    window_service(1);
    assert(count==2 && held==1 && !retained && blocks[2].ptr==3);
    assert(unmaps==2 && !window_space && !window_signal);
    /* A dense direct mapping may borrow staging only inside the saved
       prefix. No application-visible pointer outlives that loan. */
    retained=1;
    window_reserve(2ull<<30);
    blocks[0].direct=1;
    blocks[1].sparse=1;
    window_pin();
    assert(blocks[0].pinned && !blocks[1].pinned && !blocks[2].pinned);
    window_detach();
    assert(!host_used && !blocks[0].pinned && !blocks[0].snapshot);
    window_retire();
    assert(freed==4 && !host_stage);
    /* A steady high-priority writer may prepare next turn's host buffer
       after release, even with only a protected suffix. A pending recall
       or a low host commit budget must prevent that registration. */
    count=0;
    held=1;
    charge=window_peak=16ull<<30;
    window_prepare();
    assert(!host_stage);
    retained=0;
    pressure=1;
    window_prepare();
    assert(!host_stage && !host_slot);
    pressure=0;
    window_prepare();
    assert(host_stage && !host_used && host_slot);
    window_retire();
    assert(freed==5 && !host_stage);
    /* Same span, one dense fragmented return costs more than an untouched
       all-zero snapshot. Choose the high-value range despite its address. */
    phase_mode=PH_MANAGED;
    count=2; held=retained=0;
    charge=window_peak=2ull<<30;
    blocks[0]=(Block){.ptr=5, .span=1ull<<30, .request=1ull<<30, .sparse=1};
    blocks[1]=(Block){.ptr=9, .span=1ull<<30, .request=1ull<<30};
    peer=window_limit(CAP)-1400;
    now=1100; copied_bytes=1ull<<30;
    window_measure(1,1000);
    window_measure(0,900);
    assert(restore_rate.seen && save_rate.seen && blocks[1].phase_returns==1);
    window_keep();
    assert(count==1 && retained==1 && blocks[1].ptr==9 && phase_kept==(1ull<<30));
    return 0;
}
