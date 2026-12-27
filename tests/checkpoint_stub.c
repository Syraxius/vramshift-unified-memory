#include <assert.h>
#include <stdio.h>
#include "../experiment/checkpoint.h"

int main(void) {
    for (unsigned p = CP_DRAIN; p <= CP_RECOVER; ++p)
        for (unsigned s = CP_RUNNING; s <= CP_ENDED; ++s)
            for (int owner = 0; owner < 2; ++owner)
                for (int ack = 0; ack < 2; ++ack)
                    printf("%u\n", (unsigned)checkpoint_step(p, s, owner, ack));
    assert(checkpoint_step((CheckpointPhase)-1, CP_PARKED, 1, 1) == CP_HOLD);
    assert(checkpoint_step(CP_RECOVER, (CheckpointState)5, 1, 1) == CP_HOLD);
}
