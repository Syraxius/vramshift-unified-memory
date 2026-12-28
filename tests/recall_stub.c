/* Real Linux dispatch and OFD membership, deterministic CUDA observations. */
#define VRAMSHIFT_LIVE
#include "../experiment/auto_linux.c"
#include <assert.h>

static const W base = 0x400000000ull, span = 512ull << 20;
static W buffer_id = 42, address_offset, expected_offset;
static P ctx = (P)5, work = (P)7;
static int concurrent = 1, captured, prefetch_error, calls_sent, hints, upload_error;
static size_t capacity = 8ull << 30;
static PhaseChannel pulses;
static int current(P *p) { *p = ctx; return 0; }
static int total(size_t *out, U dev) { assert(!dev); *out = capacity; return 0; }
static int attribute(int *out, U key, U dev) {
    assert(key == 89 && !dev);
    *out = concurrent;
    return 0;
}
static int attributes(U count, P names, P outputs, W addr) {
    U *keys = names;
    P *result = outputs;
    assert(count == 3 && keys[0] == 1 && keys[1] == 7 && keys[2] == 8);
    assert(addr == base || addr == base+span);
    *(P *)result[0] = ctx;
    *(W *)result[1] = buffer_id + (addr != base);
    *(int *)result[2] = 1;
    return 0;
}
static int allocate(P out, W n, U flags) {
    assert(n == span);
    if (!flags) return 2;
    *(W *)out = base + address_offset;
    return 0;
}
static int upload(W dst, P src, W bytes, P stream) {
    assert(dst >= base && src && bytes && stream == work);
    return upload_error;
}
static int reset(U dev) {
    assert(dev == 0 && recall.disabled && !recall.ranges[0].base);
    return 0;
}
static int release(W addr) {
    assert(addr == base && !recall.ranges[0].base);
    return 0;
}
static int capture(P s, int *out) { assert(s); *out = captured; return 0; }
static int record(P e, P s) { assert(e && s); return 0; }
static int complete(P e) { assert(e); return 0; }
static int launch(P graph, P stream) {
    assert(graph == (P)47 && (stream == work || !stream));
    ++calls_sent;
    return 37; /* an optional hint must never replace the application's result */
}
static int prefetch(W p, W n, U dev, P s) {
    assert(p == base+expected_offset && n == span && !dev && s == work && depth == 1);
    assert(!pthread_mutex_trylock(&gate)); /* scheduler remains accessible */
    pthread_mutex_unlock(&gate);
    assert(pthread_mutex_trylock(&recall.lock) == EBUSY);
    ++hints;
    return prefetch_error;
}
static int application_prefetch(W p, W n, U dev, P s) {
    assert(p == base && n == span && !dev && s == work && recall.disabled);
    return 35;
}
static void submit(P stream) {
    int before = calls_sent;
    uint64_t now = phase_clock();
    ph.last_compute = now - RECALL_IDLE;
    phase_store(&ph.other->seen, now);
    phase_store(&ph.other->compute, now);
    assert(cuGraphLaunch((P)47,stream) == 37 && calls_sent == before+1);
}
static void fill(void) {
    W address = 0;
    assert(!cuMemAllocManaged(&address,span,1) && address == base);
    assert(!cuMemcpyHtoDAsync_v2(base,(P)5,span,work));
}
int main(void) {
    directory_fd = open(".",O_DIRECTORY|O_RDONLY|O_CLOEXEC);
    assert(directory_fd >= 0);
    pthread_once(&linked,link_driver);
    api[I_cuCtxGetCurrent].target = current;
    api[I_cuDeviceGetAttribute].target = attribute;
    api[I_cuDeviceTotalMem_v2].target = total;
    api[I_cuPointerGetAttributes].target = attributes;
    api[I_cuMemAllocManaged].target = allocate;
    api[I_cuMemcpyHtoDAsync_v2].target = upload;
    api[I_cuDevicePrimaryCtxReset_v2].target = reset;
    api[I_cuMemFree_v2].target = release;
    api[I_cuStreamIsCapturing].target = capture;
    api[I_cuGraphLaunch].target = launch;
    api[I_cuMemPrefetchAsync].target = prefetch;
    api[I_cuEventRecord].target = record;
    api[I_cuEventQuery].target = complete;
    automatic = 1;
    phase_mode = PH_PRESSURE;
    ph.context = ctx;
    ph.channel = &pulses;
    ph.me = &pulses.side[0];
    ph.other = &pulses.side[1];
    ph.marker = (P)2;
    ph.priority = 3;
    phase_store(&ph.other->priority, 2);
    phase_store(&ph.other->generation, 1);
    ph.slot = AUTO_OPEN("recall-timing");
    int peer = AUTO_OPEN("recall-timing");
    assert(peer >= 0 && lock_extent(peer,1,1) && phase_live());
    fill();
    submit(work);
    assert(!hints && !recall.ranges[0].base);
    recall_enabled = 1;
    W address = 0;
    assert(cuMemAllocManaged(&address,span,0) == 2 && !recall.ranges[0].base);
    assert(!cuMemAllocManaged(&address,span,2) && !recall.ranges[0].base);
    assert(!cuMemAllocManaged(&address,span,1));
    upload_error = 7;
    assert(cuMemcpyHtoDAsync_v2(base,(P)5,span,work) == 7);
    upload_error = 0;
    for (int i=0; i<12; ++i) assert(!cuMemcpyHtoDAsync_v2(base,(P)5,span/4,work));
    submit(work);
    assert(!hints && recall.ranges[0].upload.covered == span/4);
    assert(!cuMemcpyHtoDAsync_v2(base+span/4,(P)5,span/4,work));
    captured = 1; submit(work); captured = 0;
    concurrent = 0; submit(work); concurrent = 1;
    capacity = 2*span-1; submit(work); capacity++;
    phase_store(&ph.other->priority, 3); submit(work);
    phase_store(&ph.other->priority, 2);
    submit(NULL);
    assert(!hints);
    submit(work);
    assert(hints == 1 && recall_calls == 1 && recall_bytes == span);
    assert(cuGraphLaunch((P)47,work) == 37 && hints == 1);
    ++buffer_id; /* missed free and ABA reuse, same address */
    submit(work);
    assert(hints == 1 && !recall.ranges[0].base && recall_skips == 1);
    fill();
    assert(!cuMemFree_v2(base));
    submit(work);
    assert(hints == 1);
    fill();
    prefetch_error = 801;
    submit(work);
    submit(work);
    assert(hints == 2 && recall.disabled && recall_calls == 1 && recall_skips == 2);
    recall.disabled = 0;
    assert(!cuDevicePrimaryCtxReset_v2(0));
    assert(recall.disabled && !recall.ranges[0].base);

    /* The later allocation has more evidence. Only one hint is issued,
       even with both regions eligible and a second stream submission. */
    recall.disabled = 0;
    prefetch_error = 0;
    assert(!cuMemAllocManaged(&address,span,1));
    assert(!cuMemcpyHtoDAsync_v2(base,(P)5,span/2,work));
    address_offset = expected_offset = span;
    assert(!cuMemAllocManaged(&address,span,1));
    assert(!cuMemcpyHtoDAsync_v2(address,(P)5,span,work));
    assert(!pthread_mutex_lock(&recall.lock));
    submit(work);
    assert(!pthread_mutex_unlock(&recall.lock));
    assert(hints == 2);
    submit(work);
    assert(cuGraphLaunch((P)47,work) == 37 && hints == 3);
    close(peer);
    submit(work);
    assert(hints == 3); /* stale timestamps cannot revive a departed peer */
    api[I_cuMemPrefetchAsync].target = application_prefetch;
    assert(cuMemPrefetchAsync(base,span,0,work) == 35);
    assert(recall.disabled && !recall.ranges[0].base && !recall.ranges[1].base);
    close(ph.slot);
    return 0;
}
