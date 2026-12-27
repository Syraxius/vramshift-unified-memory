#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
stage=$work/vramshift-linux-x64
mkdir -p "$stage"/{build,notices}
lean_path=$(dirname "$(dirname "$(realpath "$(command -v lean)")")")
if command -v elan >/dev/null && elan which lean >/dev/null 2>&1; then
  lean_path=$(dirname "$(dirname "$(elan which lean)")")
fi
cargo build --release --locked --manifest-path maintainer/Cargo.toml
labtool=maintainer/target/release/vramshift-lab
"$labtool" notices x86_64-unknown-linux-gnu "$stage/notices/desktop.json"
cp "$lean_path"/{LICENSE,LICENSES} "$stage/notices/"
cp LICENSE NOTICE "$stage/"
cp packaging/licenses/runtime.md "$stage/notices/"
cp .lake/build/bin/vramshift-policy build/libnvsb.so "$stage/build/"
cc -O2 -fPIC -shared -Wall -Werror experiment/linux_activity.c -ldl -o "$stage/build/activity.so"
cc -O2 -fPIC -shared -pthread -Wall -Werror experiment/linux_allocator.c -ldl -o "$stage/build/allocator.so"
cc -O2 -fPIC -shared -pthread -Wall -Werror experiment/linux_managed.c -ldl -o "$stage/build/managed.so"
bash packaging/worker-id.sh linux > "$stage/build/worker.id"
cc -O2 -fPIC -shared -pthread -Wall -Wextra -Werror -DVRAMSHIFT_WORKER_ID=\"$(cat "$stage/build/worker.id")\" experiment/auto_linux.c -ldl -o "$stage/build/vramshift-auto.so"
for location in x86_64-linux-gnu lib64 lib; do
    case "$location" in
        x86_64-linux-gnu) driver=/lib/x86_64-linux-gnu/libcuda.so.1 ;;
        *) driver="/usr/$location/libcuda.so.1" ;;
    esac
    bash packaging/linux-gate.sh "$stage/build/cuda/$location" "$driver"
done
cp "${DESKTOP_EXE:-desktop/src-tauri/target/release/vramshift-desktop}" "$stage/VRAMShift"
cargo build --release --locked --manifest-path runtime/Cargo.toml
cp runtime/target/release/vramshiftctl "$stage/"
install -m 755 packaging/vramshift-run "$stage/vramshift-run"
for command in check install; do
    cat > "$stage/$command" <<'SH'
#!/bin/sh
exec "$(dirname "$0")/vramshiftctl" "$(basename "$0")" "$@"
SH
    chmod +x "$stage/$command"
done
rev=$(git rev-parse HEAD)
if [[ -n $(git status --porcelain) ]]; then rev="$rev-dirty"; fi
"$labtool" manifest "$stage" "$rev"
"$stage/check"
"$labtool" smoke "$stage"
"$labtool" drivers "$stage"
XDG_CONFIG_HOME="$work/test-profile" "$stage/VRAMShift" --check-controller
tar -czf build/vramshift-linux-x64.tar.gz -C "$work" vramshift-linux-x64
(cd build && sha256sum vramshift-linux-x64.tar.gz > vramshift-linux-x64.tar.gz.sha256)
bash packaging/deb.sh "$stage" build/vramshift-linux-amd64.deb
