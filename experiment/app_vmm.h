/* Application-owned virtual addresses. Only a complete, local, non-exportable
 * mapping with a single view, release authority and validated read or
 * read/write access can join the snapshot set.
 * MinHook's real_* trampolines keep the broker's own driver calls separate. */
#include "eligible.h"
#include "automatic.h"

/* Opaque IDs for local, non-exportable device handles only. Never derive
 * a pointer from an ID, never recycle one, and never send it to CUDA.
 * Eligible blocks have a single reference and a single, complete view. */
static int private_vmm;
static U64 next_private;
#define PRIVATE_BASE UINT64_C(0xf5a7000000000000)
#define PRIVATE_LIMIT UINT64_C(0x0000ffffffffffff)
static int private_id(CUmemGenericAllocationHandle h) {
    /* Reject stale IDs we issued, without claiming every native handle
       with the same high bits. next_private never wraps or resets. */
    return h > PRIVATE_BASE && h - PRIVATE_BASE <= next_private;
}

/* Only for private, full-length aliases on one device. Keep the physical
 * allocation on the card while it has several virtual addresses. A block
 * can move in the table, so key its aliases by the primary address. */
typedef struct {
    CUdeviceptr ptr, primary;
    size_t span;
    int accessible, readonly;
} LocalAlias;
static LocalAlias aliases[MAX_BLOCKS];
static size_t alias_count;

static LocalAlias *alias_for(CUdeviceptr ptr, int primary) {
    for (size_t i = 0; i < alias_count; ++i)
        if ((primary ? aliases[i].primary : aliases[i].ptr) == ptr) return aliases + i;
    return NULL;
}

/* The heap is locked. The old address was unmapped, its other full views
 * are still live. Keep the handle's release bit and its single charge. */
static int promote_alias(Block *b) {
    LocalAlias *next = alias_for(b->ptr, 1);
    if (!next) return 0;
    for (size_t j = 0; j < alias_count; ++j)
        if (aliases[j].primary == b->ptr) aliases[j].primary = next->ptr;
    b->ptr = next->ptr;
    b->accessible = next->accessible;
    b->readonly = next->readonly;
    b->valid = 0;
    *next = aliases[--alias_count];
    return 1;
}

/* The gate is held and calls == 0. Inspect the actual table rather than
   relying on a second count of in-progress mappings. */
static unsigned disposition(const Block *b) {
#ifdef VRAMSHIFT_RETURN_WINDOW
    /* These mappings already occupy host memory. Saving them again would
       consume a second host copy without making any device memory free. */
    if (b->in_ram && b->movable) return 2;
#endif
    int unique = !b->direct || !alias_for(b->ptr, 1);
    unsigned transferable = auto_detach[unique + 2 * !!b->released + 4 * !!b->private_handle +
                                         8 * (b->handle_refs == 1)];
    unsigned index = !!b->direct + 2 * !!b->ptr + 4 * transferable + 8 * !!b->accessible;
    return eligible[index];
}

static int incomplete_mapping(void) {
    for (size_t i = 0; i < count; i++)
        if (!disposition(&blocks[i])) return 1;
    return 0;
}

/* Keep non-transferable VMM handles and mappings intact. The prefix is
   the only input to save, unmap, rollback and restore. charge always includes
   the tail so even concurrent memory queries see the full allocation cost. */
static size_t held, retained;
static void split_backing(void) {
    size_t all = count;
    for (size_t i = 0; i < count;) {
        if (disposition(&blocks[i]) == 1) { i++; continue; }
        Block b = blocks[i];
        blocks[i] = blocks[--count];
        blocks[count] = b;
    }
    held = all - count;
}

/* Historical costs only order candidates. They never suppress a save.
   Score by expected upload, exact check, pageable staging and file read
   bytes per physical byte. Bound the scale before multiplying by 1024. */
static size_t retention_cost(const Block *b) {
    size_t value = gpu_check && b->tags ? 0 : b->request;
    for (size_t off = 0; off < b->request; off += TILE_BYTES) {
        if (zero_fill(b, off)) continue;
        size_t n = b->request - off;
        if (n > TILE_BYTES) n = TILE_BYTES;
        value += n * (b->pinned ? 1 : disk_source(b, off) ? 3 : 2);
    }
    return value * 1024 / b->span + b->heat;
}

/* Replay the same greedy policy and swap order without scanning the whole
 * table for every winner. A tournament leaf is a table index or MAX_BLOCKS.
 * Ties go to the lower current index, including after moving the last row.
 * The budget only decreases, so an oversize loser never needs reinsertion. */
_Static_assert(MAX_BLOCKS <= UINT16_MAX, "retention index width");
static uint16_t preferred(uint16_t a, uint16_t b) {
    if (a == MAX_BLOCKS) return b;
    if (b == MAX_BLOCKS) return a;
    const Block *x = &blocks[a], *y = &blocks[b];
    if (x->candidate != y->candidate) return x->candidate ? b : a;
    if (double_buffer && x->cost != y->cost) return x->cost > y->cost ? a : b;
    if (x->span != y->span) return x->span > y->span ? a : b;
    return a < b ? a : b;
}

static void update_leaf(uint16_t *tree, size_t pos, uint16_t value) {
    tree[pos] = value;
    while ((pos /= 2)) tree[pos] = preferred(tree[pos*2], tree[pos*2+1]);
}

static void retain_backing(size_t room) {
    if (!count || !room) return;
    size_t base = count, smallest = SIZE_MAX;
    uint16_t tree[MAX_BLOCKS * 2];
    for (size_t i = 0; i < base; ++i) {
        Block *b = &blocks[i];
        tree[base+i] = MAX_BLOCKS;
        if (b->remote || b->span > room) continue;
        if (b->span < smallest) smallest = b->span;
        if (double_buffer) b->cost = retention_cost(b);
        tree[base+i] = (uint16_t)i;
    }
    if (smallest > room) return;
    for (size_t i = base; --i;) tree[i] = preferred(tree[i*2], tree[i*2+1]);
    while (room >= smallest && tree[1] != MAX_BLOCKS) {
        size_t best = tree[1];
        if (blocks[best].span > room) {
            update_leaf(tree, base + best, MAX_BLOCKS);
            continue;
        }
        Block item = blocks[best];
        room -= item.span;
        --count;
        update_leaf(tree, base + count, MAX_BLOCKS);
        if (best != count) {
            blocks[best] = blocks[count];
            int fits = !blocks[best].remote && blocks[best].span <= room;
            update_leaf(tree, base + best, fits ? (uint16_t)best : MAX_BLOCKS);
        }
        blocks[count] = item;
        held++;
        retained++;
    }
}

static void join_backing(void) {
    count += held;
    held = retained = 0;
}

static void reclaimable(size_t *num, size_t *saved, size_t *span) {
    *num = *saved = *span = 0;
    for (size_t i = 0; i < count; i++) {
        if (disposition(&blocks[i]) != 1) continue;
        (*num)++;
        *saved += blocks[i].request;
        *span += blocks[i].span;
    }
}

static void vmm_enter(void) {
    enter();
    AcquireSRWLockExclusive(&heap);
}

static CUresult vmm_leave(CUresult rc) {
    ReleaseSRWLockExclusive(&heap);
    leave();
    return rc;
}

static Block *by_handle(CUmemGenericAllocationHandle h) {
    for (size_t i = 0; i < count; i++)
        if (blocks[i].direct && !blocks[i].released && blocks[i].handle == h) return &blocks[i];
    return NULL;
}

/* A CPU NUMA allocation never moves or consumes GPU backing. Keep enough
   ownership information to distinguish its map, access and release calls
   from unknown device handles. As with cuMemHostAlloc, this RAM belongs
   to the application, outside the broker's snapshot pin allowance. */
typedef struct {
    CUmemGenericAllocationHandle handle;
    CUdeviceptr ptr;
    size_t span;
    int released;
} HostMapping;
static HostMapping hosts[MAX_BLOCKS];
static size_t host_count;

static HostMapping *host_handle(CUmemGenericAllocationHandle h) {
    for (size_t i = 0; i < host_count; i++)
        if (!hosts[i].released && hosts[i].handle == h) return &hosts[i];
    return NULL;
}

static HostMapping *host_range(CUdeviceptr ptr, size_t n) {
    for (size_t i = 0; i < host_count; i++) {
        HostMapping *h = &hosts[i];
        if (h->ptr && ptr >= h->ptr && ptr-h->ptr < h->span && n <= h->span-(ptr-h->ptr)) return h;
    }
    return NULL;
}

static CUresult CUDAAPI track_MemCreate(CUmemGenericAllocationHandle *handle, size_t n,
                                         const CUmemAllocationProp *p, U64 flags) {
    int local = p && !flags && !p->requestedHandleTypes && !p->win32HandleMetaData &&
        !p->allocFlags.compressionType && !p->allocFlags.gpuDirectRDMACapable && !p->allocFlags.usage &&
        p->type == prop.type;
    grow_vmm(local && p->location.type == prop.location.type && p->location.id == 0 ? n : 0);
    AcquireSRWLockExclusive(&heap);
    CUcontext current = NULL;
    CUdevice device = -1;
    int ordinary = local && p->location.type == prop.location.type &&
        real_CtxGetCurrent(&current) == CUDA_SUCCESS && current &&
        real_CtxGetDevice(&device) == CUDA_SUCCESS && p->location.id == device && allowed_device(device) &&
        (gpu_count > 1 || !context || context == current);
#ifdef VRAMSHIFT_RETURN_WINDOW
    window_growth(ordinary && !incompatible ? n : 0);
#endif
    if (!ordinary || incompatible) {
        CUresult rc = real_MemCreate(handle, n, p, flags);
        if (rc == CUDA_SUCCESS && !incompatible) {
            if (local && p->location.type == CU_MEM_LOCATION_TYPE_HOST_NUMA && host_count < MAX_BLOCKS)
                hosts[host_count++] = (HostMapping){ .handle = *handle, .span = n };
            else hold_residency("unsupported cuMemCreate");
        }
        return vmm_leave(rc);
    }
    if (!n || n > remaining(device) || count == MAX_BLOCKS) {
#ifdef NVSB_APP
        if (remote_mode)
            fprintf(stderr, "VRAMShift: device-only mapping needs %zu bytes, %zu bytes available.\n",
                    n, remaining(device));
#endif
        return vmm_leave(CUDA_ERROR_OUT_OF_MEMORY);
    }
    Block b = { .origin=current, .device=device, .request = n, .span = n, .direct = 1 };
    CUresult rc = make_snapshot(&b);
    if (rc != CUDA_SUCCESS) return vmm_leave(rc);
    rc = real_MemCreate(handle, n, p, flags);
    if (rc != CUDA_SUCCESS) {
        drop_snapshot(&b);
        return vmm_leave(rc);
    }
    context = current;
    b.handle = *handle;
    if (automatic && private_vmm && gpu_count == 1 && next_private < PRIVATE_LIMIT) {
        b.physical = *handle;
        b.private_handle = 1;
        b.handle_refs = 1;
        b.handle = *handle = PRIVATE_BASE | ++next_private;
    }
    blocks[count++] = b;
    device_charge[device] += n;
    charge += n;
    bytes += n;
#ifdef VRAMSHIFT_RETURN_WINDOW
    window_observe();
#endif
    return vmm_leave(rc);
}

static CUresult CUDAAPI track_MemMap(CUdeviceptr ptr, size_t n, size_t offset,
                                      CUmemGenericAllocationHandle handle, U64 flags) {
    vmm_enter();
    Block *b = by_handle(handle);
    HostMapping *h = host_handle(handle);
    if (!b && private_id(handle)) return vmm_leave(CUDA_ERROR_INVALID_HANDLE);
    CUresult rc = real_MemMap(ptr, n, offset, b && b->private_handle ? b->physical : handle, flags);
    if (rc == CUDA_SUCCESS) {
        if (!ptr || offset || flags) hold_residency("nonstandard cuMemMap");
        else if (h && !b && !h->ptr && h->span == n) h->ptr = ptr;
        else if (b && !h && !b->ptr && b->span == n) b->ptr = ptr;
        else if (automatic && gpu_count == 1 && b && !h && b->ptr && b->ptr != ptr &&
                 b->span == n && alias_count < MAX_BLOCKS && !alias_for(ptr, 0)) {
            aliases[alias_count++] = (LocalAlias){ .ptr = ptr, .primary = b->ptr, .span = n };
            b->valid = 0;
        }
        else hold_residency("aliased cuMemMap");
    }
    return vmm_leave(rc);
}

static CUresult CUDAAPI track_MemRelease(CUmemGenericAllocationHandle handle) {
    vmm_enter();
    Block *b = by_handle(handle);
    HostMapping *h = host_handle(handle);
    if (!b && private_id(handle)) return vmm_leave(CUDA_ERROR_INVALID_HANDLE);
    CUresult rc = real_MemRelease(b && b->private_handle ? b->physical : handle);
    if (rc == CUDA_SUCCESS) {
        if (b && b->private_handle && --b->handle_refs) return vmm_leave(rc);
        if (h && !b) {
            if (h->ptr) h->released = 1;
            else *h = hosts[--host_count];
        } else if (!b || h) hold_residency("unmatched cuMemRelease");
        else if (!b->ptr) {
            drop_snapshot(b);
            device_charge[b->device] -= b->span;
            charge -= b->span;
            bytes -= b->request;
            *b = blocks[--count];
        } else b->released = 1;
    }
    return vmm_leave(rc);
}

static CUresult CUDAAPI track_MemSetAccess(CUdeviceptr ptr, size_t n,
                                           const CUmemAccessDesc *access, size_t len) {
    vmm_enter();
    CUresult rc = real_MemSetAccess(ptr, n, access, len);
    if (rc == CUDA_SUCCESS && !host_range(ptr, n)) {
        if (automatic && gpu_count == 1 && len == 1 && access &&
            access->location.type == prop.location.type && allowed_device(access->location.id) &&
            (access->flags == CU_MEM_ACCESS_FLAGS_PROT_READWRITE ||
             access->flags == CU_MEM_ACCESS_FLAGS_PROT_READ ||
             access->flags == CU_MEM_ACCESS_FLAGS_PROT_NONE)) {
            size_t done = 0;
            while (done < n) {
                CUdeviceptr addr = ptr + done;
                LocalAlias *a = alias_for(addr, 0);
                int visible = access->flags != CU_MEM_ACCESS_FLAGS_PROT_NONE;
                int ro = access->flags == CU_MEM_ACCESS_FLAGS_PROT_READ;
                if (a && a->span && a->span <= n - done) {
                    a->accessible = visible;
                    a->readonly = ro;
                    done += a->span;
                    continue;
                }
                size_t i = 0;
                while (i < count && blocks[i].ptr != addr) ++i;
                if (i == count || !blocks[i].direct || !blocks[i].span || blocks[i].span > n - done) {
                    hold_residency("unsupported cuMemSetAccess");
                    break;
                }
                blocks[i].valid = 0;
                blocks[i].accessible = visible;
                blocks[i].readonly = ro;
                done += blocks[i].span;
            }
            return vmm_leave(rc);
        }
        size_t i = 0;
        while (i < count && blocks[i].ptr != ptr) i++;
        if (i == count || !blocks[i].direct || blocks[i].span != n || !len || len > gpu_count) {
            hold_residency("unsupported cuMemSetAccess");
        } else for (size_t j = 0; j < len; ++j) {
            int id = access[j].location.id;
            unsigned flags = access[j].flags;
            if (access[j].location.type != prop.location.type || !allowed_device(id) ||
                (flags != CU_MEM_ACCESS_FLAGS_PROT_READWRITE && flags != CU_MEM_ACCESS_FLAGS_PROT_READ &&
                 flags != CU_MEM_ACCESS_FLAGS_PROT_NONE)) {
                hold_residency("unsupported cuMemSetAccess");
                break;
            }
            Block *b = blocks+i;
            b->valid = 0;
            if (id == b->device) {
                b->accessible = flags != CU_MEM_ACCESS_FLAGS_PROT_NONE;
                b->readonly = flags == CU_MEM_ACCESS_FLAGS_PROT_READ;
            } else {
                U64 bit = 1ull << id;
                b->peer_read &= ~bit;
                b->peer_write &= ~bit;
                if (flags == CU_MEM_ACCESS_FLAGS_PROT_READ) b->peer_read |= bit;
                if (flags == CU_MEM_ACCESS_FLAGS_PROT_READWRITE) b->peer_write |= bit;
            }
        }
    }
    return vmm_leave(rc);
}

static CUresult CUDAAPI track_MemRetainAllocationHandle(CUmemGenericAllocationHandle *h, void *ptr) {
    vmm_enter();
    CUresult rc = real_MemRetainAllocationHandle(h, ptr);
    if (rc == CUDA_SUCCESS) {
        CUdeviceptr addr = (CUdeviceptr)(uintptr_t)ptr;
        for (size_t i = 0; i < alias_count; ++i)
            if (addr >= aliases[i].ptr && addr - aliases[i].ptr < aliases[i].span) {
                addr = aliases[i].primary;
                break;
            }
        for (size_t i = 0; i < count; ++i) {
            Block *b = blocks + i;
            if (b->private_handle && b->ptr && addr >= b->ptr && addr - b->ptr < b->span) {
                /* Never overwrite a live reference with a different driver
                   handle. Pass the new one through and keep both resident. */
                if (b->handle_refs && b->physical != *h) {
                    hold_residency("distinct retained handle");
                    return vmm_leave(rc);
                }
                b->physical = *h;
                b->handle_refs++;
                b->released = 0;
                *h = b->handle;
                return vmm_leave(rc);
            }
        }
        hold_residency("retained allocation handle");
    }
    return vmm_leave(rc);
}

#ifdef NVSB_APP
static PFN_cuMemGetAllocationPropertiesFromHandle real_MemGetAllocationPropertiesFromHandle;
static PFN_cuMemExportToShareableHandle real_MemExportToShareableHandle;
static PFN_cuMemGetHandleForAddressRange real_MemGetHandleForAddressRange;

static CUresult CUDAAPI track_MemGetAllocationPropertiesFromHandle(
        CUmemAllocationProp *p, CUmemGenericAllocationHandle h) {
    vmm_enter();
    Block *b = by_handle(h);
    if (!b && private_id(h)) return vmm_leave(CUDA_ERROR_INVALID_HANDLE);
    return vmm_leave(real_MemGetAllocationPropertiesFromHandle(p, b && b->private_handle ? b->physical : h));
}

static CUresult CUDAAPI track_MemExportToShareableHandle(void *out, CUmemGenericAllocationHandle h,
                                                        CUmemAllocationHandleType type, U64 flags) {
    vmm_enter();
    Block *b = by_handle(h);
    if (!b && private_id(h)) return vmm_leave(CUDA_ERROR_INVALID_HANDLE);
    CUresult rc = real_MemExportToShareableHandle(out, b && b->private_handle ? b->physical : h, type, flags);
    if (rc == CUDA_SUCCESS) hold_residency("exported allocation");
    return vmm_leave(rc);
}

static CUresult CUDAAPI track_MemGetHandleForAddressRange(void *out, CUdeviceptr p,
                                                          size_t n, CUmemRangeHandleType type, U64 flags) {
    vmm_enter();
    CUresult rc = real_MemGetHandleForAddressRange(out, p, n, type, flags);
    if (rc == CUDA_SUCCESS) hold_residency("exported address range");
    return vmm_leave(rc);
}
#endif

static CUresult CUDAAPI track_MemUnmap(CUdeviceptr ptr, size_t n) {
    vmm_enter();
    CUresult rc = real_MemUnmap(ptr, n);
    if (rc == CUDA_SUCCESS) {
        /* llama.cpp may free the entire grown pool in one call. The caller
           retains ownership of its virtual reservation after unmapping. */
        size_t removed = 0;
        /* Retire covered aliases first so a range unmap can never promote
           a second address that was just removed by the same operation. */
        for (size_t i = 0; i < alias_count;) {
            LocalAlias a = aliases[i];
            if (a.ptr < ptr || a.ptr - ptr >= n) { ++i; continue; }
            if (a.span > n - (a.ptr - ptr)) {
                hold_residency("partial alias cuMemUnmap");
                break;
            }
            removed += a.span;
            aliases[i] = aliases[--alias_count];
        }
        for (size_t i = 0; i < host_count;) {
            HostMapping *h = &hosts[i];
            if (h->ptr < ptr || h->ptr - ptr >= n) { i++; continue; }
            if (h->span > n - (h->ptr - ptr)) {
                hold_residency("partial host cuMemUnmap");
                break;
            }
            removed += h->span;
            if (h->released) *h = hosts[--host_count];
            else { h->ptr = 0; i++; }
        }
        for (size_t i = 0; i < count;) {
            Block b = blocks[i];
            if (b.ptr < ptr || b.ptr - ptr >= n) { i++; continue; }
            if (!b.direct || b.span > n - (b.ptr - ptr)) {
                hold_residency("partial cuMemUnmap");
                break;
            }
            removed += b.span;
            if (promote_alias(&blocks[i])) { ++i; continue; }
            if (!b.released) {
                /* Unmap-before-release leaves the handle live. The gate blocks
                   parking until release or a complete, newly authorized map. */
                blocks[i].valid = 0;
                blocks[i].ptr = 0;
                blocks[i].accessible = 0;
                blocks[i].peer_read = blocks[i].peer_write = 0;
                i++;
                continue;
            }
            drop_snapshot(&b);
            device_charge[b.device] -= b.span;
            charge -= b.span;
            bytes -= b.request;
            blocks[i] = blocks[--count];
        }
        if (removed != n) hold_residency("untracked cuMemUnmap");
    }
    return vmm_leave(rc);
}
