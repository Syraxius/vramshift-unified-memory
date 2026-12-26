/* Failure injection around the production private-mapping transactions.
 * All addresses are opaque. A byte models each allocation's payload. */
#include <assert.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <setjmp.h>
#include "../experiment/execution.h"
#include "../experiment/auto_window_policy.h"
#include "../experiment/pressure_policy.h"
#define M ((size_t)1<<20)
static size_t capacity,initial_free;
#define CAP capacity
#define MAX_BLOCKS 16
#define CUDA_SUCCESS 0
#define CUDA_ERROR_OUT_OF_MEMORY 2
#define CUDA_ERROR_NOT_READY 600
#define CU_EVENT_DISABLE_TIMING 2
#define CU_MEM_ALLOC_GRANULARITY_MINIMUM 0
#define CUDA(rc) assert((rc)==0)
typedef int CUresult, CUevent, CUmemGenericAllocationHandle;
typedef void *CUcontext;
typedef uintptr_t CUdeviceptr;
typedef struct {unsigned location;} Prop;
typedef struct {size_t dwLength,ullAvailPhys,ullAvailPageFile;} MEMORYSTATUSEX;
typedef struct {uint64_t QuadPart;} LARGE_INTEGER;
typedef struct {
    CUdeviceptr ptr;
    CUcontext origin;
    size_t request,span;
    int movable, in_ram, peer_read, peer_write, device, retirement, page, direct, remote, host_handle;
} Block;

static struct { int seat; } admission;
static int gate, capture_guard, heap, captures, incompatible, probing, peers[1];
static int automatic=1, calls=1, running=1, gpu_count=1, remote_mode, compact_pages;
static CUcontext context=&gate, submission_context=&gate;
static Prop prop={1}, host_prop={2};
static size_t count,charge,ram_mapped,gran=2*M;
static Block blocks[MAX_BLOCKS];
enum Error { OK, BUSY, RETAIN, CREATE, RANGE, ACCESS, COPY, SYNC, READ, DAMAGE, UNMAP, INSTALL,
             ROLLBACK, REQUERY, OOM, STALE, NO_RAM, NO_SCRATCH };
static enum Error error;
static int mappings[32], refs[64], created, reserved;
static unsigned char data[64];
static size_t readings, now;
static jmp_buf panic;
static void fault(const char *s,int rc) {
    assert(error==ROLLBACK && rc==-1 && !strcmp(s,"active-rollback"));
    longjmp(panic,1);
}
static int GlobalMemoryStatusEx(MEMORYSTATUSEX *m) {
    m->ullAvailPhys=m->ullAvailPageFile=8*CAP;
    return error!=NO_RAM;
}
static int real_MemGetAllocationGranularity(size_t *unit, Prop *p, int flag) {
    assert(p==&host_prop && !flag); *unit=gran; return 0;
}
static int real_MemCreate(int *h,size_t n,Prop *p,int flags) {
    assert(n && !flags && (p==&prop || p==&host_prop));
    if (error==CREATE) return 2;
    *h=++created; refs[*h]=1; return 0;
}
static int real_MemRetainAllocationHandle(int *h, void *p) {
    if (error==RETAIN) return 2;
    *h=mappings[(uintptr_t)p]; assert(*h); refs[*h]++; return 0;
}
static int real_MemRelease(int h) {
    assert(h && refs[h]>0); refs[h]--; return 0;
}
static int real_MemAddressReserve(CUdeviceptr *p,size_t n,int a,int b,int c) {
    assert(!reserved && n && !(a|b|c));
    if (error==RANGE) return 2;
    *p=31; reserved=1; return 0;
}
static int real_MemAddressFree(CUdeviceptr p,size_t n) {
    assert(n && reserved && p==31 && !mappings[p]); reserved=0; return 0;
}
static int remote_alias(CUdeviceptr p,size_t n,int h,unsigned loc) {
    assert(loc==1 && n && !mappings[p] && refs[h]>0);
    if (p==31 && error==ACCESS) return 0;
    if (p!=31 && ((error==INSTALL && h>8) || error==ROLLBACK)) return 0;
    mappings[p]=h; refs[h]++; return 1;
}
static int real_MemUnmap(CUdeviceptr p,size_t n) {
    assert(n && mappings[p]);
    if (error==UNMAP && p!=31) return 1;
    real_MemRelease(mappings[p]); mappings[p]=0; return 0;
}
static CUresult map_block(Block *b) {
    assert(b->span); return error==OOM ? 2 : 0;
}
static int real_CtxGetCurrent(CUcontext *p) { *p=context; return 0; }
static int real_EventCreate(CUevent *p,int flags) { assert(flags==2); *p=1; return 0; }
static int record(CUcontext c,CUevent e) { assert(c==context && e==1); return 0; }
static int (*record_context)(CUcontext,CUevent)=record;
static int destroy(CUevent e) { assert(e==1); return 0; }
static int (*destroy_free)(CUevent)=destroy;
static int incomplete_mapping(void) {return 0;}
static int real_EventQuery(CUevent e) {assert(e==1);return error==BUSY ? 600 : 0;}
static void QueryPerformanceCounter(LARGE_INTEGER *v) {v->QuadPart=++now;}
static void QueryPerformanceFrequency(LARGE_INTEGER *v) {v->QuadPart=1000;}
static int real_MemcpyDtoD(CUdeviceptr dst, CUdeviceptr src,size_t n) {
    assert(n==1 && mappings[dst] && mappings[src]);
    data[mappings[dst]]=data[mappings[src]]+(error==DAMAGE); return error==COPY;
}
static int real_CtxSynchronize(void) {return error==SYNC;}
static int real_MemcpyDtoH(void *p,CUdeviceptr a,size_t n) {
    assert(n==1); *(unsigned char*)p=data[mappings[a]]; return error==READ;
}
static int real_MemGetInfo(size_t *available,size_t *total) {
    ++readings;
    if(error==REQUERY && readings==2) return 700;
    *total=CAP;
    *available=initial_free + ((error==STALE || readings==2) ? 0 : ram_mapped);
    return 0;
}
static int TryAcquireSRWLockExclusive(int *s) {if(*s)return 0; *s=1;return 1;}
static void ReleaseSRWLockExclusive(int *s) {assert(*s);*s=0;}
static void drain_async(void) {assert(heap && gate && capture_guard && calls==1);}
static int real_MemAllocHost(void **p,size_t n) {
    if(error==NO_SCRATCH)return 2;
    *p=malloc(n);assert(*p);return 0;
}
static int real_MemFreeHost(void *p) {free(p);return 0;}
#include "../experiment/pressure_map.h"
#include "../experiment/pressure_active.h"

static void fixture(enum Error err,size_t total,size_t available,unsigned rows) {
    assert(rows<=MAX_BLOCKS);
    error=err;
    capacity=total;
    initial_free=available;
    memset(mappings,0,sizeof mappings);
    memset(refs,0,sizeof refs);
    count=rows; created=rows; charge=count*256*M; reserved=0;
    readings=ram_mapped=pressure_anchor=pressure_peak=0;
    for(unsigned i=0;i<count;i++) {
        blocks[i]=(Block){.ptr=i+1,.origin=context,.span=256*M,.request=1,.movable=1};
        refs[i+1]=1; mappings[i+1]=i+1; data[i+1]=i+33;
    }
}
static void reset(enum Error err) {fixture(err,8192*M,600*M,8);}
static void intact(void) {
    assert(!reserved && !mappings[31]);
    unsigned live=0;
    for(int h=1;h<=created;h++) live+=refs[h];
    assert(live==count);
    for(size_t i=0;i<count;i++) {
        assert(blocks[i].ptr==i+1 && mappings[i+1] && data[mappings[i+1]]==i+33);
        assert(blocks[i].origin==context);
    }
}

/* The engine checks a truncated diagnostic before it requests a buffer.
 * Exercise the production relocation loop even when the first release
 * is still invisible to the driver. Include the largest encoder that
 * could be displayed as 539 MiB and the fractional MiB of device RAM. */
static void check_vision(size_t available, int enough) {
    fixture(OK,25756696576ull,available,enough ? MAX_BLOCKS : 8);
    size_t total=CAP, free_now=available, target=CAP-(window_limit(CAP)<<20);
    const size_t threshold=(1536+540)*M-1;
    assert(available<threshold);
    assert(!pressure_balance(&free_now,&total,0));
    assert(total==CAP && free_now==initial_free+ram_mapped);
    assert(ram_mapped<=pressure_budget(target,initial_free));
    assert((free_now>=threshold)==enough);
    assert(recovery_result()==(enough ? MEM_RECOVERED : MEM_LIMIT));
    if(enough) assert(free_now>=target && free_now-target<256*M);
    else assert(ram_mapped==charge && free_now<target);
    intact();
}

int main(void) {
    size_t observed[]={0,979,1061,1077,1794,1969,1997};
    for (size_t i=0;i<sizeof observed/sizeof *observed;i++) check_vision(observed[i]*M,1);
    check_vision(0,0);
    size_t free_now=0,total=0;
    for(enum Error step=BUSY;step<=NO_SCRATCH;step++) {
        if(step==ROLLBACK || step==REQUERY || step==STALE || step==OOM) continue;
        reset(step);
        assert(!pressure_balance(&free_now,&total,0));
        if(step==INSTALL) assert(recovery_result()==MEM_ROLLBACK);
        if(step==NO_SCRATCH) assert(recovery_result()==MEM_NO_SCRATCH);
        if(step==BUSY) assert(recovery_result()==MEM_FENCE);
        assert(!ram_mapped && !heap && !gate && !capture_guard);
        intact();
    }
    reset(OK);
    /* First sample after a move is stale. A real second move is needed. */
    assert(!pressure_balance(&free_now,&total,0));
    assert(readings==3 && ram_mapped==512*M && pressure_anchor==charge);
    assert(free_now==1112*M);
    intact();
    assert(!pressure_balance(&free_now,&total,1));
    assert(!ram_mapped && !pressure_anchor);
    intact();
    reset(REQUERY);
    assert(pressure_balance(&free_now,&total,0)==700 && ram_mapped==256*M);
    intact();
    assert(recovery_result()==MEM_DRIVER);
    reset(STALE);
    assert(!pressure_balance(&free_now,&total,0));
    assert(ram_mapped==768*M && free_now==600*M && readings==4);
    intact();
    reset(OK);
    int *unsafe[]={&captures,&incompatible,&admission.seat,&probing,&peers[0],&heap,&gate,&capture_guard};
    for(size_t i=0;i<sizeof unsafe/sizeof *unsafe;i++){
        *unsafe[i]=1;
        assert(!pressure_balance(&free_now,&total,0));
        assert(!readings && !ram_mapped);
        *unsafe[i]=0;
    }
    calls=2;
    assert(!pressure_balance(&free_now,&total,0) && !readings);
    assert(recovery_result()==MEM_BUSY);
    calls=1;
    for(size_t i=0;i<count;i++)blocks[i].retirement=1;
    assert(!pressure_balance(&free_now,&total,0) && !ram_mapped);
    intact();
    assert(recovery_result()==MEM_NO_MAPPING);
    reset(OOM);
    Block new_block={.ptr=20,.span=16*M,.request=1};
    assert(map_private(&new_block,0,0)==2 && !new_block.in_ram);
    assert(!map_private(&new_block,1,0) && new_block.in_ram && ram_mapped==16*M);
    assert(!real_MemUnmap(new_block.ptr,new_block.span));
    pressure_forget(&new_block);
    intact();
    /* A double failure must never return with a dangling application pointer. */
    reset(ROLLBACK);
    unsigned char *scratch=malloc(2*PRESSURE_TILE);
    if (!setjmp(panic)) {
        pressure_move(blocks,scratch);
        abort();
    }
    free(scratch);
    assert(!mappings[1]);
    return 0;
}
