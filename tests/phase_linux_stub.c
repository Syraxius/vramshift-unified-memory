/* Exercise the real Linux submission boundary with a private directory,
 * independent OFD locks and a stand-in vendor dispatch table. */
#define VRAMSHIFT_LIVE
#include "../experiment/auto_linux.c"
#include <assert.h>
#include <sys/wait.h>

static int captured, records, sent, devices = 1, info_status;
static P current = (P)123, recorded, sent_stream;
static size_t free_reading, total_reading;
static int count_devices(int *n) { *n = devices; return 0; }
static int device_zero(int *dev) { *dev = 0; return 0; }
static int fake_id(P bytes, U dev) { assert(!dev); memset(bytes,0,16); return 0; }
static int get_ctx(P *ctx) { *ctx = current; return 0; }
static int capture_status(P s, int *status) { assert(s); *status = captured; return 0; }
static int query(P event) { assert(event); return 0; }
static int create(P *event, U flags) { assert(flags == 2); *event = (P)99; return 0; }
static int record(P event, P s) {
    assert(event == (P)99 && s && s != CU_STREAM_LEGACY);
    recorded = s;
    ++records;
    return 0;
}
static int launch(P graph, P stream) {
    assert(graph == (P)42 && depth == 1);
    ++sent;
    sent_stream = stream;
    return 0;
}
static int snapshot(P a, P t) {
    assert(calls && !pthread_mutex_trylock(&gate));
    pthread_mutex_unlock(&gate);
    *(size_t *)a = free_reading;
    *(size_t *)t = total_reading;
    return info_status;
}
static int managed(P dst, W n, U flags) {
    assert(dst && n);
    return flags == 1 ? 0 : 2;
}
static void reserve_test(void) {
    const uint64_t total = (uint64_t)8 << 30, first = (uint64_t)3 << 30;
    const uint64_t room = total - first - auto_margin;
    PairLocks owner = EMPTY_PAIR;
    assert(!elastic_reservation());
    assert(reserve_pair(&owner, 1, total, first));
    assert(elastic_reservation() == room);
    PairLocks other = EMPTY_PAIR;
    assert(!reserve_pair(&other, 2, total, room));
    close_pair(&other);
    admission.seat = 2;
    admission.elastic = room;
    api[I_cuMemGetInfo_v2].target = snapshot;
    total_reading = total;
    free_reading = auto_margin + auto_scratch_quantum;
    ready = 1;
    pthread_mutex_lock(&gate);
    assert(!elastic_charge(0) && !elastic_charge(UINT64_MAX));
    assert(!elastic_charge(auto_scratch_quantum + 1));
    info_status = 801;
    assert(!elastic_charge(1));
    info_status = 0;
    --total_reading;
    assert(!elastic_charge(1));
    ++total_reading;
    captures = 1;
    assert(!elastic_charge(1));
    captures = 0;
    assert(!calls && admission.elastic == room);
    assert(elastic_charge(1));
    assert(!calls && admission.elastic == room - auto_scratch_quantum);
    free_reading = total;
    assert(!elastic_charge(room));
    assert(elastic_charge(admission.elastic) && !admission.elastic);
    assert(!elastic_charge(1));
    pthread_mutex_unlock(&gate);
    close_pair(&budget_locks);
    close_pair(&owner);
    assert(!elastic_reservation());
    admission = (AutoAdmission){0};
}
int main(void) {
    directory_fd = open(".", O_DIRECTORY | O_RDONLY | O_CLOEXEC);
    assert(directory_fd >= 0);
    pthread_once(&linked, link_driver);
    reserve_test();
    api[I_cuDeviceGetCount].target = count_devices;
    api[I_cuCtxGetDevice].target = device_zero;
    api[I_cuDeviceGetUuid_v2].target = fake_id;
    api[I_cuCtxGetCurrent].target = get_ctx;
    api[I_cuStreamIsCapturing].target = capture_status;
    api[I_cuStreamQuery].target = query;
    api[I_cuEventQuery].target = query;
    api[I_cuEventCreate].target = create;
    api[I_cuEventRecord].target = record;
    api[I_cuGraphLaunch].target = api[I_cuGraphLaunch_ptsz].target = launch;
    automatic = 1;
    phase_mode = PH_PRESSURE;
    devices = 2;
    assert(!phase_connect(current));
    devices = 1;
    captured = 1;
    assert(!cuGraphLaunch((P)42,(P)6) && !ph.channel && sent == 1);
    captured = 0;
    assert(!cuGraphLaunch((P)42,NULL) && !sent_stream && !records && ph.channel);
    assert(!cuGraphLaunch_ptsz((P)42,NULL) && !sent_stream && recorded == CU_STREAM_PER_THREAD);
    assert(!cuGraphLaunch((P)42,(P)9) && sent_stream == (P)9 && recorded == (P)9);
    assert(phase_samples == 1 && !phase_live());
    struct { unsigned dims[7]; P stream; } config = {{0},(P)88};
    assert(launch_stream(&config) == config.stream && !launch_stream(NULL));
    int peer = AUTO_OPEN("timing-v1-5-00000000000000000000000000000000");
    assert(peer >= 0 && lock_extent(peer, 1, 1) && phase_live());
    int third = AUTO_OPEN("timing-v1-5-00000000000000000000000000000000");
    assert(third >= 0 && !lock_extent(third, 0, 1) && !lock_extent(third, 1, 1));
    close(third);
    phase_store(&ph.other->generation, 1);
    phase_store(&ph.other->priority, 3);
    phase_store(&ph.other->compute, phase_clock());
    phase_store(&ph.other->seen, phase_clock());
    close(peer);
    assert(!phase_live());
    assert(!cuGraphLaunch((P)42,(P)9) && !phase_yields);
    phase_mode = PH_MANAGED;
    depth = 1;
    assert(!phase_permitted());
    admission.seat = 1;
    assert(phase_permitted());
    requested = 1;
    assert(!phase_permitted());
    requested = depth = 0;
    pid_t pid = fork();
    assert(pid >= 0);
    if (!pid) {
        after_fork();
        assert(fcntl(ph.slot, F_GETFD) == -1 && errno == EBADF);
        _exit(0);
    }
    int status;
    assert(waitpid(pid, &status, 0) == pid && status == 0);
    assert(fcntl(ph.slot, F_GETFD) >= 0);
    current = (P)200;
    assert(!cuGraphLaunch((P)42,(P)9) && ph.disabled);
    assert(!phase_read(&ph.me->generation) && sent == 6 && !depth);
    admission = (AutoAdmission){0};
    phase_mode = PH_PRESSURE;
    api[I_cuMemAllocManaged].target = managed;
    P ptr = NULL;
    assert(cuMemAllocManaged(&ptr,64,0) == 2 && !managed_allocations);
    assert(!cuMemAllocManaged(&ptr,64,1) && managed_allocations == 1);
    return 0;
}
