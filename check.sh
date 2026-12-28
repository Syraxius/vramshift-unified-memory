#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
if git rev-parse --is-inside-work-tree >/dev/null 2>&1 && [[ -n "$(git ls-files -- '*.py' '*.pyw' '*.pyi' '*.pyc' '*.ipynb')" ]]; then
    echo "Keep Python host entrypoints in their external integration." >&2
    exit 1
fi
# Local, unprivileged toolchains are optional. No changes to the login shell.
version=$(sed 's/.*:v//' lean-toolchain)
if [[ -x "$HOME/.cache/lean-local/lean-$version-linux/bin/lake" ]]; then
  export PATH="$HOME/.cache/lean-local/lean-$version-linux/bin:$PATH"
fi
if ! command -v zig >/dev/null; then
  export PATH="$HOME/.cache/nvsb-tools/zig-x86_64-linux-0.14.1:$PATH"
fi
lake build vramshift-policy VRAMShift.Transfer VRAMShift.TransferProofs VRAMShift.UnifiedProofs VRAMShift.Remote VRAMShift.Affine VRAMShift.Receipt
lake env leanchecker --verbose VRAMShift Main VRAMShift.Transfer VRAMShift.TransferProofs VRAMShift.UnifiedProofs VRAMShift.Remote VRAMShift.Affine VRAMShift.Receipt
lake env lean -DwarningAsError=true tests/Audit.lean
lake env lean -DwarningAsError=true tests/Policy.lean
lake env lean -DwarningAsError=true --run tests/Setup.lean | diff -u tests/fixtures/setup.bits -
lake env lean -DwarningAsError=true --run experiment/Eligibility.lean | diff -u experiment/eligible.h -
lake env lean -DwarningAsError=true --run experiment/Automatic.lean | diff -u experiment/automatic.h -
trace_dir=$(mktemp -d)
trap 'rm -f "$trace_dir/step" "$trace_dir/actual" && rmdir "$trace_dir"' EXIT
if command -v cc >/dev/null; then cc=(cc); else cc=(zig cc); fi
"${cc[@]}" -std=c11 -Wall -Wextra -Werror tests/handoff_stub.c -o "$trace_dir/step"
"$trace_dir/step" > "$trace_dir/actual"
lake env lean -DwarningAsError=true --run tests/Handoff.lean | diff -u - "$trace_dir/actual"
"${cc[@]}" -std=c11 -Wall -Wextra -Werror tests/checkpoint_stub.c -o "$trace_dir/step"
"$trace_dir/step" > "$trace_dir/actual"
lake env lean -DwarningAsError=true --run tests/Checkpoint.lean | diff -u - "$trace_dir/actual"
"${cc[@]}" -std=c11 -Wall -Wextra -Werror tests/phase_stub.c -o "$trace_dir/step"
"$trace_dir/step" credits > "$trace_dir/actual"
lake env lean -DwarningAsError=true --run tests/Pressure.lean | diff -u - "$trace_dir/actual"
cargo run --quiet --locked --manifest-path contracts/Cargo.toml --example receipts > "$trace_dir/actual"
lake env lean -DwarningAsError=true --run tests/Receipt.lean | diff -u - "$trace_dir/actual"
for project in contracts platform runtime maintainer; do
    cargo fmt --manifest-path "$project/Cargo.toml" --check
done
cargo test --locked --manifest-path contracts/Cargo.toml
cargo test --locked --manifest-path platform/Cargo.toml
VRAMSHIFT_TEST_LEAN=1 cargo test --locked --manifest-path runtime/Cargo.toml
cargo run --quiet --locked --manifest-path runtime/Cargo.toml --example replay_execution
VRAMSHIFT_POLICY="$PWD/.lake/build/bin/vramshift-policy" cargo test --locked --release --manifest-path maintainer/Cargo.toml -- --include-ignored
maintainer/target/release/vramshift-lab evidence
bash tests/native.sh
if [[ $# -gt 0 ]]; then
    if [[ $1 == --live && $# == 5 ]]; then
        shift
        exec maintainer/target/release/vramshift-lab pair "$@"
    fi
    echo 'Usage: ./check.sh [--live KIT LLAMA_SERVER GGUF CONTEXT]' >&2
    exit 2
fi
