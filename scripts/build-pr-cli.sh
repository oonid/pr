#!/usr/bin/env bash
set -euo pipefail

PROJECT_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
TARGET="aarch64-linux-android"
JNI_LIB="${PROJECT_ROOT}/android/proot-engine/src/main/jniLibs/arm64-v8a/libpr-cli.so"

NDK="${PROJECT_ROOT}/build/ndk/android-ndk-r27c"
[ -x "${NDK}/toolchains/llvm/prebuilt/linux-x86_64/bin/aarch64-linux-android28-clang" ] \
    || { echo "ERROR: NDK r27c not found at ${NDK}; run scripts/build.sh first, which downloads and checks it" >&2; exit 1; }

for tool in strings readelf; do
    command -v "$tool" >/dev/null || { echo "ERROR: ${tool} not found; install binutils" >&2; exit 1; }
done

cargo_home="${CARGO_HOME:-${HOME}/.cargo}"
rust_sysroot="$(cd "$PROJECT_ROOT" && rustc --print sysroot)"
rust_commit="$(cd "$PROJECT_ROOT" && rustc -vV | sed -n 's/^commit-hash: //p')"
remap="target.${TARGET}.rustflags=['--remap-path-prefix=${cargo_home}=/cargo', '--remap-path-prefix=${rust_sysroot}=/rust', '--remap-path-prefix=${rust_sysroot}/lib/rustlib/src/rust=/rustc/${rust_commit}']"

build() {
    echo "==> Building $1"
    (cd "${PROJECT_ROOT}/src/$1" && cargo build --locked --release --target "$TARGET" --config "$remap")
}

check_alignment() {
    local align low="" rows
    rows="$(readelf -W -l "$1")" || { echo "ERROR: readelf failed on $1" >&2; return 1; }
    rows="$(printf '%s\n' "$rows" | awk '$1 == "LOAD" { print $NF }')"
    [ -n "$rows" ] || { echo "ERROR: $1 has no LOAD segments" >&2; return 1; }
    for align in $rows; do
        [ "$((align))" -ge 16384 ] || low="${low} ${align}"
    done
    [ -z "$low" ] || { echo "ERROR: $1 has LOAD alignment${low}, below 0x4000 (16 KiB pages)" >&2; return 1; }
}

build proot-integration-test
build pr-cli

check_alignment "${PROJECT_ROOT}/src/proot-integration-test/target/${TARGET}/release/proot-integration-test"
check_alignment "${PROJECT_ROOT}/src/pr-cli/target/${TARGET}/release/pr-cli"

out="${PROJECT_ROOT}/src/pr-cli/target/${TARGET}/release/pr-cli"
cp -f "$out" "$JNI_LIB"
cmp -s "$out" "$JNI_LIB" || { echo "ERROR: ${JNI_LIB} differs from ${out}" >&2; exit 1; }

leaks=$(strings "$JNI_LIB" | grep -cF -e "$cargo_home" -e "$rust_sysroot" -e "$PROJECT_ROOT" || true)
[ "$leaks" -eq 0 ] || { echo "ERROR: ${leaks} build-machine paths in ${JNI_LIB}" >&2; exit 1; }

echo "==> ${JNI_LIB} ($(du -h "$JNI_LIB" | cut -f1)), no build-machine paths, 16 KiB aligned"
