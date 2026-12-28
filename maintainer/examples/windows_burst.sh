#!/usr/bin/env bash
# Reconstruct the two disposable workers in experiment 61. Only run host
# fixtures. No installation, automatic sharing or access to a GPU.
set -euo pipefail
export LC_ALL=C
cd "$(dirname "$0")/../.."
revision=4916fa4ca1e6a7267f8d7737e7258bc888d30490
mkdir -p build
work=$(mktemp -d build/burst.XXXXXXXX)
cd "$work"
mkdir immediate
git -C ../.. archive "$revision" experiment tests/phase{,_windows}_stub.c | tar -x -C immediate

# Keep the ordinary worker source untouched and identify each variant
# by the same lab digest used for the observed DLLs.
verify_variant() (
    cd "$1"
    id=$(cat experiment/{live_windows.c,*.h} | sha256sum | cut -d' ' -f1)
    if [[ $id != "$2" ]]; then
        echo "Unexpected worker inputs for $1: $id" >&2
        exit 1
    fi
    for test in phase_stub phase_windows_stub; do
        cc -std=gnu11 -O2 -Wall -Wextra -Werror "tests/$test.c" -pthread -ldl -o "$test"
        timeout 12 "./$test"
    done
    echo "$1 $id"
)

sed -i 's/PH_SLICE = 16000, PH_PERIOD = 250000, PH_LIMIT = 218000/PH_SLICE = 4000, PH_PERIOD = 4000000, PH_LIMIT = 3488000/' immediate/experiment/phase_policy.h
sed -i 's/PH_QUIET : 35000/PH_QUIET : 60000/' immediate/experiment/phase_windows.h
verify_variant immediate 419ff6ceeb5b817c41298692a5f845eaf49f4fff60df3e004d6aacb21068a4c5
cp -R immediate completed

# Publish the high-priority hint only after two observed graph completions
# close together in the same peer generation.
sed -i '
/uint64_t generation, peer, marker_at, claim, last_sample, last_compute;/a\
    uint64_t completed_graph;
/else if (ph.marker_shape && phase_recent(now, ph.marker_at, PH_STALE)) {/a\
        if (ph.priority == 3) {\
            if (phase_recent(now, ph.completed_graph, PH_STALE))\
                InterlockedExchange64(&ph.me->compute, now);\
            ph.completed_graph = now;\
        }
/ph.peer = peer;/a\
        ph.completed_graph = 0;\
        if (ph.priority == 3) InterlockedExchange64(&ph.me->compute, 0);
s/^        InterlockedExchange64(\&ph.me->compute, now);$/        if (ph.priority != 3) InterlockedExchange64(\&ph.me->compute, now);/
' completed/experiment/phase_windows.h
verify_variant completed 792e476e371157cc2831a08c1c8f0544c2aa30de9a95fdf792d352ce0b7b2983

cd completed
cat > tests/completed.c <<'END'
#define main base_main
#include "phase_windows_stub.c"
#undef main
static void high_graph(void) {
    assert(phase_before(PH_GRAPH,3,0));
    phase_after(1,PH_GRAPH,3,0x1234,0);
}
int main(void) {
    reset(PH_DRIVER);
    ph.priority = 3;
    ph.other->priority = 2;
    high_graph();
    assert(!ph.me->compute);
    query = CUDA_ERROR_NOT_READY;
    now+=5000;
    high_graph();
    assert(!ph.me->compute && !ph.completed_graph);
    query = 0;
    now+=5000;
    high_graph();
    assert(!ph.me->compute && ph.completed_graph==now);
    now+=5000;
    high_graph();
    assert(phase_read(&ph.me->compute) == now && !phase_yields);
    now+=5000;
    handoff();
    high_graph();
    assert(!ph.me->compute && !ph.completed_graph);
    now+=5000;
    high_graph();
    assert(!ph.me->compute && ph.completed_graph==now);
    now+=PH_STALE;
    high_graph();
    now+=5000;
    high_graph();
    assert(!ph.me->compute);
    return 0;
}
END
cc -std=gnu11 -Wall -Wextra -Werror -O2 tests/completed.c -pthread -ldl -o pulse
timeout 12 ./pulse
echo "Host fixtures passed. Sources in $work"
