/* Differential verification of the actual planner against enumeration.
   This oracle deliberately does not use the dynamic program. */
#include <assert.h>
#include <stdint.h>
#include <stdio.h>
#include "../experiment/cover.h"
#include "../experiment/execution.h"
#include "../experiment/pressure_policy.h"
#include "../experiment/auto_window_policy.h"

static void check_plan(const unsigned *weights, unsigned n, unsigned cap) {
    static CoverPlan plan;
    cover_start(&plan,cap);
    unsigned width=0;
    for (unsigned i=0; i<n; i++) {
        cover_add(&plan,weights[i],i);
        if (weights[i]>width) width=weights[i];
    }
    unsigned costs[33], possible[33] = {0};
    memset(costs,0xff,sizeof costs);
    for (unsigned set=0; set < (1u<<n); set++) {
        unsigned total=0, count=0;
        for (unsigned k=0; k<n; k++) if (set & (1u<<k)) {
            total += weights[k];
            count++;
        }
        if (total > cap || count > costs[total]) continue;
        if (count < costs[total]) possible[total]=0;
        costs[total] = count;
        possible[total] |= set;
    }
    for (unsigned need=0; need<=cap+1; need++) {
        CoverChoice got = cover_pick(&plan, need);
        unsigned best=0;
        if (need) {
            for (unsigned q=1; q<=cap; q++) {
                if (costs[q] != UINT_MAX && (best<need || costs[q]<costs[best])) best=q;
            }
        }
        assert(got.units==best && got.moves==costs[best]);
        if (best) assert(got.row<n && (possible[best] & (1u<<got.row)));
        if (need && best>=need) {
            assert(best-need<width);
            /* At the crossover price of Cover.least_work no other
             * reachable volume can achieve a strictly lower cost. */
            unsigned fixed=best-need;
            for (unsigned q=need; q<=cap; q++) {
                if (costs[q]!=UINT_MAX)
                    assert(got.moves*fixed+best<=costs[q]*fixed+q);
            }
        }
    }
}

int main(void) {
    const uint64_t mib = 1ull<<20, total=25756696576ull;
    uint64_t reserve = total-(window_limit(total)<<20);
    assert(reserve==2457*mib+mib/2 && reserve>=2076*mib);
    assert(window_low(reserve-1,total) && !window_low(reserve,total));
    assert(pressure_budget(reserve,1061*mib)==reserve-1061*mib+1024*mib);
    /* A backend with no relocation support may consolidate at most
     * once. A fresh sufficient reading stops even a full backend. */
    unsigned limited=CONSOLIDATE, full=CONSOLIDATE|RECALL|RELOCATE;
    assert(next_query(&limited,1)==CONSOLIDATE && next_query(&limited,1)==REPORT);
    assert(next_query(&full,1)==CONSOLIDATE && next_query(&full,0)==REPORT);
    assert(full==(RECALL|RELOCATE));
    for (int i=0; i<16; i++) {
        int a=i&1,b=(i>>1)&1,c=(i>>2)&1,d=i>>3;
        assert(authority(a,b,c,d)==(a&&!d&&b!=c ? b ? RELEASE_OWNER : OPEN_OWNER : HOLD));
        assert(needs_funding(a,b,c,d)==((a&&!d)||(b&&c)));
        assert(may_move(a,b,c,d)==(i==15));
        assert(pressure_allowed(a,b,c,d)==(i==15));
        assert(pressure_verified(a,b,c,d)==(i==15));
        unsigned pending = i>>1;
        int last=0;
        for (int k=0; k<4; k++) {
            unsigned before=pending;
            int step=next_query(&pending,a);
            if (!step) {assert(!a || !pending); break;}
            assert(k<3 && step>last && (before & step) && !(pending & step));
            last=step;
        }
    }
    for (unsigned i=0;i<128;++i) {
        int urgent = i&1, interested=i&2, elapsed=i&4, idle=i&8;
        int probe=i&16, sampling=i&32, drained=i&64;
        assert(switch_due(urgent,interested,elapsed,idle,probe,sampling,drained)==
            (urgent ? elapsed || idle || drained : probe || (!sampling && interested && idle)));
    }
    assert(!pressure_credit(1024,512,UINT64_MAX,UINT64_MAX));
    assert(pressure_credit(1024,112,900,600)==150);
    assert(!pressure_promotable(4096,1,2,1000));
    assert(!pressure_promotable(4096,4096,0,1000));
    assert(pressure_budget(UINT64_MAX,0)==UINT64_MAX);
    assert(pressure_budget(1024,1024)==0);
    assert(pressure_return_due(100,100+(32u<<20),98));
    assert(!pressure_return_due(100,100+(31u<<20),100));
    /* Greedy chooses 7+4. The optimum is 6+4. */
    check_plan((unsigned[]){7,6,4},3,11);
    unsigned w[10];
    for(unsigned i=0;i<4096;i++) {
        for(unsigned j=0;j<6;j++) w[j]=1+((i>>(2*j))&3);
        check_plan(w,6,24);
    }
    uint32_t seed = 991;
    for(unsigned i=0;i<500;i++) {
        for(unsigned j=0;j<10;j++) {
            seed=1664525u*seed+1013904223u;
            w[j]=1+((seed>>24)%29);
        }
        check_plan(w,10,i%33);
    }
    static CoverPlan plan;
    cover_start(&plan,UINT64_MAX);
    assert(plan.credit == COVER_LIMIT);
    cover_add(&plan,UINT64_MAX,1);
    cover_add(&plan,1,UINT16_MAX);
    cover_add(&plan,0,0);
    assert(!cover_pick(&plan,1).units);
    cover_add(&plan,COVER_LIMIT,9);
    assert(cover_pick(&plan,UINT64_MAX).units==COVER_LIMIT);
    return 0;
}
