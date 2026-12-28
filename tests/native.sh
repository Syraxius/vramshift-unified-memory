#!/usr/bin/env bash
# Exercise only the disposable fake driver, including hostile returns from its ABI.
set -euo pipefail
cd "$(dirname "$0")/.."
# The Linux worker deliberately declines UID 0. The CI build container
# runs as root, so run the fake CUDA clients as an ordinary user there.
if (( EUID == 0 )); then
    exec runuser -u nobody -- env TMPDIR=/tmp bash tests/native.sh
fi
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
unset VRAMSHIFT_RECALL VRAMSHIFT_PHASES VRAMSHIFT_ELASTIC VRAMSHIFT_ADAPTIVE LD_PRELOAD CUDA_INJECTION64_PATH NVSB_ACTIVITY_FD
compile_fixture(){ cc -std=gnu11 -O2 -Wall -Wextra -Werror "$@"; }
for src in tests/*_stub.c; do
    case $src in *handoff*|*checkpoint*|*managed*|*slot*) continue;; esac
    echo "Testing $src"
    compile_fixture "$src" -pthread -ldl -o "$work/stub"
    (cd "$work"; timeout 12 ./stub)
done
compile_fixture experiment/auto_dispatch.c -pthread -ldl -o "$work/dispatch"
compile_fixture -shared -fPIC -Wl,-Bsymbolic-functions tests/auto_driver.c -ldl -o "$work/fake.so"
bash packaging/linux-gate.sh "$work/gate" "$work/fake.so"
ln -s "$work/fake.so" "$work/gate/libnvidia-ml.so.1"
compile_fixture tests/fixtures/auto_client.c -ldl -pthread -o "$work/client"
for case in RETRY BUSY DENIED FALSE_SUCCESS ENDED FUTURE UNKNOWN_STATE WARM WARM_ERROR NO_MONITOR IDLE IDLE_WIDE IDLE_FIXED IDLE_DRIFT IDLE_BUSY JOIN JOIN_DRIFT JOIN_ACTIVE JOIN_ACTIVE_DRIFT JOIN_LOCK_BUSY JOIN_ACTIVE_LATE JOIN_ACTIVE_CANCEL JOIN_ACTIVE_PRESSURE; do
    echo "Testing $case"
    dir="$work/$case/vramshift-auto"
    mkdir -p -m 700 "$dir"
    lib="$work/gate/libcuda.so.1"
    printf %s "$lib" > "$dir/enabled"
    : > "$dir/rules"
    ( cd "$dir"
      if [[ $case == IDLE* ]]; then export TEST_CLEAN_RESTORE=1; fi
      if [[ $case == IDLE_WIDE ]]; then export VRAMSHIFT_ADAPTIVE=1; fi
      timeout 15 env "TEST_$case=1" XDG_CONFIG_HOME="$work/$case" CUDA_INJECTION64_PATH="$lib" LD_LIBRARY_PATH="$work/gate" "$work/client" "$case" )
done
compile_fixture tests/fixtures/managed_client.c -ldl -o "$work/managed"
cc -std=gnu11 -O2 -Wall -Werror -shared -fPIC tests/managed_stub.c -o "$work/libcuda.so.1"
cc -std=gnu11 -O2 -Wall -Werror -shared -fPIC experiment/linux_managed.c -pthread -ldl -o "$work/managed.so"
for case in OK LIMITED MANY FAIL_SYNC OPEN; do
    : > "$work/page"; truncate -s 16 "$work/page"
    timeout 8 env "$case=1" NVSB_ACTIVITY_PORT=30002 NVSB_ACTIVITY_FD=8 LD_PRELOAD="$work/managed.so" LD_LIBRARY_PATH="$work" "$work/managed" 8<>"$work/page" 9<>"$work/page"
done
