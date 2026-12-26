#!/usr/bin/env bash
# Runs the tests of wstack-view on this machine's NVIDIA card. CI has none, so they are run before a
# release that touches the program at the card.
#
# A machine that is only used for computing has the driver without its graphics part. That one is
# unpacked then, in exactly the driver's version, beside the build; nothing is installed.
set -euo pipefail
cd "$(dirname "$0")/.."

version=$(cat /sys/module/nvidia/version)
if ! ldconfig -p | grep libEGL_nvidia.so.0 >/dev/null; then
  driver=$PWD/target/nvidia-$version
  if [ ! -e "$driver/icd.json" ]; then
    mkdir -p "$driver"
    package=$(apt-cache madison "libnvidia-gl-${version%%.*}" | awk -v v="$version-" 'index($3, v) == 1 {print $3; exit}')
    (cd "$driver" && apt-get download "libnvidia-gl-${version%%.*}=$package" && dpkg-deb -x ./*.deb .)
    # Without a screen the driver is in the library for EGL.
    printf '{"file_format_version": "1.0.1", "ICD": {"library_path": "libEGL_nvidia.so.0", "api_version": "1.4.312"}}\n' >"$driver/icd.json"
  fi
  export LD_LIBRARY_PATH="$driver/usr/lib/x86_64-linux-gnu" VK_DRIVER_FILES="$driver/icd.json"
fi
# One at a time: a card has few encoders, and they measure.
RUSTFLAGS="--cfg on_card" CARGO_TARGET_DIR=target/card \
  cargo test --locked -p wstack-view --all-features --test card -- --test-threads 1 "$@"
