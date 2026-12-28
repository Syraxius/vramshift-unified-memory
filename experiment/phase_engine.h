/* One timing algorithm. The platform implements membership, clocks,
 * CUDA queries and local admission. No timing hint grants a lease. */
#pragma once
static void phase_release_copy(void) {
    if (ph.claim) phase_cas(&ph.channel->uploading, 0, ph.claim);
    ph.claim = 0;
}

static void phase_disable(void) {
#ifdef VRAMSHIFT_TRACE_PHASES
    fprintf(stderr,"PHASE disable: context=%d samples=%llu\n", !!ph.context, (unsigned long long)phase_samples);
#endif
    if (ph.me) {
        phase_release_copy();
        phase_store(&ph.me->seen, 0);
        phase_store(&ph.me->compute, 0);
        phase_store(&ph.me->generation, 0);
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
            phase_store(&ph.me->slow, now);
            ++phase_matches;
        }
    }
    return 1;
}

/* Check completion, liveness and generation after every short slice.
 * Spending the entire planned amount first makes retries conservative.
 * No gate or allocator lock is held. Concurrent local calls pass through. */

static void phase_wait(uint64_t now, uint64_t token, uint64_t age) {
    uint64_t request = token ? PH_UPLOAD_WAIT : phase_pressure() ? 4000 : PH_SLICE;
    if (!ph.timer || phase_mode == PH_OBSERVE || !ph.peer ||
        !phase_live()) return;
    uint64_t left = phase_pressure() ? phase_spend(&ph.budget, now, request, 0) :
        phase_bill(&ph.budget, now, request);
    if (!left) return;
    uint64_t start = now;
    do {
        uint64_t spent = now - start;
        if (spent >= left || ph.peer != phase_read(&ph.other->generation) ||
            !phase_permitted() || (spent && !phase_live())) break;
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

/* A sampled launch with a clear stream prefix can go straight through.
 * NOT_READY includes running and dependency-blocked work. Never wait
 * unconditionally for a drain. A later host call may be its producer.
 * Only inspect the stream supplied by this call, including on retries. */
enum { PH_LEAD_SAMPLES = 7, PH_LEAD_WAIT = 2800, PH_LEAD_TICK = 170 };

static void phase_lookahead(CUstream stream, uint64_t now, int lower, int active) {
    uint64_t thread = stream == CU_STREAM_PER_THREAD ? phase_thread() : 0;
    if (ph.lead.stream != stream || ph.lead.thread != thread ||
        !phase_recent(now, ph.last_compute, PH_STALE) || active || !lower || ph.claim)
        ph.lead.samples = 0;
    ph.lead.stream = stream;
    ph.lead.thread = thread;
    if (!phase_probe(lower, active, !!ph.claim, ph.lead.samples >= PH_LEAD_SAMPLES) ||
        !ph.timer || !phase_live()) return;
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
        if (!phase_live() || !phase_permitted() || !phase_capture_free(stream)) break;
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
        phase_busy()) return 0;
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
        phase_store(&ph.me->slow, 0);
    }
    phase_store(&ph.me->seen, now);
    int active = peer && phase_recent(now, phase_read(&ph.other->seen), PH_STALE);
    int complete = phase_completed(now);
    if (ph.disabled) goto skip;
    if (op < PH_UPLOAD) {
        uint64_t other = phase_read(&ph.other->priority);
        int lower = phase_lower(ph.priority, other, 0);
        if (phase_pressure()) {
            phase_lookahead(stream, now, peer && lower, active);
            if (ph.disabled) goto skip;
            now = phase_clock();
            if (!now || peer != phase_read(&ph.other->generation)) goto skip;
        }
        ph.previous_compute = ph.last_compute;
        ph.last_compute = now;
        uint64_t age = phase_recent(now, phase_read(&ph.other->slow), PH_STALE) ?
            PH_QUIET : 35000;
        if (phase_pressure()) age = PH_STALE;
        int conflict = lower &&
            phase_recent(now, phase_read(&ph.other->compute), age);
        if (phase_pace(phase_mode != PH_ONCE, active, conflict, !ph.claim)) {
            ++phase_collisions;
            phase_wait(now, 0, age);
            now = phase_clock();
        }
        phase_store(&ph.me->compute, now);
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
            uint64_t current = phase_cas(&ph.channel->uploading, tag, old);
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
    phase_store(&ph.me->copy, now);
    if (op == PH_UPLOAD) ph.last_upload = now;
    return 1;
skip:
    phase_done();
    return 0;
}

static void phase_after(int ticket, enum PhaseOp op, CUstream stream,
                        uintptr_t shape, CUresult result) {
    if (!ticket) return;
    uint64_t now = phase_clock();
    if (phase_pressure() && op < PH_UPLOAD) {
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
    phase_done();
}
