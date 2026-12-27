#include <assert.h>
#include "../experiment/auto_elastic.h"

/* Independent byte accounting on small integer inputs. Exercise both
 * equality boundaries and a non-power-of-two allocation granularity. */
static void check_debits(void) {
    for (uint64_t room = 0; room <= 15; ++room)
    for (uint64_t active = 0; active <= 16; ++active)
    for (uint64_t pool = 0; pool <= 8; ++pool)
    for (uint64_t extra = 0; extra <= 12; ++extra)
    for (uint64_t n = 1; n <= 10; ++n)
    for (uint64_t unit = 1; unit <= 5; ++unit) {
        uint64_t span = n;
        while (span % unit) ++span;
        int expected = active + pool + span <= room && span <= extra;
        assert(elastic_fits(room, active, pool, auto_margin+extra, n, unit) == expected);
    }
}

int main(void) {
    check_debits();
    const uint64_t mib = 1ULL << 20, g = 2 * mib;
    uint64_t total = 24564 * mib, first = 5254 * mib;
    uint64_t room = elastic_room(total, first);
    assert(room == 18286 * mib && room + first + auto_margin == total);
    assert(!elastic_room(total, 0));
    assert(!elastic_room(auto_margin, 1));
    assert(!elastic_room(UINT64_MAX, 1));
    assert(!elastic_room(total, room));
    assert(elastic_room(total, (total-auto_margin)/2) == (total-auto_margin)/2);
    /* A fresh reader can grow beyond half VRAM. A stale peak, a pool
       reservation or a late external allocation independently veto it. */
    assert(elastic_fits(room, 14810*mib, 672*mib, 4096*mib, 50*mib, g));
    assert(!elastic_fits(room, 17018*mib, 672*mib, 1045*mib, 50*mib, g));
    assert(!elastic_fits(room, 17018*mib, 1269*mib, 4096*mib, 1, g));
    assert(!elastic_fits(room, 17018*mib, 1267*mib, 4096*mib, 1, g));
    assert(elastic_fits(room, room-g, 0, auto_margin+g, 1, g));
    assert(!elastic_fits(room, room-g, 0, auto_margin+g-1, 1, g));
    assert(!elastic_fits(room, room-g, 0, auto_margin+g, g+1, g));
    assert(!elastic_fits(room, 0, 0, total, 1, 0));
    assert(!elastic_fits(room, 0, 0, total, 0, g));
    assert(!elastic_fits(room, 0, 0, auto_margin-1, 1, g));
    assert(!elastic_fits(room, 0, 0, UINT64_MAX, UINT64_MAX, 1));
    assert(!elastic_fits(room, 0, 0, UINT64_MAX, 2, UINT64_MAX));
    assert(!elastic_fits(room, 0, 0, total, UINT64_MAX, g));
    assert(!elastic_fits(room, UINT64_MAX, 0, total, 1, g));
    assert(!elastic_fits(room, 0, UINT64_MAX, total, 1, g));
    assert(elastic_pool_fits(total, 1024*mib, 256*mib));
    assert(!elastic_pool_fits(total, 0, 512*mib));
    assert(!elastic_pool_fits(total, 0, g-1));
    assert(!elastic_pool_fits(total, 2047*mib, g));
    assert(!elastic_pool_fits(4096*mib, 341*mib, g));
    assert(!elastic_pool_fits(UINT64_MAX, UINT64_MAX, g));
    assert(elastic_hint(22000, 3620, 3620) == 3684);
    assert(!elastic_hint(22000, 3620, 54));
    assert(!elastic_hint(22000, 3620, 3621));
    assert(!elastic_hint(22000, 0, 0));
    assert(!elastic_keep(22000, 3620, 0));
    assert(!elastic_keep(22000, 3620, 22000));
    for (uint64_t i=1; i<22000; ++i) {
        uint64_t keep = elastic_keep(22000, 15000, i);
        assert(keep <= 15000 && keep*8 <= (22000-i)*7);
        assert(keep == 15000 || (keep+1)*8 > (22000-i)*7);
    }
    assert(!elastic_defer(0, 100, 100, 2000));
    assert(!elastic_defer(1, 100, 99, 2000));
    assert(elastic_defer(1, 100, 2099, 2000));
    assert(!elastic_defer(1, 100, 2100, 2000));
    assert(elastic_grace(700) == 700);
    assert(elastic_grace(UINT64_MAX) == auto_window_start * auto_window_gap_div);
    return 0;
}
