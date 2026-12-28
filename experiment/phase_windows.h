/* Optional Windows timing adapter. The two workers share short-lived
 * hints only. No shared value is an address, handle or permission.
 * Single visible device and one context per process. No blocking lock
 * acquisition, driver-wide sync or calls into another process. */
#pragma once

typedef struct {
    volatile LONG64 seen, compute, priority, slow, copy, generation;
} PhasePulse;
typedef struct {
    PhasePulse side[2];
    volatile LONG64 uploading;
} PhaseChannel;

typedef struct {
    uintptr_t shape;
    CUstream stream;
    PhaseAverage alone, together;
} PhaseHistory;

static struct {
    LONG busy;
    CUcontext context;
    PhaseChannel *channel;
    PhasePulse *me, *other;
    uint64_t hz, side, last_upload, last_status;
    uint64_t generation, peer, marker_at, claim, last_sample, last_compute;
    uintptr_t marker_shape;
    CUstream marker_stream;
    int disabled, priority, marked, joined, peer_compute;
    WaitBudget budget;
    struct {
        CUstream stream;
        DWORD thread;
        unsigned samples;
    } lead;
    PhaseHistory graph[8];
    CUevent marker;
    HANDLE timer, mapping;
    AutoFile slot;
} ph;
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
    ph.mapping = channel;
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

static void phase_release_copy(void) {
    if (ph.claim) InterlockedCompareExchange64(&ph.channel->uploading, 0, ph.claim);
    ph.claim = 0;
}

static void phase_disable(void) {
#ifdef VRAMSHIFT_TRACE_PHASES
    fprintf(stderr,"PHASE disable: context=%d samples=%llu\n", !!ph.context, (unsigned long long)phase_samples);
#endif
    if (ph.me) {
        phase_release_copy();
        InterlockedExchange64(&ph.me->seen, 0);
        InterlockedExchange64(&ph.me->compute, 0);
        InterlockedExchange64(&ph.me->generation, 0);
    }
    ph.disabled = 1;
}

/* Only query our own event, in its original context. Completion is
 * sampled when the host next submits work. It is never a safe point. */
static int phase_completed(uint64_t now) {
    if (!ph.marked) return 1;
    CUresult rc = real_EventQuery(ph.marker);
    if (rc == CUDA_ERROR_NOT_READY) return 0;
    if (rc != CUDA_SUCCESS) { phase_disable(); return 0; }
    ++phase_samples;
    ph.marked = 0;
    if (ph.claim) phase_release_copy();
    else if (ph.marker_shape && phase_recent(now, ph.marker_at, PH_STALE)) {
        PhaseHistory *h = &ph.graph[(ph.marker_shape >> 4) % 8];
        if (h->shape != ph.marker_shape || h->stream != ph.marker_stream)
            *h = (PhaseHistory){ .shape = ph.marker_shape, .stream = ph.marker_stream };
        phase_sample(ph.joined ? &h->together : &h->alone, now - ph.marker_at);
        if (ph.joined && phase_interference(h->alone, h->together)) {
            InterlockedExchange64(&ph.me->slow, now);
            ++phase_matches;
        }
    }
    return 1;
}

static void phase_sleep(uint64_t us) {
    LARGE_INTEGER due = {.QuadPart = -(LONGLONG)(10 * us)};
    if (SetWaitableTimer(ph.timer, &due, 0, NULL, NULL, FALSE))
        WaitForSingleObject(ph.timer, (DWORD)(us / 1000 + 2));
}

/* Check completion, liveness and generation after every short slice.
 * Spending the entire planned amount first makes retries conservative.
 * No gate or allocator lock is held. Concurrent local calls pass through. */
static int phase_permitted(void);

static void phase_wait(uint64_t now, uint64_t token, uint64_t age) {
    uint64_t request = token ? PH_UPLOAD_WAIT : phase_mode == PH_PRESSURE ? 4000 : PH_SLICE;
    if (!ph.timer || phase_mode == PH_OBSERVE || !ph.peer ||
        window_lock(ph.slot, 1 - ph.side, 1, 0) != 0) return;
    uint64_t left = phase_mode == PH_PRESSURE ? phase_spend(&ph.budget, now, request, 0) :
        phase_bill(&ph.budget, now, request);
    if (!left) return;
    uint64_t start = now;
    do {
        uint64_t spent = now - start;
        if (spent >= left || ph.peer != phase_read(&ph.other->generation) ||
            !phase_permitted() || (spent && window_lock(ph.slot, 1 - ph.side, 1, 0) != 0)) break;
        if (token) {
            if (phase_read(&ph.channel->uploading) != token ||
                !phase_recent(now, token >> 1, PH_UPLOAD_WAIT)) break;
        } else if (!phase_recent(now, phase_read(&ph.other->compute), age)) break;
        uint64_t slice = token ? 160 : 750;
        phase_sleep(left - spent < slice ? left - spent : slice);
        uint64_t tick = phase_clock();
        if (tick <= now) break;
        now = tick;
    } while (1);
    if (now > start) {
        ++phase_yields;
        phase_delay_us += now - start;
        if (token) ++phase_offsets;
    }
}

static int phase_capture_free(CUstream stream) {
    CUstreamCaptureStatus s;
    return stream && !phase_capturing(stream, &s) && s == CU_STREAM_CAPTURE_STATUS_NONE;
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

/* A sampled launch with a clear stream prefix can go straight through.
 * NOT_READY includes running and dependency-blocked work. Never wait
 * unconditionally for a drain. A later host call may be its producer.
 * Only inspect the stream supplied by this call, including on retries. */
enum { PH_LEAD_SAMPLES = 7, PH_LEAD_WAIT = 2800, PH_LEAD_TICK = 170 };

static void phase_lookahead(CUstream stream, uint64_t now, int lower, int active) {
    DWORD thread = stream == CU_STREAM_PER_THREAD ? GetCurrentThreadId() : 0;
    if (ph.lead.stream != stream || ph.lead.thread != thread ||
        !phase_recent(now, ph.last_compute, PH_STALE) || active || !lower || ph.claim)
        ph.lead.samples = 0;
    ph.lead.stream = stream;
    ph.lead.thread = thread;
    if (!phase_probe(lower, active, !!ph.claim, ph.lead.samples >= PH_LEAD_SAMPLES) ||
        !ph.timer || window_lock(ph.slot, 1 - ph.side, 1, 0) != 0) return;
    uint64_t start = now, charged = 0;
    for (;;) {
        CUresult status = real_StreamQuery(stream);
        if (status != CUDA_ERROR_NOT_READY) {
            ph.lead.samples = 0;
            if (status == CUDA_SUCCESS) ++phase_clear;
            else phase_disable();
            break;
        }
        if (now == start) ++phase_pending;
        uint64_t spent = now - start > charged ? now - start : charged;
        if (spent >= PH_LEAD_WAIT || ph.peer != phase_read(&ph.other->generation) ||
            phase_recent(now, phase_read(&ph.other->seen), PH_STALE) ||
            !phase_lower(ph.priority, phase_read(&ph.other->priority), 0)) break;
        uint64_t left = PH_LEAD_WAIT - spent;
        uint64_t slice = phase_spend(&ph.budget, now,
                                     left < PH_LEAD_TICK ? left : PH_LEAD_TICK, 1);
        if (!slice) break;
        charged += slice;
        phase_sleep(slice);
        uint64_t tick = phase_clock();
        if (tick <= now) break;
        now = tick;
        if (window_lock(ph.slot, 1 - ph.side, 1, 0) != 0 || !phase_capture_free(stream)) break;
    }
    if (now > start) {
        ++phase_brakes;
        phase_brake_us += now - start;
    }
}

/* The return value is a local sampling ticket. It never bypasses the
 * worker admission check. Unsupported streams and reentry pass through. */
static int phase_before(enum PhaseOp op, CUstream stream, size_t bytes) {
    if (!phase_mode || !stream ||
        (op >= PH_UPLOAD && bytes < PH_MIN_BYTES) ||
        InterlockedCompareExchange(&ph.busy, 1, 0)) return 0;
    if (ph.disabled || !phase_permitted()) goto skip;
    uint64_t now = phase_clock();
    if (op == PH_KERNEL && phase_recent(now, ph.last_compute, 300) && !ph.claim) goto skip;
    CUcontext ctx = NULL;
    if (real_CtxGetCurrent(&ctx) || !ctx || !phase_capture_free(stream)) goto skip;
    if (!ph.context && !phase_connect(ctx)) { phase_disable(); goto skip; }
    if (ctx != ph.context) { phase_disable(); goto skip; }
    now = phase_clock();
    if (!now) goto skip;
    uint64_t peer = phase_read(&ph.other->generation);
    if (peer != ph.peer) {
        ph.peer = peer;
        ph.lead.samples = 0;
        ph.last_upload = 0;
        /* A new peer cannot inherit a contention estimate. A sample
         * which spans this transition belongs to neither population. */
        ph.marker_shape = 0;
        for (unsigned i = 0; i < 8; ++i) ph.graph[i].together = (PhaseAverage){0};
        InterlockedExchange64(&ph.me->slow, 0);
    }
    InterlockedExchange64(&ph.me->seen, now);
    int active = peer && phase_recent(now, phase_read(&ph.other->seen), PH_STALE);
    int complete = phase_completed(now);
    if (ph.disabled) goto skip;
    if (op < PH_UPLOAD) {
        uint64_t other = phase_read(&ph.other->priority);
        int lower = phase_lower(ph.priority, other, 0);
        if (phase_mode == PH_PRESSURE) {
            phase_lookahead(stream, now, peer && lower, active);
            if (ph.disabled) goto skip;
            now = phase_clock();
            if (!now || peer != phase_read(&ph.other->generation)) goto skip;
        }
        ph.last_compute = now;
        uint64_t age = phase_recent(now, phase_read(&ph.other->slow), PH_STALE) ?
            PH_QUIET : 35000;
        if (phase_mode == PH_PRESSURE) age = PH_STALE;
        int conflict = lower &&
            phase_recent(now, phase_read(&ph.other->compute), age);
        if (phase_pace(phase_mode != PH_ONCE, active, conflict, !ph.claim)) {
            ++phase_collisions;
            phase_wait(now, 0, age);
            now = phase_clock();
        }
        InterlockedExchange64(&ph.me->compute, now);
        ph.peer_compute = active && phase_recent(now, phase_read(&ph.other->compute), 35000);
        return 1;
    }
    /* A pair of simultaneous large uploads gets one initial head start.
     * One winner, even when both see an empty channel. */
    if (op == PH_UPLOAD && stream != CU_STREAM_LEGACY && peer && complete &&
        (!ph.last_upload || !phase_recent(now, ph.last_upload, PH_STALE))) {
        uint64_t tag = now * 2 + ph.side;
        uint64_t old = phase_read(&ph.channel->uploading);
        if (!phase_recent(now, old >> 1, PH_UPLOAD_WAIT)) {
            uint64_t current = InterlockedCompareExchange64(&ph.channel->uploading, tag, old);
            if (current == old) ph.claim = tag;
            old = current;
        }
        if (!ph.claim && old && (old & 1) != ph.side &&
            phase_lower(ph.priority, phase_read(&ph.other->priority), 1) &&
            (old >> 1) >= peer && phase_recent(now, old >> 1, PH_UPLOAD_WAIT)) {
            ++phase_collisions;
            phase_wait(now, old, 0);
        }
    }
    InterlockedExchange64(&ph.me->copy, now);
    if (op == PH_UPLOAD) ph.last_upload = now;
    return 1;
skip:
    InterlockedExchange(&ph.busy, 0);
    return 0;
}

static void phase_after(int ticket, enum PhaseOp op, CUstream stream,
                        uintptr_t shape, CUresult result) {
    if (!ticket) return;
    uint64_t now = phase_clock();
    if (phase_mode == PH_PRESSURE && op < PH_UPLOAD) {
        if (result != CUDA_SUCCESS) ph.lead.samples = 0;
        else if (ph.lead.samples < PH_LEAD_SAMPLES) ++ph.lead.samples;
    }
    if (result != CUDA_SUCCESS) phase_release_copy();
    /* Recording into the legacy stream would add a barrier across
       blocking streams. It may publish activity without inserting one. */
    else if (stream != CU_STREAM_LEGACY && !ph.marked && (ph.claim || (op == PH_GRAPH && shape) ||
             (op == PH_KERNEL && !phase_recent(now, ph.last_sample, 4000)))) {
        if (!phase_capture_free(stream)) phase_release_copy();
        else if ((!ph.marker && real_EventCreate(&ph.marker, CU_EVENT_DISABLE_TIMING)) ||
                 phase_record(ph.marker, stream)) phase_disable();
        else {
            ph.marked = 1;
            ph.last_sample = ph.marker_at = now;
            ph.marker_shape = op == PH_GRAPH ? shape : 0;
            ph.marker_stream = stream;
            ph.joined = ph.peer_compute;
        }
    }
    if (phase_driver() && !phase_recent(now, ph.last_status, 250000)) {
        ph.last_status = now;
#ifdef VRAMSHIFT_TRACE_PHASES
        fprintf(stderr,"PHASE %llu peer=%d seen=%d op=%d legacy=%d samples=%llu yields=%llu\n",
            (unsigned long long)(now/1000),!!ph.peer, phase_recent(now,phase_read(&ph.other->seen),PH_STALE),
            op,stream==CU_STREAM_LEGACY,(unsigned long long)phase_samples,(unsigned long long)phase_yields);
#endif
        show_state("active", 0);
    }
    InterlockedExchange(&ph.busy, 0);
}
