/* CUDA loads us at initialization in an opted-in user session. No process
 * discovery, commands from other processes or external shutdown dependency.
 * A managed turn lasts until parking completes, even on retries. A client
 * that permanently leaves scheduling keeps all of its native mappings.
 * A shared lock on demand advertises a waiter without a stale queue on exit. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdint.h>
#include "automatic.h"
#include "auto_status.h"
#ifndef _WIN32
#include <time.h>
#endif
#if defined(_WIN32) || defined(VRAMSHIFT_LIVE)
#include "auto_pair.h"
#include "execution.h"
#endif

#ifndef VRAMSHIFT_WORKER_ID
#define VRAMSHIFT_WORKER_ID "unknown"
#endif
static char program[1024], priority[8] = "normal";
static unsigned quantum, turns;
static int automatic;

#ifdef _WIN32
#include <shlobj.h>
typedef HANDLE AutoFile;
static wchar_t directory[1024];
static AutoFile open_auto_file(const wchar_t *leaf, int mode) {
    wchar_t path[1200];
    if (swprintf(path, 1200, L"%ls\\vramshift-auto\\%ls", directory, leaf) < 0) return INVALID_HANDLE_VALUE;
    return CreateFileW(path, mode ? GENERIC_READ | GENERIC_WRITE : GENERIC_READ,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL,
        mode == 2 ? CREATE_NEW : mode ? OPEN_ALWAYS : OPEN_EXISTING,
        mode == 2 ? FILE_FLAG_DELETE_ON_CLOSE : FILE_ATTRIBUTE_NORMAL, NULL);
}
#define FILE_OK(f) ((f) && (f) != INVALID_HANDLE_VALUE)
#define AUTO_CLOSE CloseHandle
#define AUTO_OPEN(s) open_auto_file(L##s, 1)
static int acquire(AutoFile f, int exclusive, int wait) {
    OVERLAPPED offset = {0};
    return LockFileEx(f, (exclusive ? LOCKFILE_EXCLUSIVE_LOCK : 0) |
        (wait ? 0 : LOCKFILE_FAIL_IMMEDIATELY), 0, 1, 0, &offset) != 0;
}
static int release_file(AutoFile f) {
    OVERLAPPED offset = {0};
    return UnlockFileEx(f, 0, 1, 0, &offset) != 0;
}
static int read_setting(const wchar_t *leaf, char *buf, DWORD cap) {
    AutoFile f = open_auto_file(leaf, 0);
    if (!FILE_OK(f)) return 0;
    DWORD size = 0;
    int ok = ReadFile(f, buf, cap, &size, NULL) && size < cap;
    CloseHandle(f);
    if (ok) buf[size] = 0;
    return ok;
}
#define SETTING(leaf,buf) read_setting(L##leaf, buf, sizeof(buf))
static int identity(char *library) {
    wchar_t exe[1024], path[1024], inherited[1024];
    HMODULE self;
    DWORD n = GetEnvironmentVariableW(L"LOCALAPPDATA", directory, 1024);
    if (!n || n >= 1024 || IsUserAnAdmin() ||
        !GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS |
            GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, (LPCWSTR)(void *)identity, &self)) return 0;
    n = GetModuleFileNameW(self, path, 1024);
    if (!n || n >= 1024 || GetEnvironmentVariableW(L"CUDA_INJECTION64_PATH", inherited, 1024) != n ||
        _wcsicmp(inherited, path) ||
        !WideCharToMultiByte(CP_UTF8, 0, inherited, -1, library, 4096, NULL, NULL)) return 0;
    n = GetModuleFileNameW(NULL, exe, 1024);
    if (!n || n >= 1024) return 0;
    wchar_t *base = wcsrchr(exe, L'\\');
    return base && WideCharToMultiByte(CP_UTF8, 0, base+1, -1, program, sizeof program, NULL, NULL);
}
#else
typedef int AutoFile;
static int directory_fd = -1;
static AutoFile open_auto_file(const char *leaf, int mode) {
    return openat(directory_fd, leaf, O_CLOEXEC | O_NOFOLLOW | O_NONBLOCK |
        (mode ? O_RDWR | O_CREAT : O_RDONLY), 0600);
}
#define FILE_OK(f) ((f) >= 0)
#define AUTO_CLOSE close
#define AUTO_OPEN(s) open_auto_file(s, 1)
static int acquire(AutoFile f, int exclusive, int wait) {
    int rc;
    do rc = flock(f, (exclusive ? LOCK_EX : LOCK_SH) | (wait ? 0 : LOCK_NB));
    while (rc && errno == EINTR);
    return !rc;
}
static int release_file(AutoFile f) { return !flock(f, LOCK_UN); }
static int read_setting(const char *leaf, char *buf, size_t cap) {
    int fd = open_auto_file(leaf, 0);
    if (fd < 0) return 0;
    ssize_t n = read(fd, buf, cap);
    close(fd);
    if (n < 0 || (size_t)n >= cap) return 0;
    buf[n] = 0;
    return 1;
}
#define SETTING(leaf,buf) read_setting(leaf, buf, sizeof(buf))
static int identity(char *library) {
    const char *base = getenv("XDG_CONFIG_HOME"), *tail = "/vramshift-auto";
    if (!base || !*base) { base = getenv("HOME"); tail = "/.config/vramshift-auto"; }
    char path[4096];
    Dl_info info;
    const char *loader = getenv("CUDA_INJECTION64_PATH");
    if (getuid() != geteuid() || !getuid() || getgid() != getegid() ||
        !loader || !dladdr((void *)identity, &info) || strcmp(loader, info.dli_fname) ||
        strlen(loader) >= 4096 || !base || base[0] != '/' ||
        snprintf(path, sizeof path, "%s%s", base, tail) >= (int)sizeof path) return 0;
    strcpy(library, loader);
    struct stat st;
    directory_fd = open(path, O_DIRECTORY | O_CLOEXEC | O_NOFOLLOW | O_RDONLY);
    if (directory_fd < 0 || fstat(directory_fd, &st) || st.st_uid != getuid() || (st.st_mode & 0077)) return 0;
    ssize_t len = readlink("/proc/self/exe", path, sizeof path);
    if (len <= 0 || (size_t)len >= sizeof path) return 0;
    path[len] = 0;
    char *name = strrchr(path, '/');
    if (!name || strlen(++name) >= sizeof program) return 0;
    strcpy(program, name);
    return 1;
}
#endif

#ifdef _WIN32
static AutoFile lease, demand, row;
#define MATCH _stricmp
#else
static AutoFile lease = -1, demand = -1, row = -1, waiters = -1;
#define MATCH strcmp
#endif

#if defined(_WIN32) || defined(VRAMSHIFT_LIVE)
#include "pair_budget.h"
#if defined(VRAMSHIFT_RETURN_WINDOW) || defined(VRAMSHIFT_LIVE)
#define VRAMSHIFT_PHASES_AVAILABLE
#endif
static PairLocks budget_locks = EMPTY_PAIR;
#ifdef VRAMSHIFT_PHASES_AVAILABLE
#include "auto_elastic.h"
#include "phase_policy.h"
static enum PhaseMode phase_mode;
static int phase_driver(void) {
    return phase_mode == PH_DRIVER || phase_mode == PH_OBSERVE ||
        phase_mode == PH_ONCE || phase_mode == PH_PRESSURE;
}
static int phase_pressure(void) {
#ifdef VRAMSHIFT_LIVE
    /* In Linux managed mode the same pacing applies only while
       two compatible workers are actually co-resident. */
    if (phase_mode == PH_MANAGED) return 1;
#endif
    return phase_mode == PH_PRESSURE;
}
static _Atomic uint64_t phase_samples, phase_yields, phase_delay_us, phase_matches;
static _Atomic uint64_t phase_early, phase_kept, phase_offsets, phase_collisions;
static _Atomic uint64_t phase_clear, phase_pending, phase_brakes, phase_brake_us;
#ifdef VRAMSHIFT_LIVE
static _Atomic unsigned managed_allocations;
static int recall_enabled;
static _Atomic uint64_t recall_calls, recall_bytes, recall_skips;
#endif
static int pair_elastic;
static AutoFile pressure_claim = (AutoFile)-1;
static uint64_t status_clock(void);
static uint64_t pressure_since;
static uint64_t elastic_reservation(void);
#endif
#ifdef _WIN32
static _Atomic uint64_t pool_routed;
#endif
/* A failed reader rollback or lease probe is still a held lock. */
static int pending_unlock;

/* Queue holders use a shared signal lock. Another scheduler may briefly
 * hold the exclusive probe lock. A failed exclusive probe alone cannot
 * distinguish those two cases. Never block while observing a peer. */
static unsigned probe_lock(AutoFile file, int exclusive) {
    if (acquire(file, exclusive, 0)) {
        if (release_file(file)) return 0;
        if (file == lease) pending_unlock = 1;
        return 2;
    }
#ifdef _WIN32
    return GetLastError() == ERROR_LOCK_VIOLATION ? 1 : 2;
#else
    return errno == EWOULDBLOCK || errno == EAGAIN ? 1 : 2;
#endif
}

static int demand_present(AutoFile file) {
    unsigned first = probe_lock(file, 1);
    unsigned shared = first == 1 ? probe_lock(file, 0) : 0;
    /* A successful shared probe may also mean that the original owner
       has already left. Release our probe before testing this again. */
    unsigned retry = first == 1 && !shared ? probe_lock(file, 1) : 0;
    return auto_poll[first + 3 * shared + 9 * retry];
}

/* Written behind the gate, or by the sole controller during restore.
 * Seat numbers identify locks, never amounts of available memory. */
typedef struct {
    WarmSample warm;
    IdleProbe initial_idle;
    ActiveProbe active_probe;
    int seat, solo, both, capture_held;
    int after_growth, writer_grew;
    uint64_t scratch_left;
    unsigned misses, cooldown;
#ifdef VRAMSHIFT_PHASES_AVAILABLE
    uint64_t elastic;
#endif
} AutoAdmission;
static AutoAdmission admission;

enum PairReason { UNMEASURED, UNSTABLE, OVERSIZE, RESERVED, CONFLICT, GROWING, RECHECK, BLOCKED, COOLDOWN, RESTORE_LOW };
/* Observation only. These values never participate in admission. */
static struct {
    _Atomic unsigned reason, grants, conflicts, growths, preflights, deferred;
    _Atomic uint64_t peak, reserved;
} pair_stats;

static inline const char *pair_reason(void) {
    const char *const labels[] = { "sampling", "unstable", "oversize", "reserved",
        "conflict", "growth", "recheck", "busy", "cooldown", "restore_low" };
    return labels[atomic_load_explicit(&pair_stats.reason, memory_order_relaxed)];
}
static inline int trial_ready(const WarmSample *s) {
    return s->proven && (!pair_adaptive || !admission.cooldown);
}
static void pair_conflict(unsigned reason) {
    pair_stats.reason = reason;
    ++pair_stats.conflicts;
    if (!pair_adaptive) return;
    admission.cooldown = auto_backoff[admission.misses];
    if (admission.misses < 2) ++admission.misses;
}
static int fund_pair(int seat, const WarmSample *s, uint64_t credit) {
    if (!pair_adaptive) return 1;
    uint64_t limit = peak_limit(s->total);
    int fits = s->peak <= limit && credit <= limit - s->peak;
    if (!auto_adaptive[facts(s->proven, s->peak != 0, fits, !admission.cooldown)] ||
        !reserve_pair(&budget_locks, seat, s->total, s->peak + credit)) {
        pair_conflict(CONFLICT);
        return 0;
    }
    return 1;
}
static void accepted_pair(const WarmSample *s) {
    /* Do not announce a grant before the second seat is released. */
    pair_stats.peak = s->peak;
    pair_stats.reserved = s->peak + admission.scratch_left;
    pair_stats.reason = RESERVED;
    ++pair_stats.grants;
}
static void observe_pair(const WarmSample *s) {
    if (!s->peak) return;
    pair_stats.peak = s->peak;
    if (!s->proven) pair_stats.reason = s->peak > peak_limit(s->total) ? OVERSIZE : UNSTABLE;
}

/* Once a shared working set grows, require two fresh writer grants
 * with no growth. Allocator churn must not oscillate into sharing. */

static int may_sample(void) {
    return auto_sample[((admission.seat == 0 || admission.both) && !admission.solo) + 2 * admission.after_growth + 4 * admission.writer_grew];
}
/* The two fresh writer grants after shared growth are never shortened. */
static int first_writer(void) {
    return turns == 1 && !admission.warm.peak && !admission.after_growth && may_sample();
}
#ifdef _WIN32
static AutoFile seats[2], pressure, restoring, capture_file, offer, join_signal;
#else
static AutoFile seats[2] = {-1, -1}, pressure = -1, restoring = -1, capture_file = -1;
static AutoFile offer = -1, join_signal = -1;
#endif
static AutoFile interest = (AutoFile)-1;
/* Announce actual waiting separately from interest while asleep. Both
 * handles are closed on fork and detach as well as ordinary cancellation. */
static AutoFile pulse = (AutoFile)-1, request_signal = (AutoFile)-1;


/* A peer can occupy memory needed by a pre-allocation query. Only
 * another seat holder can be asked to yield. Never close a capture. */
static inline int preflight_shared(int safe) {
    return safe && !admission.capture_held && (admission.seat == 1 || admission.seat == 2);
}
#ifdef _WIN32
typedef struct { uint64_t available, total; } RestoreSample;
static int observe_restore(RestoreSample *out);
static inline int fund_restore(RestoreSample s) {
    if (!warm_fits(&admission.warm, s.total, s.available)) return 0;
    uint64_t spare = s.available - admission.warm.peak - auto_margin / 2;
    if (admission.scratch_left > spare) admission.scratch_left = spare;
    return 1;
}
#endif

static void finish_admission(void) {
    if (FILE_OK(restoring)) AUTO_CLOSE(restoring);
    restoring = (AutoFile)-1;
}

static int ordinary_waiter(void) {
#ifdef _WIN32
    return demand_present(demand);
#else
    return demand_present(waiters);
#endif
}

#ifdef VRAMSHIFT_GRAPH_PACING
#include "auto_pacing.h"
#endif

/* An offer is only an invitation to try. It never authorizes a CUDA
 * submission. The joiner must still obtain the lease and a free slot. */
static int joining(void) {
    return admission.both && FILE_OK(join_signal) && probe_lock(join_signal, 0) == 1;
}

/* A measured, successfully parked writer can signal interest during
 * its entire sleep. A stale signal cannot request a checkpoint. */
static void withdraw_interest(void) {
    if (FILE_OK(pulse)) AUTO_CLOSE(pulse);
    pulse = (AutoFile)-1;
    if (FILE_OK(interest)) AUTO_CLOSE(interest);
    interest = (AutoFile)-1;
}

static void signal_interest(const WarmSample *sample) {
    if (FILE_OK(interest)) return;
    if (trial_ready(sample) && turns == 1 && !admission.seat && !admission.solo && !admission.after_growth) {
        interest = AUTO_OPEN("joining");
        if (FILE_OK(interest) && !acquire(interest, 1, 0)) withdraw_interest();
    }
}

static int active_request(int regular, int interested) {
    if (regular || !interested || !admission.both || !FILE_OK(request_signal)) return 0;
    int live = probe_lock(request_signal, 0) == 1;
    return auto_active_request[!!regular + 2 * (admission.seat == 3 && first_writer() && !admission.capture_held) +
                               4 * !!interested + 8 * live];
}

/* Only the submission gate can consume the measurement or mark growth.
 * A vanished requester must not leave a sample for a future attempt. */
static int active_due(int regular, int interested, int idle, uint64_t now) {
    if (!active_request(regular, interested)) {
        admission.active_probe = (ActiveProbe){0};
        return 0;
    }
    if (admission.active_probe.sample.peak) return active_spaced(&admission.active_probe, now);
#ifdef VRAMSHIFT_PHASES_AVAILABLE
    /* An idle owner can have been up for hours before a live second
       process arrives. Its initial quantum no longer dates the request. */
    if (pair_elastic) return 1;
#endif
    return !idle;
}

static int still_requested(void) {
    return active_request(ordinary_waiter(), joining());
}

enum { STAY, INVITE, PARK };
static unsigned standby_action(int eligible) {
    return auto_standby[ordinary_waiter() + 2 * joining() + 4 * !!eligible];
}

static void decline_offer(void) {
    if (FILE_OK(offer)) AUTO_CLOSE(offer);
    if (FILE_OK(join_signal)) AUTO_CLOSE(join_signal);
    if (FILE_OK(request_signal)) AUTO_CLOSE(request_signal);
    offer = join_signal = request_signal = (AutoFile)-1;
    admission.active_probe = (ActiveProbe){0};
}

static void end_offer(void) {
    decline_offer();
    admission.both = 0;
}

/* The caller holds the closed submission gate at a verified safe point.
 * A failed unlock leaves the original owner responsible for both slots. */
static int share_here(const WarmSample *sample) {
    if (!admission.both || !sample->proven) return 0;
    int dual = admission.seat == 3 && first_writer() && !admission.capture_held;
    if (!auto_share_here[dual + 2 * !!sample->proven + 4 * joining() + 8 * !ordinary_waiter()])
        return 0;
    uint64_t credit = scratch_limit(sample);
#ifdef VRAMSHIFT_PHASES_AVAILABLE
    if (pair_elastic && (!credit || !elastic_room(sample->total, sample->peak + credit))) return 0;
#endif
    if (!fund_pair(1, sample, credit) || !release_file(seats[1])) return 0;
    admission.seat = 1;
    admission.scratch_left = credit;
    accepted_pair(sample);
    end_offer();
    return 1;
}

static void reserve_seat(int cold) {
    if (admission.solo || (!cold && !trial_ready(&admission.warm))) return;
    /* Only one warm restore can spend the current free-memory sample.
       A concurrent applicant falls back to the ordinary exclusive queue. */
    restoring = AUTO_OPEN("restoring");
    if (!FILE_OK(restoring) || !acquire(restoring, 1, 0)) return;
    if (!cold && turns == 1 && !admission.after_growth) admission.scratch_left = scratch_limit(&admission.warm);
#ifdef _WIN32
    RestoreSample sample;
    if (!cold && (!observe_restore(&sample) || !fund_restore(sample))) {
        pair_conflict(RESTORE_LOW);
        return;
    }
#endif
    capture_file = AUTO_OPEN("capture");
    if (!FILE_OK(capture_file)) return;
    if (pair_adaptive && !guard_pair(&budget_locks)) return;
    if (!FILE_OK(seats[0])) seats[0] = pair_adaptive ? AUTO_OPEN("budget-a") : AUTO_OPEN("resident-a");
    if (!FILE_OK(seats[1])) seats[1] = pair_adaptive ? AUTO_OPEN("budget-b") : AUTO_OPEN("resident-b");
    if (!FILE_OK(seats[0]) || !FILE_OK(seats[1])) return;
    if (cold) {
        if (!acquire(seats[0], 1, 0)) {
#ifdef VRAMSHIFT_PHASES_AVAILABLE
            /* Only a fresh process with no mappings can start in the
             * remainder. The first slot is already owned, and neither
             * the offer nor a capacity observation authorizes growth. */
            if (pair_elastic && !turns && !ordinary_waiter() && acquire(seats[1], 1, 0)) {
                uint64_t room = elastic_reservation();
                if (room) {
                    admission.elastic = room;
                    admission.seat = 2;
                    pair_stats.reserved = room;
                    pair_stats.reason = RESERVED;
                    ++pair_stats.grants;
                }
            }
#endif
            return;
        }
        if (!acquire(seats[1], 1, 0)) return;
        join_signal = AUTO_OPEN("joining");
        request_signal = AUTO_OPEN("pair-request");
        offer = AUTO_OPEN("pair-offer");
        if (!FILE_OK(join_signal) || !FILE_OK(offer) || !acquire(offer, 1, 0)) return;
        pair_stats.reason = UNMEASURED;
        admission.both = 1;
        admission.seat = 3;
        finish_admission();
        return;
    }
    for (int i = 0; i < 2; ++i) {
        if (FILE_OK(seats[i]) && acquire(seats[i], 1, 0)) {
            if (!fund_pair(i+1, &admission.warm, admission.scratch_left)) return;
            admission.seat = i+1;
            accepted_pair(&admission.warm);
            return;
        }
    }
}
static void clear_pressure(void) {
#ifdef VRAMSHIFT_PHASES_AVAILABLE
    if (FILE_OK(pressure_claim)) AUTO_CLOSE(pressure_claim);
    pressure_claim = (AutoFile)-1;
#endif
    if (FILE_OK(pressure)) AUTO_CLOSE(pressure);
    pressure = (AutoFile)-1;
}
/* Two simultaneous capture regions could both refuse to park when
 * their allocators need room. Serialize only those regions. A waiter
 * has not entered CUDA and can be parked by the ordinary controller. */
static int can_capture(void) {
    if (!admission.seat || admission.seat == 3 || admission.capture_held) return 1;
    admission.capture_held = acquire(capture_file, 1, 0);
    return admission.capture_held;
}
static void release_capture(void) {
    if (admission.capture_held && release_file(capture_file)) admission.capture_held = 0;
}

static void drop_seat(void) {
#ifdef VRAMSHIFT_PHASES_AVAILABLE
    admission.elastic = 0;
#endif
#ifdef VRAMSHIFT_GRAPH_PACING
    pace_close();
#endif
    admission.scratch_left = 0;
    finish_admission();
    end_offer();
    if (FILE_OK(capture_file)) AUTO_CLOSE(capture_file);
    capture_file = (AutoFile)-1;
    admission.capture_held = 0;
    for (int i = 0; i < 2; ++i) {
        if (FILE_OK(seats[i])) AUTO_CLOSE(seats[i]);
        seats[i] = (AutoFile)-1;
    }
    close_pair(&budget_locks);
    pair_stats.reserved = 0;
    if (pair_stats.reason == RESERVED) pair_stats.reason = UNMEASURED;
    clear_pressure();
    admission.seat = 0;
}

/* Only a known-size ordinary allocation can consume a reservation.
 * Admission changes and debits are serialized by the submission gate. */
static inline int use_scratch(uint64_t n, uint64_t quantum) {
    return admission.scratch_left && (admission.seat == 1 || admission.seat == 2) && !admission.capture_held && !admission.solo &&
        debit_scratch(&admission.scratch_left, n, quantum);
}

/* Called under the submission gate when active, or by its sole owner
 * during a failed restore. No lock conversion. A grower must acquire BOTH
 * slots or be parked and re-enter as a writer. A second requester can
 * independently park, even if both applications ask at the same time. */
static int room_for_growth(void) {
#ifdef VRAMSHIFT_PHASES_AVAILABLE
    admission.elastic = 0;
#endif
    if (!admission.seat) {
        if (admission.after_growth) admission.writer_grew = 1;
        return 1;
    }
    if (admission.seat == 3) {
        if (admission.active_probe.sample.peak) admission.active_probe.changed = 1;
        return 1;
    }
#ifdef VRAMSHIFT_GRAPH_PACING
    pace_close();
#endif
    admission.scratch_left = 0;
    admission.solo = 1;
    AutoFile other = seats[2-admission.seat];
    if (FILE_OK(other) && acquire(other, 1, 0)) {
        admission.seat = 3;
        pair_stats.reserved = 0;
        clear_pressure();
        return 1;
    }
    if (!FILE_OK(pressure)) {
#ifdef _WIN32
        pressure = AUTO_OPEN("demand");
#else
        pressure = AUTO_OPEN("waiters");
#endif
        if (FILE_OK(pressure) && !acquire(pressure, 0, 0)) clear_pressure();
#ifdef VRAMSHIFT_PHASES_AVAILABLE
        /* The pressure file is visible to the requester too. One blocked
         * reader may briefly defer its OWN pause. Only possession of the
         * other seat (above) lets the allocation through. If both ask,
         * exactly one can defer. Older peers still see normal demand. */
        if (pair_elastic && FILE_OK(pressure)) {
            AutoFile claim = AUTO_OPEN("pressure-claim");
            if (FILE_OK(claim)) {
                if (acquire(claim, 1, 0)) {
                    pressure_claim = claim;
                    pressure_since = status_clock();
                } else AUTO_CLOSE(claim);
            }
        }
#endif
    }
    return 0;
}

/* The local admission gate serializes debits. A preflight never spends
 * scratch reserved for an allocation with a known size. */
static inline int admit_growth(int growth, int recheck, int safe,
                               uint64_t bytes, uint64_t granularity) {
    int paid = growth && bytes && safe && use_scratch(bytes, granularity);
    if (!paid && (growth || recheck) && !admission.solo && (admission.seat == 1 || admission.seat == 2)) {
        if (growth) ++pair_stats.growths;
        else ++pair_stats.preflights;
        pair_stats.reason = growth ? GROWING : RECHECK;
    }
    return !needs_funding(growth, recheck, preflight_shared(safe), paid) || room_for_growth();
}

static inline int handoff_due(int regular, int interested, int idle, uint64_t now,
                              int elapsed, int draining, int *probe) {
    *probe = admission.both && active_due(regular, interested, idle, now);
    /* An early idle yield may finish a short, two-sample qualification.
       Never start or extend it past the writer's demand deadline. */
    if (!elapsed && !draining && !*probe && admission.initial_idle.sample.peak &&
        now >= admission.initial_idle.at && now - admission.initial_idle.at < auto_quiet_ms) return 0;
    return switch_due(regular, interested, elapsed, idle, *probe,
                      !!admission.active_probe.sample.peak, draining);
}
#endif

static void detach_files(void) {
#if defined(_WIN32) || defined(VRAMSHIFT_LIVE)
    withdraw_interest();
    drop_seat();
#endif
    if (FILE_OK(lease)) AUTO_CLOSE(lease);
    if (FILE_OK(demand)) AUTO_CLOSE(demand);
    if (FILE_OK(row)) AUTO_CLOSE(row);
#ifndef _WIN32
    if (directory_fd >= 0) close(directory_fd);
    if (FILE_OK(waiters)) close(waiters);
    directory_fd = lease = demand = row = waiters = -1;
#else
    lease = demand = row = NULL;
#endif
}

static uint64_t status_clock(void) {
#ifdef _WIN32
    return GetTickCount64();
#else
    struct timespec t = {0};
    clock_gettime(CLOCK_MONOTONIC, &t);
    return (uint64_t)t.tv_sec * 1000 + t.tv_nsec / 1000000;
#endif
}

/* Preserve the first five fields for older readers. Time only changes
 * on a new operation or reason, including when tracked bytes change. */
static void publish_state(const char *state, size_t mib, const char *reason) {
    static const char *last_state, *last_reason;
    static uint64_t since;
    if (!last_state || strcmp(last_state, state) || strcmp(last_reason, reason)) {
        since = status_clock();
        last_state = state;
        last_reason = reason;
    }
    char text[1664];
    int size = snprintf(text, sizeof text, "%s\t%s\t%u\t%zu\t%s\ndetail1 %s %llu %s\nworker2 " VRAMSHIFT_WORKER_ID "\n",
        state, priority, turns, mib, program, reason, (unsigned long long)since,
        recovery_label(recovery_result()));
    if (size < 1 || size >= (int)sizeof text) return;
#if defined(_WIN32) || defined(VRAMSHIFT_LIVE)
    const char *mode = pair_adaptive ? "adaptive" : "fixed";
#ifdef VRAMSHIFT_PHASES_AVAILABLE
    if (pair_elastic) mode = "elastic";
    if (phase_driver()) mode = "driver";
#endif
    int extra = snprintf(text + size, sizeof text - size,
        "budget1 %s %s %llu %llu %u %u %u %u %u\n", mode, pair_reason(),
        (unsigned long long)pair_stats.peak, (unsigned long long)pair_stats.reserved,
        (unsigned)pair_stats.grants, (unsigned)pair_stats.conflicts, (unsigned)pair_stats.growths,
        (unsigned)pair_stats.preflights, (unsigned)pair_stats.deferred);
    if (extra < 1 || extra >= (int)sizeof text - size) return;
    size += extra;
#endif
#ifdef _WIN32
    if (pool_routed) {
        int length = snprintf(text + size, sizeof text - size, "pool1 %llu\n", (unsigned long long)pool_routed);
        if (length < 1 || length >= (int)sizeof text - size) return;
        size += length;
    }
#endif
#ifdef VRAMSHIFT_PHASES_AVAILABLE
    if (phase_mode) {
        int length = snprintf(text + size, sizeof text - size,
            "phase1 %u %llu %llu %llu %llu %llu %llu %llu %llu\n",
            (unsigned)phase_mode, (unsigned long long)phase_samples,
            (unsigned long long)phase_yields, (unsigned long long)phase_delay_us,
            (unsigned long long)phase_matches, (unsigned long long)phase_early,
            (unsigned long long)phase_kept, (unsigned long long)phase_offsets,
            (unsigned long long)phase_collisions);
        if (length < 1 || length >= (int)sizeof text - size) return;
        size += length;
        if (phase_pressure()) {
            length = snprintf(text + size, sizeof text - size, "pressure1 %llu %llu %llu %llu\n",
                (unsigned long long)phase_clear, (unsigned long long)phase_pending,
                (unsigned long long)phase_brakes, (unsigned long long)phase_brake_us);
            if (length < 1 || length >= (int)sizeof text - size) return;
            size += length;
#ifdef VRAMSHIFT_LIVE
            if (phase_driver()) {
                length = snprintf(text + size, sizeof text - size, "uvm1 %u\n",
                                  (unsigned)managed_allocations);
                if (length < 1 || length >= (int)sizeof text - size) return;
                size += length;
                if (recall_enabled) {
                    length = snprintf(text + size, sizeof text - size, "recall1 %llu %llu %llu\n",
                        (unsigned long long)recall_calls, (unsigned long long)recall_bytes,
                        (unsigned long long)recall_skips);
                    if (length < 1 || length >= (int)sizeof text - size) return;
                    size += length;
                }
            }
#endif
        }
    }
#endif
#ifdef _WIN32
    DWORD n;
    SetFilePointer(row, 0, NULL, FILE_BEGIN);
    if (WriteFile(row, text, size, &n, NULL) && n == (DWORD)size) SetEndOfFile(row);
#else
    if (pwrite(row, text, size, 0) == size && ftruncate(row, size)) return;
#endif
}
static void show_state(const char *state, size_t mib) {
    publish_state(state, mib, !strcmp(state, "waiting") ? "lease" :
        !strcmp(state, "retrying") ? "restore" : "-");
}
static int registration(void) {
    char enabled[4096], path[4096], rules[16384];
    if (!identity(path) || !SETTING("enabled", enabled) || strcmp(enabled, path) ||
        !program[0] || strpbrk(program, "\r\n\t") || !SETTING("rules", rules)) return 0;
    for (char *p = rules, *next; *p; p = next+1) {
        next = strchr(p, '\n');
        if (!next) return 0;
        *next = 0;
        char *name = strchr(p, '\t');
        if (!name) return 0;
        *name++ = 0;
        if (!MATCH(name, program)) {
            if (strcmp(p, "low") && strcmp(p, "normal") && strcmp(p, "high")) return 0;
            strcpy(priority, p);
            break;
        }
    }
    quantum = auto_quantum[!strcmp(priority,"low") ? 0 : !strcmp(priority,"high") ? 2 : 1];
    lease = AUTO_OPEN("lease");
#ifdef _WIN32
    demand = AUTO_OPEN("demand");
    wchar_t file[64];
    swprintf(file, 64, L"app-%lu", GetCurrentProcessId());
    row = open_auto_file(file, 2);
    /* A stale PID row is never permission to overwrite a file or to
       silently bypass admission. Name this lifetime independently. */
    if (!FILE_OK(row) && GetLastError() == ERROR_FILE_EXISTS) {
        FILETIME started, exited, kernel, user;
        if (!GetProcessTimes(GetCurrentProcess(), &started, &exited, &kernel, &user)) return 0;
        uint64_t birth = ((uint64_t)started.dwHighDateTime << 32) | started.dwLowDateTime;
        swprintf(file, 64, L"app-%lu-%llu", GetCurrentProcessId(), (unsigned long long)birth);
        row = open_auto_file(file, 2);
    }
#else
    demand = AUTO_OPEN("high-demand");
    waiters = AUTO_OPEN("waiters");
    if (!FILE_OK(waiters)) return 0;
    char file[64];
    snprintf(file, sizeof file, "app-%d", getpid());
    /* Publish a locked inode atomically. A read-only status probe may
       hold a stale inode for this PID and must never prevent enrollment. */
    char staging[64];
    snprintf(staging, sizeof staging, ".joining-%d", getpid());
    row = open_auto_file(staging, 1);
    if (!FILE_OK(row) || !acquire(row, 1, 0) ||
        renameat(directory_fd, staging, directory_fd, file)) return 0;
#endif
    if (!FILE_OK(lease) || !FILE_OK(demand) || !FILE_OK(row)) return 0;
#if defined(_WIN32) || defined(VRAMSHIFT_LIVE)
    const char *trial = getenv("VRAMSHIFT_ADAPTIVE");
    pair_adaptive = trial && !strcmp(trial, "1");
#ifdef VRAMSHIFT_PHASES_AVAILABLE
    const char *elastic = getenv("VRAMSHIFT_ELASTIC");
    pair_elastic = elastic && !strcmp(elastic, "1");
    const char *phases = getenv("VRAMSHIFT_PHASES");
    if (phases && !strcmp(phases, "managed")) {
        phase_mode = PH_MANAGED;
        pair_elastic = 1;
    } else if (phases && !pair_elastic && !pair_adaptive) {
        if (!strcmp(phases, "driver")) phase_mode = PH_DRIVER;
        if (!strcmp(phases, "pressure")) phase_mode = PH_PRESSURE;
        if (!strcmp(phases, "observe")) phase_mode = PH_OBSERVE;
        if (!strcmp(phases, "once")) phase_mode = PH_ONCE;
    }
    if (pair_elastic) pair_adaptive = 1;
#endif
#endif
    automatic = 1;
    return 1;
}

#ifdef VRAMSHIFT_RETURN_WINDOW
static int window_queue(AutoFile file, int exclusive);
#endif
#ifdef _WIN32
static int queued_turn(int exclusive) {
    if (!acquire(demand, 0, 1)) return 0;
#ifdef VRAMSHIFT_RETURN_WINDOW
    int ok = window_queue(lease, exclusive);
#else
    int ok = acquire(lease, exclusive, 1);
#endif
    release_file(demand);
    return ok;
}
#else
/* Prefer high-priority starters. Other waiters join the blocking OS queue
 * after a bounded grace period to prevent indefinite priority deferral. */
static int queued_turn(int exclusive) {
    int high = quantum == auto_quantum[2];
    if (!acquire(waiters, 0, 1)) return 0;
    if (high && !acquire(demand, 0, 1)) {
        release_file(waiters);
        return 0;
    }
    int owns = 0;
    if (!high) {
        for (unsigned waited = 0; waited < 8; ++waited) {
            if (acquire(demand, 1, 0)) {
                owns = acquire(lease, exclusive, 0);
                release_file(demand);
                break;
            }
            usleep(quantum == auto_quantum[0] ? 60000 : 30000);
        }
    }
    if (!owns) owns = acquire(lease, exclusive, 1);
    if (high) release_file(demand);
    release_file(waiters);
    return owns;
}
#endif

#if defined(_WIN32) || defined(VRAMSHIFT_LIVE)
/* We hold a shared lease but no slot, capture or restore lock. Bound
 * the invitation, and abandon it immediately for a regular queue. */
static void request_slot(void) {
    AutoFile owner = AUTO_OPEN("pair-offer");
    if (!FILE_OK(owner)) return;
    if (probe_lock(owner, 0) == 1) {
#ifdef VRAMSHIFT_PHASES_AVAILABLE
        if (pair_elastic && !turns) {
            interest = AUTO_OPEN("joining");
            if (FILE_OK(interest) && !acquire(interest, 1, 0)) withdraw_interest();
        } else
#endif
        {
            signal_interest(&admission.warm);
        }
        if (FILE_OK(interest)) {
            pulse = AUTO_OPEN("pair-request");
            if (FILE_OK(pulse) && !acquire(pulse, 1, 0)) {
                AUTO_CLOSE(pulse);
                pulse = (AutoFile)-1;
            }
        }
        for (unsigned n = 0; FILE_OK(interest) && n < 72; ++n) {
            if (probe_lock(owner, 0) != 1 || ordinary_waiter()) break;
#ifdef _WIN32
            Sleep(5);
#else
            usleep(5000);
#endif
        }
    }
    AUTO_CLOSE(owner);
}
#endif

static int take_turn(void) {
#if defined(_WIN32) || defined(VRAMSHIFT_LIVE)
    if (pending_unlock) {
        if (!release_file(lease)) return 0;
        pending_unlock = 0;
    }
    /* Never wait for a lease while occupying a slot. A writer queued
       ahead of that reader might be waiting for the slot to drain. */
    /* Only a cold start behind an existing writer can use this route.
       The shared lease excludes writers and owning BOTH slots excludes
       readers. No lock is converted while any mapping is live. */
    int cold = !turns && !admission.warm.proven && probe_lock(lease, 0) == 1;
    if (pending_unlock) return 0;
#ifdef VRAMSHIFT_PHASES_AVAILABLE
    /* Start as a writer holding both slots on a shared lease. A fresh
     * contender can ask an already measured owner to release slot B.
     * Never wait for a writer while holding this speculative lease. */
    if (pair_elastic && !turns && !cold && !ordinary_waiter() && acquire(lease, 0, 0)) {
        request_slot();
        withdraw_interest();
        if (!ordinary_waiter()) reserve_seat(1);
        if (admission.seat) return 1;
        drop_seat();
        if (!release_file(lease)) {
            pending_unlock = 1;
            return 0;
        }
    }
#endif
    observe_pair(&admission.warm);
    /* A speculative reader must not bypass a queued writer. Once a
       waiter is observed use the normal priority-aware queue instead. */
    int warm = trial_ready(&admission.warm) && !admission.solo;
    if (pair_adaptive && warm && ordinary_waiter()) {
        pair_stats.reason = BLOCKED;
        withdraw_interest();
        warm = 0;
    }
    if (cold || warm) {
        if (cold) {
            if (!queued_turn(0)) return 0;
        } else {
            if (!acquire(lease, 0, 0) && !queued_turn(0)) return 0;
            if (turns == 1) {
                if (!pair_adaptive || quantum != auto_quantum[2]) request_slot();
                withdraw_interest();
            }
        }
        pair_stats.reason = BLOCKED;
        reserve_seat(cold);
        if (admission.seat) return 1;
        drop_seat();
        if (!release_file(lease)) {
            pending_unlock = 1;
            return 0;
        }
    }
#endif
    if (!queued_turn(1)) return 0;
#if defined(_WIN32) || defined(VRAMSHIFT_LIVE)
    if (admission.cooldown) {
        --admission.cooldown;
        ++pair_stats.deferred;
        if (admission.cooldown) pair_stats.reason = COOLDOWN;
    }
    if (admission.solo) {
        /* Discard both historical observations only after reacquiring
           the writer lock. Every later growth restarts qualification. */
        admission.warm = (WarmSample){0};
        admission.after_growth = 1;
        admission.solo = 0;
    }
    admission.writer_grew = 0;
#endif
    return 1;
}

static inline int end_turn(void) {
    if (!release_file(lease)) return 0;
#if defined(_WIN32) || defined(VRAMSHIFT_LIVE)
    drop_seat();
#endif
    return 1;
}

#if defined(_WIN32) || defined(VRAMSHIFT_LIVE)
/* Called under the admission gate. The controller must permanently stop
 * scheduling this client on success. No claim of released memory and no
 * future restore. In particular this is never an escape from RETRY. */
static inline int leave_managed_turn(int owns, int active, int opaque, int recovery) {
    if (!auto_native_exit[!!owns + 2 * !!active + 4 * !!opaque + 8 * !!recovery]) return 0;
    withdraw_interest();
    if (!end_turn()) return 0;
    return 1;
}
#endif
