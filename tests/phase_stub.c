/* Exercise the generated tables through the native call convention. */
#include <assert.h>
#include <stdio.h>
#include "../experiment/phase_policy.h"

int main(int argc, char **argv) {
    (void)argv;
    if (argc > 1) {
        /* Same transitions as Pressure.lean, including repayment,
         * fractional credit, a backward clock and a very long idle. */
        WaitBudget w = {0};
        uint64_t now = 1;
        const uint64_t spans[] = {0,1,124,125,169,170,2800,4000,511999,512000,UINT64_MAX/2};
        const uint64_t sizes[] = {1,170,4000,24000,UINT64_MAX};
        for (unsigned i=0; i<sizeof spans/sizeof *spans; ++i) {
            now+=spans[i];
            for (unsigned j=0; j<sizeof sizes/sizeof *sizes; ++j) {
                for (int quiet=1; quiet>=0; --quiet) {
                    uint64_t paid=phase_spend(&w,now,sizes[j],quiet);
                    printf("%llu %llu\n",(unsigned long long)paid,(unsigned long long)w.spent);
                    assert(!phase_spend(&w,now-1,100,quiet));
                }
            }
        }
        return 0;
    }
    for (int mask = 0; mask < 16; ++mask) {
        int a = mask & 1, b = mask & 2, c = mask & 4, d = mask & 8;
        assert(phase_pace(a,b,c,d) == (mask == 15));
        assert(phase_stage(a,b,c,d) == (mask == 15));
        assert(phase_probe(a,b,c,d) == (mask == 9));
    }
    for (unsigned mine = 1; mine <= 3; mine++)
        for (unsigned peer = 1; peer <= 3; peer++) {
            assert(phase_lower(mine, peer, 0) == (mine < peer));
            assert(phase_lower(mine, peer, 1) == (mine <= peer));
            assert(!(phase_lower(mine, peer, 0) && phase_lower(peer, mine, 0)));
        }
    assert(!phase_lower(2, UINT64_MAX, 1) && !phase_lower(0, 1, 0));
    assert(!phase_recent(1, 0, 2) && !phase_recent(1, 2, 2));
    assert(phase_recent(UINT64_MAX, UINT64_MAX - 1, 2));
    assert(!phase_recent(UINT64_MAX, UINT64_MAX - 2, 2));
    WaitBudget w = {0};
    assert(!phase_bill(&w, 0, 7) && !phase_bill(&w, 1, 0));
    uint64_t start = 50, billed = 0;
    for (unsigned i = 0; i < 400; i++) {
        uint64_t n = phase_bill(&w, start + i, i % 2 ? PH_SLICE : PH_UPLOAD_WAIT);
        billed += n;
        assert(w.spent == billed && billed <= PH_LIMIT);
    }
    assert(billed == PH_LIMIT && !phase_bill(&w, start + 400, UINT64_MAX));
    assert(phase_bill(&w, start + PH_PERIOD, 20) == 20);
    assert(!phase_bill(&w, start, 1));
    assert(phase_bill(&w, start + 2 * PH_PERIOD - 1, UINT64_MAX) == 1);
    assert(phase_bill(&w, UINT64_MAX, UINT64_MAX) == PH_LIMIT);
    WaitBudget lead = {0};
    assert(phase_spend(&lead, start, UINT64_MAX, 1) == 12000);
    assert(!phase_spend(&lead, start, 1, 1));
    assert(phase_spend(&lead, start, UINT64_MAX, 0) == 446464 - 12000);
    assert(!phase_spend(&lead, start - 1, 4000, 0));
    assert(phase_spend(&lead, start + 125, 4000, 0) == 109);
    assert(!phase_spend(&lead, start + 125, 1, 0));
    assert(phase_spend(&lead, UINT64_MAX, UINT64_MAX, 0) == 446464);
    assert(lead.spent == PH_CAP);
    PhaseAverage a = {0}, b = {0};
    phase_sample(&a, 0);
    phase_sample(&a, 1000001);
    assert(!a.seen);
    for (int i = 0; i < 4; ++i) phase_sample(&a, 100);
    for (int i = 0; i < 3; ++i) phase_sample(&b, 115);
    assert(!phase_interference(a, b));
    phase_sample(&b, 119);
    assert(phase_interference(a, b));
    for (int i = 0; i < 300; ++i) phase_sample(&b, 100);
    assert(b.seen == 255 && !phase_interference(a, b));
    assert(phase_value(128, 128, 64, 100, 200, 1) == 1250);
    assert(phase_value(128, 128, 64, 100, 200, 99) == 2000);
    assert(!phase_value(UINT64_MAX, 1, 1, 1, 1, 1));
    assert(!phase_value(1, 1, 2, 1, 1, 1) && !phase_value(1, 2, 1, 1, 1, 1));
    assert(phase_value(1ull<<42, 1ull<<42, 1ull<<42, 1000000, 1000000, 4) == 16000000);
    return 0;
}
