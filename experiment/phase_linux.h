/* Linux backend for the submission timing policy. The channel contains
 * only hints. An OFD lock lives for precisely the lifetime of its owner.
 * Losing it, changing context or losing an API disables optional delays. */
#pragma once
#include <sys/mman.h>
#include <sys/syscall.h>
typedef P CUstream, CUevent, CUcontext;
typedef int CUresult, CUstreamCaptureStatus, PhaseTimer;
typedef _Atomic int PhaseBusy;
typedef _Atomic uint64_t PhaseWord;
#define CU_STREAM_LEGACY ((P)1)
#define CU_STREAM_PER_THREAD ((P)2)
enum { CUDA_SUCCESS = 0, CUDA_ERROR_NOT_READY = 600, CU_EVENT_DISABLE_TIMING = 2,
       CU_STREAM_CAPTURE_STATUS_NONE = 0 };
#include "phase_state.h"
_Static_assert(__atomic_always_lock_free(sizeof(PhaseWord), 0), "shared timing words");

static uint64_t phase_read(PhaseWord *p) { return atomic_load(p); }
static void phase_store(PhaseWord *p, uint64_t v) { atomic_store(p, v); }
static uint64_t phase_cas(PhaseWord *p, uint64_t v, uint64_t old) {
    atomic_compare_exchange_strong(p, &old, v);
    return old;
}
static int phase_busy(void) { return atomic_exchange(&ph.busy, 1); }
static void phase_done(void) { atomic_store(&ph.busy, 0); }
static uint64_t phase_thread(void) { return (uint64_t)syscall(SYS_gettid); }
static uint64_t phase_clock(void) {
    struct timespec ts;
    if (clock_gettime(CLOCK_MONOTONIC, &ts)) return 0;
    return (uint64_t)ts.tv_sec * 1000000 + ts.tv_nsec / 1000;
}
static void phase_sleep(uint64_t us) {
    struct timespec wait = { .tv_nsec = (long)us * 1000 };
    nanosleep(&wait, NULL);
}

static int phase_live(void) {
    struct flock peer = { .l_type = F_WRLCK, .l_whence = SEEK_SET,
                          .l_start = 1 - ph.side, .l_len = 1 };
    return !fcntl(ph.slot, F_OFD_GETLK, &peer) && peer.l_type == F_WRLCK && peer.l_pid == -1;
}

/* enter_driver already holds either a reader or a counted call. Do not
 * touch admission during a transition or hold gate across CUDA or sleep. */
static int phase_permitted(void) {
    if (!automatic || child || depth != 1 || pthread_mutex_trylock(&gate)) return 0;
    int ok = !closed && !ended && !captures && !admission.capture_held &&
        (phase_driver() || (ready && !pinned && !requested && !admission.solo &&
            !FILE_OK(pressure_claim) && (admission.seat == 1 || admission.seat == 2)));
    pthread_mutex_unlock(&gate);
    return ok;
}

#define PH_QUERY(local, vendor, params, args) \
    static int local params { \
        int (*fn) params = api[I_##vendor].target; \
        return fn ? fn args : 801; \
    }
PH_QUERY(real_CtxGetCurrent, cuCtxGetCurrent, (P *ctx), (ctx))
PH_QUERY(phase_capturing, cuStreamIsCapturing, (P s, int *state), (s, state))
PH_QUERY(real_StreamQuery, cuStreamQuery, (P s), (s))
PH_QUERY(real_EventCreate, cuEventCreate, (P *ev, U flags), (ev, flags))
PH_QUERY(real_EventQuery, cuEventQuery, (P ev), (ev))
PH_QUERY(phase_record, cuEventRecord, (P ev, P s), (ev, s))
#undef PH_QUERY

static int phase_connect(CUcontext ctx) {
    int (*count)(int *) = api[I_cuDeviceGetCount].target;
    int (*device)(int *) = api[I_cuCtxGetDevice].target;
    int (*uuid)(P, U) = api[I_cuDeviceGetUuid_v2].target;
    int n = 0, dev = -1;
    unsigned char id[16];
    if (!uuid) uuid = api[I_cuDeviceGetUuid].target;
    if (!count || !device || !uuid || count(&n) || n != 1 || device(&dev) ||
        dev != 0 || uuid(id, dev) || !api[I_cuEventRecord].target ||
        !api[I_cuEventCreate].target || !api[I_cuEventQuery].target ||
        !api[I_cuStreamQuery].target) return 0;
    char name[64];
    int k = snprintf(name, sizeof name, "timing-v1-%u-", (unsigned)phase_mode);
    for (unsigned i = 0; i < sizeof id; ++i) k += sprintf(name+k, "%02x", id[i]);
    int fd = AUTO_OPEN(name);
    if (fd < 0) return 0;
    struct stat st;
    if (fstat(fd, &st) || !S_ISREG(st.st_mode) || st.st_uid != geteuid() ||
        st.st_nlink != 1 || (st.st_mode & 077) ||
        posix_fallocate(fd, 0, sizeof(PhaseChannel))) goto stop;
    for (ph.side = 0; ph.side < 2; ++ph.side)
        if (lock_extent(fd, ph.side, 1)) break;
    if (ph.side == 2) goto stop;
    void *base = mmap(NULL, sizeof(PhaseChannel), PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    if (base == MAP_FAILED) goto stop;
    ph.slot = fd;
    ph.channel = base;
    ph.me = &ph.channel->side[ph.side];
    ph.other = &ph.channel->side[1-ph.side];
    ph.context = ctx;
    ph.timer = 1;
    ph.priority = !strcmp(priority,"high") ? 3 : !strcmp(priority,"low") ? 1 : 2;
    ph.generation = phase_clock();
    phase_store(&ph.me->generation, 0);
    phase_store(&ph.me->seen, 0);
    phase_store(&ph.me->compute, 0);
    phase_store(&ph.me->slow, 0);
    phase_store(&ph.me->copy, 0);
    phase_store(&ph.me->priority, ph.priority);
    phase_store(&ph.me->generation, ph.generation);
    return 1;
stop:
    close(fd);
    return 0;
}

#include "phase_engine.h"

/* CUlaunchConfig prefix on x86_64: grid[3], block[3], shared bytes,
 * padding, stream. The original config is always forwarded unchanged. */
static P launch_stream(P cfg) {
    P stream = NULL;
    if (cfg) memcpy(&stream, (const char *)cfg + 32, sizeof stream);
    return stream;
}
