#!/usr/bin/env bash
# The pinned distributions are ZIP containers. Extract only native tools and headers.
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p build
toolchain=$(mktemp -d)
trap 'rm -rf -- "$toolchain"' EXIT
unpack() {
    local digest=$1 url=$2
    shift 2
    curl -qfsSL --proto '=https' --retry 3 "$url" -o "$toolchain/archive.zip"
    echo "$digest  $toolchain/archive.zip" | sha256sum -c -
    unzip -q "$toolchain/archive.zip" "$@" -d "$toolchain"
}
unpack 6eb9d4d759b292c83810dbee2e9e8e3fbfbf01d864e6e9811bae711fd74e1c2f \
    https://files.pythonhosted.org/packages/9d/ef/494f128ea7ec3345850bbd75d2cb7b987006fb5601c37543e8fa83e5e3d4/ziglang-0.14.1-py3-none-manylinux_2_12_x86_64.manylinux2010_x86_64.musllinux_1_1_x86_64.whl \
    'ziglang/zig' 'ziglang/lib/*'
unpack 04604679ddca6acb96c76a7a9306282cddc16981f92e148e2dfe227078883cda \
    https://files.pythonhosted.org/packages/48/ff/45901ba952404bc6efd0a792cabefeb1ba622610108c0f5d6b7a4686f1c1/nvidia_cuda_runtime_cu12-12.3.101-py3-none-manylinux1_x86_64.whl \
    'nvidia/cuda_runtime/include/*'
chmod +x "$toolchain/ziglang/zig"
export PATH="$toolchain/ziglang:$PATH"
export CUDA_INCLUDE="$toolchain/nvidia/cuda_runtime/include"
case "${1:-all}" in
  windows) bash experiment/build_windows_tool.sh --inference ;;
  linux) bash experiment/build.sh && bash packaging/linux.sh ;;
  all) bash experiment/build.sh && bash experiment/build_windows_tool.sh --inference && bash packaging/linux.sh ;;
  *) exit 2 ;;
esac
