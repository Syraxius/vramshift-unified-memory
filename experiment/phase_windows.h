/* Optional Windows timing adapter. The two workers share short-lived
 * hints only. No shared value is an address, handle or permission.
 * Single visible device and one context per process. No blocking lock
 * acquisition, driver-wide sync or calls into another process. */
#pragma once

typedef volatile LONG64 PhaseWord;
typedef LONG PhaseBusy;
typedef HANDLE PhaseTimer;
#include "phase_state.h"

static HANDLE phase_mapping;
static uint64_t phase_cas(PhaseWord *p, uint64_t v, uint64_t old) {
    return (uint64_t)InterlockedCompareExchange64(p, (LONG64)v, (LONG64)old);
}
static void phase_store(PhaseWord *p, uint64_t v) { InterlockedExchange64(p, (LONG64)v); }
static int phase_busy(void) { return InterlockedCompareExchange(&ph.busy, 1, 0); }
static void phase_done(void) { InterlockedExchange(&ph.busy, 0); }
static uint64_t phase_thread(void) { return GetCurrentThreadId(); }
static int phase_live(void) { return window_lock(ph.slot, 1 - ph.side, 1, 0) == 0; }
static PFN_cuEventRecord phase_record;
static PFN_cuStreamIsCapturing phase_capturing;

static uint64_t phase_clock(void) {
    LARGE_INTEGER t;
    if (!ph.hz || !QueryPerformanceCounter(&t) || t.QuadPart <= 0) return 0;
    uint64_t v = (uint64_t)t.QuadPart;
    return v / ph.hz * 1000000 + v % ph.hz * 1000000 / ph.hz;
}

static uint64_t phase_read(volatile LONG64 *p) {
    return (uint64_t)InterlockedCompareExchange64(p, 0, 0);
}

/* The file pins a slot until process exit. The pagefile-backed object
 * is local to this Windows session, profile and device, and disappears
 * on last close. Untrusted or stale observations can only shorten or
 * request a small delay, never affect a resource grant. */
static int phase_connect(CUcontext ctx) {
    int devices = 0;
    CUdevice device;
    CUuuid uuid;
    LARGE_INTEGER hz;
    PFN_cuDeviceGetCount get = (PFN_cuDeviceGetCount)(void *)
        GetProcAddress(GetModuleHandleW(L"nvcuda.dll"), "cuDeviceGetCount");
    if (!get || get(&devices) || devices != 1 || real_CtxGetDevice(&device) ||
        real_DeviceGetUuid(&uuid, device) || !QueryPerformanceFrequency(&hz) ||
        hz.QuadPart <= 0 || hz.QuadPart > 1000000000) return 0;
    ph.hz = hz.QuadPart;
    uint64_t key = 5381;
    for (const wchar_t *p = directory; *p; p++) key = key * 33 + *p;
    for (unsigned i = 0; i < sizeof uuid.bytes; ++i) key = key * 33 + (unsigned char)uuid.bytes[i];
    wchar_t name[96];
    swprintf(name, 96, L"Local\\VRAMShift-Phases-v1-%llu-%u", (unsigned long long)key, (unsigned)phase_mode);
    ph.slot = AUTO_OPEN("phase-owners");
    if (!FILE_OK(ph.slot)) return 0;
    for (ph.side = 0; ph.side < 2; ++ph.side)
        if (window_lock(ph.slot, ph.side, 1, 1) == 1) break;
    if (ph.side == 2) goto stop;
    HANDLE channel = CreateFileMappingW(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE, 0,
                                        sizeof(PhaseChannel), name);
    if (!channel) goto stop;
    ph.channel = MapViewOfFile(channel, FILE_MAP_WRITE, 0, 0, sizeof(PhaseChannel));
    if (!ph.channel) { CloseHandle(channel); goto stop; }
    phase_mapping = channel;
    ph.me = &ph.channel->side[ph.side];
    ph.other = &ph.channel->side[1-ph.side];
    ph.context = ctx;
    ph.priority = !strcmp(priority,"high") ? 3 : !strcmp(priority,"low") ? 1 : 2;
    ph.generation = phase_clock();
    InterlockedExchange64(&ph.me->seen, 0);
    InterlockedExchange64(&ph.me->compute, 0);
    InterlockedExchange64(&ph.me->slow, 0);
    InterlockedExchange64(&ph.me->copy, 0);
    InterlockedExchange64(&ph.me->priority, ph.priority);
    InterlockedExchange64(&ph.me->generation, ph.generation);
#ifdef VRAMSHIFT_TRACE_PHASES
    fprintf(stderr,"PHASE connected %u side %u\n", ph.priority, (unsigned)ph.side);
#endif
    /* No system-wide change to clock granularity. */
    ph.timer = CreateWaitableTimerExW(NULL, NULL, 2, TIMER_ALL_ACCESS);
    return 1;
stop:
    window_close(&ph.slot);
    return 0;
}

static void phase_sleep(uint64_t us) {
    LARGE_INTEGER due = {.QuadPart = -(LONGLONG)(10 * us)};
    if (SetWaitableTimer(ph.timer, &due, 0, NULL, NULL, FALSE))
        WaitForSingleObject(ph.timer, (DWORD)(us / 1000 + 2));
}

static int phase_permitted(void) {
    if (phase_driver()) return 1;
    if (!TryAcquireSRWLockShared(&gate)) return 0;
    int ok = running && !probing && !incompatible && !captures && calls == 1 &&
        !admission.capture_held && !admission.solo && !FILE_OK(pressure_claim) &&
        (admission.seat == 1 || admission.seat == 2);
    ReleaseSRWLockShared(&gate);
    return ok;
}

#include "phase_engine.h"
