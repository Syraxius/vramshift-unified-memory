/* Cold-start sharing. Reading an OFD lock is only a hint about the
 * owner's extent. Both mirrored, disjoint locks must actually be ours
 * before we join. No NVML or CUDA initialization from the loader. */
#pragma once
static int owner_extent(const char *leaf, struct flock *extent) {
    int fd = open_auto_file(leaf, 0);
    if (fd < 0) return 0;
    *extent = (struct flock){ .l_type = F_WRLCK, .l_whence = SEEK_SET };
    int ok = !fcntl(fd, F_OFD_GETLK, extent) && extent->l_type == F_WRLCK &&
             extent->l_pid == -1 && extent->l_len > 0;
    close(fd);
    return ok;
}

static uint64_t elastic_total;
static uint64_t elastic_reservation(void) {
    struct flock forward, reverse;
    if (!owner_extent("budget-forward", &forward) || forward.l_start ||
        !owner_extent("budget-reverse", &reverse) || reverse.l_start <= 0 ||
        forward.l_len != reverse.l_len) return 0;
    uint64_t peak = forward.l_len, room = reverse.l_start;
    if (peak > INT64_MAX - auto_margin || room > INT64_MAX - auto_margin - peak) return 0;
    uint64_t total = peak + room + auto_margin;
    if (elastic_room(total, peak) != room || !reserve_pair(&budget_locks, 2, total, room))
        return 0;
    elastic_total = total;
    return room;
}

/* Count the snapshot as an active call while outside the mutex. A second
 * allocation can only decrease the remaining credit. A capture, unknown
 * size or failed observation takes the ordinary consolidation path. */
static int elastic_charge(uint64_t n) {
    if (!n || !admission.elastic || admission.seat != 2 || admission.solo ||
        admission.capture_held || !ready || pinned || captures || requested) return 0;
    int (*info)(P, P) = api[I_cuMemGetInfo_v2].target;
    if (!info) return 0;
    size_t free_now = 0, total = 0;
    ++calls;
    pthread_mutex_unlock(&gate);
    int rc = info(&free_now, &total);
    pthread_mutex_lock(&gate);
    --calls;
    if (rc || pinned || captures || admission.capture_held || requested ||
        admission.seat != 2 || admission.solo || total < elastic_total ||
        !elastic_fits(admission.elastic, 0, 0, free_now, n, auto_scratch_quantum)) return 0;
    uint64_t unit = auto_scratch_quantum;
    admission.elastic -= ((n + unit - 1) / unit) * unit;
    return 1;
}
