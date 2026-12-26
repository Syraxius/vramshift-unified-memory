/* Physical admission for new private allocations. A virtual address is
 * never published unless every part has a real backing and GPU access.
 * Host NUMA support is probed by the driver, not assumed from the OS. */
#pragma once
static size_t pressure_anchor, pressure_peak;

static size_t pressure_room(void) {
    MEMORYSTATUSEX m = { .dwLength = sizeof m };
    return GlobalMemoryStatusEx(&m)
        ? pressure_credit(CAP, ram_mapped, m.ullAvailPhys, m.ullAvailPageFile) : 0;
}

static int pressure_eligible(int sync) {
    return automatic && sync && gpu_count == 1 && !remote_mode && !compact_pages &&
        !captures && !incompatible && !peers[0];
}

static int pressure_host_fits(size_t n) {
    size_t unit = 0;
    return n && n <= pressure_room() &&
        real_MemGetAllocationGranularity(&unit, &host_prop,
            CU_MEM_ALLOC_GRANULARITY_MINIMUM) == CUDA_SUCCESS && unit && !(n % unit);
}

static void pressure_forget(Block *b) {
    if (!b->in_ram) return;
    if (ram_mapped < b->span) fault("host-charge", -1);
    ram_mapped -= b->span;
    if (!ram_mapped) pressure_anchor = pressure_peak = 0;
    b->in_ram = 0;
}

static CUresult pressure_map_host(Block *b) {
    if (!pressure_eligible(b->movable) || !pressure_host_fits(b->span))
        return CUDA_ERROR_OUT_OF_MEMORY;
    CUmemGenericAllocationHandle h;
    if (real_MemCreate(&h, b->span, &host_prop, 0) != CUDA_SUCCESS)
        return CUDA_ERROR_OUT_OF_MEMORY;
    int ok = remote_alias(b->ptr, b->span, h, prop.location);
    CUDA(real_MemRelease(h));
    if (!ok) return CUDA_ERROR_OUT_OF_MEMORY;
    b->in_ram = 1;
    ram_mapped += b->span;
    return CUDA_SUCCESS;
}

static CUresult map_private(Block *b, int sync, size_t pending) {
    b->movable = pressure_eligible(sync) && !b->page && !b->peer_write &&
        !b->peer_read && b->device == 0 && !b->direct;
    if (!b->movable) return map_block(b);
    size_t left = pressure_left(CAP, pressure_left(charge + pending, ram_mapped));
    if (b->span > left) return pressure_map_host(b);
    /* Avoid querying the driver for every small buffer. For a large
       request, prefer a real host mapping over known physical pressure.
       CUDA can still satisfy it natively if host mapping is unavailable. */
    if (b->span >= (32u << 20)) {
        size_t free_now, total;
        if (real_MemGetInfo(&free_now, &total) == CUDA_SUCCESS && free_now <= total &&
            b->span > free_now && pressure_map_host(b) == CUDA_SUCCESS) return CUDA_SUCCESS;
    }
    CUresult rc = map_block(b);
    if (rc == CUDA_ERROR_OUT_OF_MEMORY) rc = pressure_map_host(b);
    return rc;
}
