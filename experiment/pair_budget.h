/* Nonblocking, process-lifetime budget locks. Included by auto_native.h
 * after the platform file operations. Never wait here or convert a lock.
 * No on-disk numeric state can grant permission to run. */
#pragma once
typedef struct {
    AutoFile guard[2], extent[2];
} PairLocks;
#define NO_FILE ((AutoFile)-1)
#define EMPTY_PAIR { {NO_FILE, NO_FILE}, {NO_FILE, NO_FILE} }

static void close_pair(PairLocks *p) {
    for (int i = 0; i < 2; ++i) {
        if (FILE_OK(p->extent[i])) AUTO_CLOSE(p->extent[i]);
        if (FILE_OK(p->guard[i])) AUTO_CLOSE(p->guard[i]);
    }
    *p = (PairLocks)EMPTY_PAIR;
}

/* Older workers take one or both locks exclusively. Take BOTH shared
 * before using the new pair of seats. This also protects mixed launches
 * where only one application opted in. */
static int guard_pair(PairLocks *p) {
    p->guard[0] = AUTO_OPEN("resident-a");
    p->guard[1] = AUTO_OPEN("resident-b");
    return FILE_OK(p->guard[0]) && FILE_OK(p->guard[1]) &&
        acquire(p->guard[0], 0, 0) && acquire(p->guard[1], 0, 0);
}

static int lock_extent(AutoFile f, uint64_t offset, uint64_t length) {
    if (!FILE_OK(f) || !length || length > INT64_MAX || offset > INT64_MAX - length) return 0;
#ifdef _WIN32
    OVERLAPPED pos = {0};
    pos.Offset = (DWORD)offset;
    pos.OffsetHigh = (DWORD)(offset >> 32);
    return LockFileEx(f, LOCKFILE_FAIL_IMMEDIATELY | LOCKFILE_EXCLUSIVE_LOCK,
        0, (DWORD)length, (DWORD)(length >> 32), &pos) != 0;
#elif defined(F_OFD_SETLK)
    /* POSIX process locks would disappear if another thread closed an
       unrelated descriptor to the inode. Require OFD lifetime instead. */
    struct flock region = { .l_type = F_WRLCK, .l_whence = SEEK_SET,
        .l_start = (off_t)offset, .l_len = (off_t)length };
    return fcntl(f, F_OFD_SETLK, &region) == 0;
#else
    (void)offset;
    return 0;
#endif
}

/* Seat A grows from the left on one file and from the right on the
 * other. B does the reverse. BOTH grants are necessary even for one
 * reader. See PairBudget.mirrored for unequal capacity observations. */
static int reserve_pair(PairLocks *p, int seat, uint64_t total, uint64_t bytes) {
    if (seat < 1 || seat > 2 || !bytes || total > INT64_MAX ||
        total < auto_margin || bytes > total - auto_margin ||
        FILE_OK(p->extent[0]) || FILE_OK(p->extent[1])) return 0;
    uint64_t right = total - auto_margin - bytes;
    p->extent[0] = AUTO_OPEN("budget-forward");
    p->extent[1] = AUTO_OPEN("budget-reverse");
    return lock_extent(p->extent[0], seat == 1 ? 0 : right, bytes) &&
           lock_extent(p->extent[1], seat == 2 ? 0 : right, bytes);
}
