/* Opt-in admission for ordinary Linux CUDA applications. */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <sys/file.h>
#include <sys/stat.h>
#include <unistd.h>
#include "auto_native.h"

#ifdef VRAMSHIFT_LIVE
#include "linux_gate.h"
#include "warm_linux.h"

#include "checkpoint_linux.h"

static int supported(void) {
    int cards = 0;
    int (*count)(int *) = api[I_cuDeviceGetCount].target;
    int (*mem)(size_t *, int) = api[I_cuDeviceTotalMem_v2].target;
    size_t total = 0;
    return count && mem && !count(&cards) && cards == 1 && !mem(&total, 0) && total &&
        api[I_cuCheckpointProcessLock].target && api[I_cuCheckpointProcessCheckpoint].target &&
        api[I_cuCheckpointProcessRestore].target && api[I_cuCheckpointProcessUnlock].target &&
        observe_checkpoint() == CP_RUNNING;
}

static int memory_available(void) {
    int (*mem)(size_t *, int) = api[I_cuDeviceTotalMem_v2].target;
    size_t total = 0, kib = 0;
    if (!mem || mem(&total, 0) || !total) return 0;
    FILE *f = fopen("/proc/meminfo", "re");
    if (!f) return 0;
    char buf[256];
    while (fgets(buf, sizeof buf, f))
        if (sscanf(buf, "MemAvailable: %zu kB", &kib) == 1) break;
    fclose(f);
    return kib > total / 1024 + (2u << 20);
}

static int waiting(void) {
    return ordinary_waiter() || joining();
}

static void reopen(int preserve_idle) {
    pthread_mutex_lock(&gate);
    if (!preserve_idle) activity = now_ms();
    closed = requested = 0;
    open_readers();
    pthread_cond_broadcast(&changed);
    pthread_mutex_unlock(&gate);
}

/* Only CP_RELEASE can reach here. Return only with a fresh lease. */
static int exchange_lease(WarmSample candidate) {
    signal_interest(&candidate);
    while (!end_turn()) {
        publish_state("saving", 0, "unlock");
        usleep(250000);
    }
    admission.warm = candidate;
    uint64_t parked_at = now_ms();
    show_state("parked", 0);
    pthread_mutex_lock(&gate);
    while (!pending) pthread_cond_wait(&changed, &gate);
    pthread_mutex_unlock(&gate);
    show_state("waiting", 0);
    uint64_t elapsed = now_ms() - parked_at;
    int rested = elapsed >= auto_quiet_ms;
    if (elapsed < 30) usleep((30 - elapsed) * 1000);
    while (!take_turn()) {
        publish_state("waiting", 0, pending_unlock ? "unlock" : "acquire");
        usleep(250000);
    }
    show_state("restoring", 0);
    return rested;
}

static int await_running(void) {
    for (;;) {
        CheckpointAction step = recover_checkpoint();
        if (step == CP_ADMIT) return 1;
        if (step == CP_FINISH) {
            pthread_mutex_lock(&gate);
            ended = 1;
            pthread_cond_broadcast(&changed);
            pthread_mutex_unlock(&gate);
            return 0;
        }
        if (step == CP_RESTORE) room_for_growth();
        show_state("retrying", 0);
        usleep(250000);
    }
}

static void validate_offer(WarmSample candidate, int active) {
    /* The same confirmed lock/drain and verified unlock as a
       checkpoint, with all mappings still resident. NVML may
       only run after returning to RUNNING. */
    WarmSample checked = candidate;
    sample_linux(&checked);
    if (!checked.proven || checked.total != candidate.total ||
        checked.peak != candidate.peak || (active && !still_requested()) ||
        !share_here(&candidate))
        decline_offer();
}

static int choose_checkpoint(int active, uint64_t start, WarmSample *out, int *invite) {
    /* NVML must run before the lock, but a busy driver can retry
       several times on one lease. Commit just the released sample. */
    WarmSample candidate = {0};
    if (active) {
        /* We hold both slots. No checkpoint or release is permitted
           by this path. Check for allocation growth under the fence,
           then let traffic resume between the two observations. */
        admission.initial_idle = (IdleProbe){ .tried = 1 };
        candidate = active_prior(&admission.active_probe);
        sample_linux(&candidate);
        unsigned result = active_step(&admission.active_probe, candidate, still_requested(), now_ms());
        if (result != VALIDATE_ACTIVE) {
            if (result == REFUSE_ACTIVE) decline_offer();
            reopen(1);
            return 0;
        }
    } else if (may_sample()) {
        /* A fast reader could have entered between the activity poll
           and its fence. Check the final touch after every stripe has
           drained. Slow calls update activity under the gate. */
        int initial = first_writer() && !reader_activity();
        candidate = idle_prior(&admission.initial_idle, admission.warm, initial, activity, now_ms());
        sample_linux(&candidate);
        int quiet = now_ms() - activity >= auto_idle_ms[1];
        if (!admission.initial_idle.tried && now_ms()-start+auto_quiet_ms < quantum &&
            begin_idle_probe(&admission.initial_idle, candidate,
                                                   initial, quiet, activity, now_ms())) {
            /* Keep the previous activity stamp. It is already at least
               one idle interval old, so even a same-tick call changes it. */
            reopen(1);
            return 0;
        }
    }
    unsigned action = active ? INVITE : standby_action(candidate.proven);
    if (action == STAY) {
        decline_offer();
        reopen(1);
        return 0;
    }
    *out = candidate;
    *invite = action == INVITE;
    return 1;
}

static void *scheduler(void *unused) {
    (void)unused;
    depth = 1; /* Only this thread operates the driver's checkpoint API. */
    int rested = 0, ordinary_drain = 0;
    uint64_t start = now_ms(), restore = 0, budget = quantum, published = start;
    for (;;) {
        usleep(20000);
        /* Only the scheduler writes the managed row. Counters are atomic
           and cannot influence a reservation. */
        if (phase_mode == PH_MANAGED && now_ms() - published >= 250) {
            published = now_ms();
            show_state("active", 0);
        }
        int regular = ordinary_waiter(), interest_now = joining();
        pthread_mutex_lock(&gate);
        /* Do not qualify an empty CUDA context while the CPU is still
           loading the client. Real queue demand is always honored. */
        interest_now = interest_now && sized_allocation;
        int touched = reader_activity();
        uint64_t now = now_ms();
        if (touched) activity = now;
        int idle = linux_quiet(quantum, restore, now - start, now - activity,
                               rested, pair_elastic && regular);
        int active;
        /* A returning call refreshes activity as it finishes a drain.
           Keep an already-due ordinary handoff while demand persists.
           A speculative drain can never give it an early turn. */
        requested = handoff_due(regular, interest_now, idle, now, now - start >= budget,
                                 closed && ordinary_drain, &active);
        if (elastic_defer(FILE_OK(pressure_claim), pressure_since, now, quantum))
            requested = 0;
        ordinary_drain = requested && regular;
        if (!regular && !interest_now) admission.initial_idle.sample = (WarmSample){0};
        if (pinned) {
            pthread_mutex_unlock(&gate);
            break;
        }
        /* A CUDA return may have fenced the last reader for the previous
           poll. Do not convert a cancelled active probe into a checkpoint. */
        if (closed && !requested) {
            pthread_mutex_unlock(&gate);
            reopen(1);
            continue;
        }
        close_if_safe();
        if (!closed) {
            pthread_mutex_unlock(&gate);
            continue;
        }
        pthread_mutex_unlock(&gate);
        if (!supported()) {
            reopen(0);
            break;
        }
        if (!memory_available() || !waiting()) {
            admission.initial_idle = (IdleProbe){ .tried = 1 };
            reopen(0);
            usleep(250000);
            continue;
        }
        WarmSample candidate;
        int invite;
        if (!choose_checkpoint(active, start, &candidate, &invite)) continue;
        if (!invite) show_state("saving", 0);
        DrainResult result = drain_checkpoint(invite);
        int saved = result.action == CP_RELEASE;
        if (saved) rested = exchange_lease(candidate);
        else withdraw_interest();
        uint64_t restoring_at = now_ms();
        if (!await_running()) return NULL;
        if (result.action == CP_INVITE) {
            validate_offer(candidate, active);
            reopen(0);
            show_state("active", 0);
            continue;
        }
        if (active) {
            /* An optional failed drain must not reset the quantum or
               permanently disable ordinary scheduling. */
            decline_offer();
            reopen(1);
            continue;
        }
        recheck_after_unlock();
        finish_admission();
        if (saved) {
            ++turns;
            start = now_ms();
            restore = start - restoring_at;
            budget = window_turn(1, quantum, restore);
        }
        reopen(0);
        if (!saved && !result.busy) break;
        show_state("active", 0);
        if (result.busy) usleep(250000);
    }
    /* No further checkpoint attempts. Keep mappings intact and let the
       driver schedule an opaque process after a confirmed return to RUNNING.
       A failed/unknown restore stays in the recovery loop above. */
    for (;;) {
        int active = observe_checkpoint() == CP_RUNNING;
        pthread_mutex_lock(&gate);
        pinned = 1;
        int eligible = active && !closed && !ended;
        int left = eligible && leave_managed_turn(1, active, pinned, 0);
        if (eligible) {
            requested = 0;
            open_readers();
            pthread_cond_broadcast(&changed);
        }
        pthread_mutex_unlock(&gate);
        if (left) {
            show_state("bypassed", 0);
            break;
        }
        publish_state("resident", 0, eligible ? "unlock" : "driver");
        usleep(250000);
    }
    return NULL;
}
#endif

static void after_fork(void) {
#ifdef VRAMSHIFT_LIVE
    child = 1;
    if (ph.channel) close(ph.slot);
#endif
    detach_files();
}

__attribute__((visibility("default"))) int InitializeInjection(void) {
    if (automatic) return 1;
    if (getenv("NVSB_ACTIVITY_FD") || getenv("LD_PRELOAD") || !registration()) goto skip;
    /* CUDA init may precede fork. A child must not prolong the parent's
       lease. Keep the handler's own library mapped until process exit. */
    if (!dlopen(getenv("CUDA_INJECTION64_PATH"), RTLD_LAZY | RTLD_NOLOAD | RTLD_NODELETE) ||
        pthread_atfork(NULL, NULL, after_fork)) goto skip;
#ifdef VRAMSHIFT_LIVE
    if (phase_driver()) {
        const char *option = getenv("VRAMSHIFT_RECALL");
        recall_enabled = phase_mode == PH_PRESSURE && !strcmp(priority, "high") &&
            option && !strcmp(option, "1");
        show_state("active", 0);
        return 1;
    }
#endif
    show_state("waiting", 0);
    if (!take_turn()) goto skip;
    ++turns;
#ifdef VRAMSHIFT_LIVE
    finish_admission();
#endif
    show_state("active", 0);
#ifdef VRAMSHIFT_LIVE
    pthread_t worker;
    if (depth && !pthread_create(&worker, NULL, scheduler, NULL)) pthread_detach(worker);
    else show_state("resident", 0);
#endif
    return 1;
skip:
    automatic = 0;
    detach_files();
    return 1;
}
