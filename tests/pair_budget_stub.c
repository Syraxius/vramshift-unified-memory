/* The same interval tests run on NTFS and Linux. Use a private test
 * directory, never the user's active reservation files. */
#define _GNU_SOURCE
#include <stdint.h>
#undef NDEBUG
#include <assert.h>
#include "../experiment/automatic.h"
#ifdef _WIN32
#include <windows.h>
typedef HANDLE AutoFile;
#define AUTO_OPEN(name) CreateFileW(L##name, GENERIC_READ | GENERIC_WRITE, \
    FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL, OPEN_ALWAYS, 0, NULL)
#define FILE_OK(f) ((f) && (f) != INVALID_HANDLE_VALUE)
#define AUTO_CLOSE CloseHandle
static int acquire(HANDLE f, int exclusive, int wait) {
    OVERLAPPED offset = {0};
    return LockFileEx(f, (exclusive ? LOCKFILE_EXCLUSIVE_LOCK : 0) |
        (wait ? 0 : LOCKFILE_FAIL_IMMEDIATELY), 0, 1, 0, &offset) != 0;
}
#else
#include <fcntl.h>
#include <unistd.h>
#include <sys/file.h>
#include <sys/wait.h>
typedef int AutoFile;
#define AUTO_OPEN(name) open(name, O_RDWR | O_CREAT | O_CLOEXEC, 0600)
#define FILE_OK(f) ((f) >= 0)
#define AUTO_CLOSE close
static int acquire(int f, int exclusive, int wait) {
    return !flock(f,(exclusive ? LOCK_EX : LOCK_SH) | (wait ? 0 : LOCK_NB));
}
#endif
#include "../experiment/pair_budget.h"
#include "../experiment/auto_elastic.h"

static void check(uint64_t ta, uint64_t tb, uint64_t a, uint64_t b) {
    PairLocks x = EMPTY_PAIR, y = EMPTY_PAIR;
    assert(guard_pair(&x) && guard_pair(&y));
    assert(reserve_pair(&x, 1, ta + auto_margin, a));
    assert(!reserve_pair(&x, 1, ta + auto_margin, 1));
    assert(reserve_pair(&y, 2, tb + auto_margin, b) == (a + b <= ta && a + b <= tb));
    close_pair(&y);
    close_pair(&x);
    assert(reserve_pair(&y, 2, tb + auto_margin, b));
    assert(reserve_pair(&x, 1, ta + auto_margin, a) == (a + b <= ta && a + b <= tb));
    close_pair(&x);
    close_pair(&y);
}

int main(void) {
    const uint64_t g = 1ull << 30;
    check(7*g, 7*g, 5*g, 2*g);
    check(7*g, 7*g, 5*g, 2*g+1);
    check(20*g, 22*g, 17*g, 4*g);
    check(22*g, 20*g, 17*g, 4*g);
    check(21*g, 21*g, 14*g, 7*g);
    /* One stale byte must fail in either orientation, including above
       the 32-bit offset boundary used by the Windows range locks. */
    uint64_t bill = 5*g+65, room = elastic_room(24*g, bill);
    assert(room == 18*g-65);
    check(23*g, 23*g, bill, room);
    check(23*g, 23*g, bill+1, room);
    check(23*g-1, 23*g, bill, room);
    check(23*g, 23*g-1, bill, room);
    for (int a = 1; a <= 9; ++a) for (int b = 1; b <= 11; ++b) check(9, 11, a, b);
    PairLocks x = EMPTY_PAIR;
    assert(!reserve_pair(&x, 0, 8*g, 1) && !reserve_pair(&x, 3, 8*g, 1));
    assert(!reserve_pair(&x, 1, 8*g, 0) && !reserve_pair(&x, 1, 0, 1));
    assert(!reserve_pair(&x, 1, UINT64_MAX, 1));
    assert(!reserve_pair(&x, 2, 8*g, 7*g+1));
    AutoFile old = AUTO_OPEN("resident-b");
    assert(FILE_OK(old) && acquire(old, 1, 0) && !guard_pair(&x));
    close_pair(&x);
    AUTO_CLOSE(old);
    old = AUTO_OPEN("resident-a");
    assert(guard_pair(&x) && !acquire(old, 1, 0));
    close_pair(&x);
    assert(acquire(old, 1, 0));
    AUTO_CLOSE(old);
#ifndef _WIN32
    pid_t child = fork();
    assert(child >= 0);
    if (!child) {
        assert(guard_pair(&x) && reserve_pair(&x, 1, 8*g, 7*g));
        _exit(0); /* no release path */
    }
    int status;
    assert(waitpid(child, &status, 0) == child && WIFEXITED(status) && !WEXITSTATUS(status));
    assert(guard_pair(&x) && reserve_pair(&x, 2, 8*g, 7*g));
    close_pair(&x);
#endif
}
