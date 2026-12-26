#include <assert.h>
#include <stdio.h>
#include "../experiment/handoff.h"

int main(void) {
    for (unsigned p=0; p<HS_COUNT; p++)
        for (unsigned r=0; r<HR_COUNT; r++)
            for (unsigned i=12; i<=14; i++)
                for (unsigned e=6; e<=9; e++) {
                    Handoff s = {(HandPhase)p,13,7};
                    Decision d = {decide_turn(s).action,i,e};
                    if (commit_turn(&s,d,(HandReceipt)r)) {
                        printf("%u %u %u %u\n",d.action,s.phase,(unsigned)s.serial,(unsigned)s.epoch);
                        assert(!commit_turn(&s,d,(HandReceipt)r));
                    } else {
                        assert(s.phase==p && s.serial==13 && s.epoch==7);
                        puts("-");
                    }
                }
    Handoff s = {0};
    const HandReceipt path[] = {HR_ACQUIRED, HR_PRESSURE, HR_RESTORED, HR_OPENED,
        HR_DRAINED, HR_COPIED, HR_UNMAPPED, HR_RELEASED};
    for (unsigned i=0; i<sizeof path/sizeof *path; i++) {
        Decision d = decide_turn(s);
        if (i<7) assert(!commit_turn(&s,d,HR_RELEASED));
        if (i==2) assert(!commit_turn(&s,d,HR_OPENED) && d.epoch==2);
        assert(commit_turn(&s,d,path[i]));
    }
    assert(s.phase==HS_IDLE && s.epoch==2);
    s = (Handoff){HS_RETRY,1,UINT64_MAX};
    assert(!commit_turn(&s,decide_turn(s),HR_RESTORED));
    s = (Handoff){HS_HELD,UINT64_MAX,1};
    assert(!commit_turn(&s,decide_turn(s),HR_CANCELLED));
}
