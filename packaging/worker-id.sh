#!/usr/bin/env bash
# Digest of native sources and the platform build recipe. Exact packaged
# bytes are independently verified by the signed release manifest.
set -euo pipefail
cd "$(dirname "$0")/.."
export LC_ALL=C
case "$1" in
    linux) recipe=(packaging/linux.sh packaging/linux-gate.sh) ;;
    windows) recipe=(experiment/build_windows_tool.sh) ;;
    *) exit 2 ;;
esac
sha256sum experiment/*.{c,h,inc} "${recipe[@]}" | sha256sum | cut -d' ' -f1
