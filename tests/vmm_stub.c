/* Use the Windows mapping tracker itself. Stand in for the CUDA and Win32 APIs. */
#include <stdlib.h>
#define CHECK(test) do { if (!(test)) abort(); } while (0)
#include <stdint.h>
#include <stddef.h>

#define CUDAAPI
#define CUDA_ERROR_INVALID_HANDLE 400
#ifndef MAX_BLOCKS
#define MAX_BLOCKS 257
#endif
#define CAP 8192
enum { CUDA_SUCCESS = 0, CUDA_ERROR_OUT_OF_MEMORY = 2,
       CU_MEM_ACCESS_FLAGS_PROT_READ = 1, CU_MEM_LOCATION_TYPE_HOST_NUMA = 3, CU_MEM_ACCESS_FLAGS_PROT_READWRITE = 3 };
typedef uint64_t U64, CUdeviceptr, CUmemGenericAllocationHandle;
typedef void *CUcontext;
typedef int CUresult, CUdevice;
#define CU_MEM_ACCESS_FLAGS_PROT_NONE 0
typedef struct { int type, id; } Location;
typedef struct {
    int type, requestedHandleTypes, win32HandleMetaData;
    Location location;
    struct { int compressionType, gpuDirectRDMACapable, usage; } allocFlags;
} CUmemAllocationProp;
typedef struct { Location location; int flags; } CUmemAccessDesc;
typedef struct {
    CUdeviceptr ptr;
    CUcontext origin;
    CUdevice device;
    U64 peer_read,peer_write;
    size_t request, span;
    CUmemGenericAllocationHandle handle;
    CUmemGenericAllocationHandle physical;
    size_t handle_refs;
    int private_handle;
    int direct, released, accessible, readonly, valid, pinned, remote, candidate;
    void *tags;
    size_t cost, heat;
} Block;
static Block blocks[MAX_BLOCKS];
static size_t device_charge[2],count, charge, bytes, snapshots;
static int heap, incompatible, active, failure, automatic;
static CUcontext context = &heap;
static const CUmemAllocationProp prop = { .type = 1, .location = {1, 0} };
static void enter(void) { CHECK(!active++); }
static void grow_vmm(size_t n) { (void)n; enter(); }
static void leave(void) { CHECK(!--active); }
static void AcquireSRWLockExclusive(int *p) { CHECK(!(*p)++); }
static void ReleaseSRWLockExclusive(int *p) { CHECK(!--*p); }
static void hold_residency(const char *why) { CHECK(why); incompatible = 1; }
static size_t gpu_count=1;
static int allowed_device(int id) { return (size_t)id<gpu_count; }
static int real_CtxGetDevice(int *d) { *d=0;return 0; }
static size_t remaining(int id) { CHECK(allowed_device(id)); return CAP-charge; }
static int real_CtxGetCurrent(void **p) { *p = context; return 0; }
static U64 last_map, last_release, retained_physical;
static int access_failure, map_failure;
static void drop_snapshot(Block *b) { CHECK(b->span && snapshots--); }
static int make_snapshot(Block *b) { CHECK(b->span); snapshots++; return 0; }
static int real_MemCreate(U64 *h, size_t n, const CUmemAllocationProp *p, U64 f) {
    static U64 next;
    CHECK(p && n && !f);
    *h = ++next;
    return failure;
}
static int real_MemMap(U64 ptr, size_t n, size_t off, U64 h, U64 f) {
    CHECK(ptr && n && h && !off && !f);
    last_map = h;
    return failure || map_failure;
}
static int real_MemRelease(U64 h) { CHECK(h); last_release = h; return failure; }
static int real_MemUnmap(U64 ptr, size_t n) { CHECK(ptr && n); return failure; }
static int real_MemSetAccess(U64 ptr, size_t n, const CUmemAccessDesc *a, size_t len) {
    CHECK(ptr && n && a && len);
    return failure || access_failure;
}
static int real_MemRetainAllocationHandle(U64 *h, void *p) {
    CHECK(h && p);
    *h = retained_physical;
    return failure;
}

static int double_buffer, gpu_check;
#define TILE_BYTES 2048
static int zero_fill(const Block *b, size_t off) { return b->ptr == 2048 && !off; }
static int disk_source(const Block *b, size_t off) { (void)b; (void)off; return 0; }
#include "../experiment/app_vmm.h"
#define MAX_GPUS 2
#define NVSB_APP
#define CUDA(x) CHECK((x) == CUDA_SUCCESS)
#include "../experiment/group_map.h"

static void private_lifetime(void) {
    CUmemAccessDesc access = {{1, 0}, 3};
    U64 h, ref;
    automatic = private_vmm = 1;
    CHECK(!private_id(PRIVATE_BASE) && !private_id(PRIVATE_BASE + 1));
    CHECK(!track_MemCreate(&h, 1024, &prop, 0) && private_id(h));
    Block *b = by_handle(h);
    CHECK(b && b->handle_refs == 1 && b->physical != h);
    CHECK(!track_MemMap(1024, 1024, 0, h, 0) && last_map == b->physical);
    CHECK(!track_MemSetAccess(1024, 1024, &access, 1) && disposition(b) == 1);
    /* Model a completed park. Never publish failed maps or permissions. */
    U64 old = b->physical;
    b->physical = 0;
    map_failure = 1;
    CHECK(map_block(b) && !b->physical && last_release == last_map);
    map_failure = 0;
    access_failure = 1;
    CHECK(map_block(b) && !b->physical && last_release == last_map);
    access_failure = 0;
    CHECK(!map_block(b) && b->physical != old && b->physical == last_map && b->handle == h);
    CHECK(last_release != b->physical && b->ptr == 1024);
    retained_physical = b->physical;
    CHECK(!track_MemRetainAllocationHandle(&ref, (void *)1024) && ref == h);
    CHECK(disposition(b) == 2 && b->handle_refs == 2);
    CHECK(!track_MemRelease(ref) && b->handle_refs == 1 && disposition(b) == 1);
    CHECK(!track_MemMap(2048, 1024, 0, h, 0) && last_map == b->physical);
    CHECK(!track_MemMap(3072, 1024, 0, h, 0) && alias_count == 2);
    CHECK(!track_MemSetAccess(1024, 3072, &access, 1));
    access.flags = 1;
    CHECK(!track_MemSetAccess(3072, 1024, &access, 1));
    CHECK(!track_MemRelease(h) && last_release == retained_physical);
    CHECK(disposition(b) == 2 && !incompatible && charge == 1024);
    split_backing();
    CHECK(!count && held == 1);
    join_backing();
    failure = 1;
    CHECK(track_MemUnmap(1024, 2048) && alias_count == 2 && b->ptr == 1024);
    failure = 0;
    CHECK(!track_MemUnmap(1024, 2048) && alias_count == 0);
    CHECK(b->ptr == 3072 && b->readonly && disposition(b) == 1);
    CHECK(!track_MemUnmap(3072, 1024) && !count && !snapshots && !charge);
    CHECK(track_MemRelease(h) == CUDA_ERROR_INVALID_HANDLE);
    CHECK(track_MemMap(1024, 1024, 0, h, 0) == CUDA_ERROR_INVALID_HANDLE);
    CHECK(!track_MemCreate(&ref, 1024, &prop, 0) && ref != h);
    CHECK(!track_MemRelease(ref) && !incompatible);
    CHECK(private_id(h) && private_id(ref) && !private_id(ref + 1));
    CHECK(!track_MemCreate(&h, 1024, &prop, 0));
    CHECK(!track_MemMap(1024, 1024, 0, h, 0));
    b = by_handle(h);
    old = b->physical;
    retained_physical = old + 99;
    CHECK(!track_MemRetainAllocationHandle(&ref, (void *)1024));
    CHECK(incompatible && ref == retained_physical && b->physical == old && b->handle_refs == 1);
    CHECK(!track_MemRelease(ref) && last_release == retained_physical);
    CHECK(!track_MemRelease(h) && last_release == old);
    CHECK(!track_MemUnmap(1024, 1024) && !count && !snapshots && !charge);
    incompatible = 0;
    automatic = private_vmm = 0;
}

/* One shared view and one retained reference must not strand the other
 * live handles. Check bytes, not just a successful park transition. */
static void private_accounting(void) {
    automatic = private_vmm = 1;
    CUmemAccessDesc access = {{1, 0}, 3};
    U64 h[8], extra;
    size_t num = 0, saved = 0, span = 0;
    for (size_t i = 0; i < 8; ++i) {
        CHECK(!track_MemCreate(h+i, 1024, &prop, 0));
        CHECK(!track_MemMap(1024*(i+1), 1024, 0, h[i], 0));
    }
    CHECK(!track_MemSetAccess(1024, 8192, &access, 1));
    CHECK(!track_MemMap(9216, 1024, 0, h[1], 0));
    CHECK(!track_MemSetAccess(9216, 1024, &access, 1));
    retained_physical = by_handle(h[5])->physical;
    CHECK(!track_MemRetainAllocationHandle(&extra, (void *)6144));
    CHECK(!incomplete_mapping() && !incompatible && charge == 8192);
    reclaimable(&num, &saved, &span);
    CHECK(num == 6 && saved == 6144 && span == 6144);
    split_backing();
    CHECK(count == 6 && held == 2 && charge == 8192);
    join_backing();
    CHECK(!track_MemRelease(extra) && !track_MemUnmap(9216, 1024));
    num = saved = span = 0;
    reclaimable(&num, &saved, &span);
    CHECK(num == 8 && saved == 8192 && span == 8192);
    for (size_t i = 0; i < 8; ++i) CHECK(!track_MemRelease(h[i]));
    CHECK(!track_MemUnmap(1024, 8192));
    CHECK(!incompatible && !snapshots && !charge && !alias_count && !count);
    automatic = private_vmm = 0;
}

/* Differential oracle for the former scan-and-swap policy. Compare the
 * complete order, including ties, skipped remote mappings and the suffix. */
static uint32_t rng = 911;
static unsigned sample(void) {
    rng = 1664525u * rng + 1013904223u;
    return rng >> 8;
}

static size_t reference(Block *ref, size_t n, size_t budget) {
    size_t left=n;
    while (budget && left) {
        size_t best=left;
        for (size_t i=0; i<left; i++) {
            Block *x=&ref[i];
            if (x->remote || x->span>budget) continue;
            if (best==left) {best=i; continue;}
            Block *y=&ref[best];
            if (x->candidate!=y->candidate ? !x->candidate :
                double_buffer && x->cost!=y->cost ? x->cost>y->cost : x->span>y->span) best=i;
        }
        if (best==left) break;
        Block item=ref[best];
        ref[best]=ref[--left];
        ref[left]=item;
        budget-=item.span;
    }
    return left;
}

static void compare_retention(void) {
    Block ref[MAX_BLOCKS];
    for (size_t trial=0; trial<2000; ++trial) {
        size_t n = trial % (MAX_BLOCKS+1), budget = sample() % (1 + n*4096);
        double_buffer = sample() & 1;
        for (size_t i=0; i<n; ++i) {
            size_t size = 2048 * (1 + sample() % 5);
            blocks[i] = (Block){.ptr=2048*(i+1), .request=size-(sample()%9), .span=size,
                .candidate=sample()%3==0, .remote=sample()%5==0, .heat=sample()%3, .pinned=sample()&1};
            ref[i] = blocks[i];
            if (double_buffer) ref[i].cost = retention_cost(&ref[i]);
        }
        count=n;
        retain_backing(budget);
        size_t left=reference(ref,n,budget);
        CHECK(count==left && held==n-left && retained==held);
        join_backing();
        for (size_t i=0; i<n; ++i) CHECK(ref[i].ptr==blocks[i].ptr);
    }
    count=0;
}

int main(void) {
    compare_retention();
    private_lifetime();
    private_accounting();
    double_buffer=1;
    blocks[0]=(Block){.request=2048,.span=2048,.ptr=2048};
    blocks[1]=(Block){.request=2048,.span=2048,.ptr=4096};
    count=2;
    retain_backing(2048);
    CHECK(count==1 && blocks[1].ptr==4096 && held==1);
    join_backing();
    blocks[0].ptr=8192;
    blocks[0].heat=512;
    retain_backing(2048);
    CHECK(count==1 && blocks[1].ptr==8192 && held==1);
    join_backing(); count=0; double_buffer=0;
    for (unsigned i = 0; i < 8; ++i)
        CHECK(reusable[i] == ((i & 1) && (i & 6)));
    CUmemAccessDesc access = {{1, 0}, 3};
    U64 a, b;
    size_t num, saved, span;
    failure = CUDA_ERROR_OUT_OF_MEMORY;
    CHECK(track_MemCreate(&a, 1024, &prop, 0) == failure && !charge && !count && !snapshots);
    failure = 0;
    CHECK(!track_MemCreate(&a, 1024, &prop, 0) && incomplete_mapping());
    CHECK(!track_MemMap(1024, 1024, 0, a, 0) && incomplete_mapping());
    CHECK(!track_MemSetAccess(1024, 1024, &access, 1) && !incomplete_mapping());
    CHECK(!track_MemCreate(&b, 2048, &prop, 0));
    CHECK(!track_MemMap(2048, 2048, 0, b, 0));
    CHECK(!track_MemRelease(b) && incomplete_mapping());
    CHECK(!track_MemSetAccess(2048, 2048, &access, 1) && !incomplete_mapping());
    gpu_count=2;
    CUmemAccessDesc access_list[] = {access, {{1,1},CU_MEM_ACCESS_FLAGS_PROT_READWRITE}};
    CHECK(!track_MemSetAccess(2048,2048,access_list,2));
    CHECK(!incompatible && blocks[1].peer_write==2 && blocks[1].device==0);
    access_list[1].flags=CU_MEM_ACCESS_FLAGS_PROT_READ;
    CHECK(!track_MemSetAccess(2048,2048,&access_list[1],1));
    CHECK(blocks[1].peer_read==2 && !blocks[1].peer_write);
    access_list[1].flags=CU_MEM_ACCESS_FLAGS_PROT_NONE;
    CHECK(!track_MemSetAccess(2048,2048,&access_list[1],1));
    CHECK(!blocks[1].peer_read && !blocks[1].peer_write && !incomplete_mapping());
    gpu_count=1;
    for (int i = 0; i < 100; i++) {
        split_backing();
        CHECK(count == 1 && blocks[0].ptr == 2048 && held == 1 && charge == 3072);
        reclaimable(&num, &saved, &span);
        CHECK(num == 1 && saved == 2048 && span == 2048);
        retain_backing(2047);
        CHECK(count == 1);
        retain_backing(2048);
        CHECK(!count && held == 2 && charge == 3072);
        join_backing();
        CHECK(count == 2 && !held && by_handle(a)->ptr == 1024);
    }
    CUmemAccessDesc ro = access;
    ro.flags = CU_MEM_ACCESS_FLAGS_PROT_READ;
    blocks[0].valid = 1;
    CHECK(!track_MemSetAccess(blocks[0].ptr, blocks[0].span, &ro, 1));
    CHECK(blocks[0].readonly && !blocks[0].valid);
    CHECK(!track_MemSetAccess(blocks[0].ptr, blocks[0].span, &access, 1) && !blocks[0].readonly);
    CHECK(track_MemCreate(&b, 6144, &prop, 0) == CUDA_ERROR_OUT_OF_MEMORY);
    failure = 1;
    CHECK(track_MemUnmap(1024, 3072) && count == 2 && snapshots == 2);
    failure = 0;
    CHECK(!track_MemUnmap(1024, 3072) && incomplete_mapping());
    CHECK(count == 1 && charge == 1024 && !by_handle(a)->ptr);
    CHECK(!track_MemRelease(a) && !charge && !count && !snapshots);
    CUmemAllocationProp cpu = prop;
    cpu.location.type = CU_MEM_LOCATION_TYPE_HOST_NUMA;
    CHECK(!track_MemCreate(&a, 65536, &cpu, 0) && !charge && !count && host_count == 1);
    CHECK(!track_MemMap(8192, 65536, 0, a, 0));
    CHECK(!track_MemSetAccess(8192, 65536, &access, 1));
    CHECK(!track_MemRelease(a) && !track_MemUnmap(8192, 65536));
    CHECK(!host_count && !incompatible && !active && !heap);
    CHECK(!track_MemCreate(&a, 1024, &prop, 0));
    CHECK(!track_MemMap(1024, 1024, 0, a, 0));
    CHECK(!track_MemMap(2048, 1024, 0, a, 0) && incompatible);
    incompatible = 0;
    CHECK(!track_MemRetainAllocationHandle(&a, &heap) && incompatible);
    return 0;
}
