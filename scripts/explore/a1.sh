#!/usr/bin/env bash
set -u

PKG=id.or.oo.pr.engine.test
RUNNER=$PKG/androidx.test.runner.AndroidJUnitRunner
CLASS=${EXPLORE_CLASS:-id.or.oo.pr.engine.a1.A1Test}
HERE=$(cd "$(dirname "$0")/../.." && pwd)
APK="$HERE/android/proot-engine/build/outputs/apk/androidTest/debug/proot-engine-debug-androidTest.apk"
METHODS=${EXPLORE_METHODS:-"exposure busybox scratch python distroless nginx redis postgres privdrop hardlinks"}
WORK=${EXPLORE_WORK:-a1}
OUT=${1:-}
if [ -z "$OUT" ]; then
    echo "usage: scripts/explore/a1.sh <output-dir> [facts|badging|install|<method>|collect|processes|uninstall ...]" >&2
    echo "methods, in the default order: $METHODS" >&2
    exit 2
fi
shift
RUNS=${*:-facts badging install $METHODS collect processes}
mkdir -p "$OUT"
LOG=/dev/null

as_test() {
    adb shell -T "run-as $PKG $*" </dev/null
}

step() {
    local name=$1
    shift
    local start=$SECONDS
    echo "### $name" >>"$LOG"
    "$@" </dev/null >>"$LOG" 2>&1
    local rc=$?
    echo "### $name: exit=$rc seconds=$((SECONDS - start))" >>"$LOG"
    echo "  $name: exit=$rc seconds=$((SECONDS - start))"
    return $rc
}

aapt2_bin() {
    local sdk=${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}
    ls -d "$sdk"/build-tools/*/aapt2 2>/dev/null | sort -V | tail -n 1
}

run_facts() {
    step "branch and commit" git -C "$HERE" log -1 --format='%D %H'
    step "android release" adb shell getprop ro.build.version.release
    step "sdk" adb shell getprop ro.build.version.sdk
    step "abi" adb shell getprop ro.product.cpu.abi
    step "kernel" adb shell uname -r
    step "page size" adb shell getconf PAGESIZE
}

run_badging() {
    step "apk sha256" sha256sum "$APK"
    step "badging" sh -c "'$(aapt2_bin)' dump badging '$APK' | grep -E '^(package|sdkVersion|targetSdkVersion|uses-permission)'"
    step "native libraries" sh -c "unzip -l '$APK' | grep 'lib/arm64-v8a/'"
}

run_install() {
    step "install" adb install -r -t "$APK"
    step "target sdk on device" sh -c "adb shell dumpsys package $PKG | grep -E 'targetSdk|versionName' | head -n 4"
    step "clear results" as_test rm -f files/$WORK/results.jsonl
}

run_method() {
    local method=$1
    step "instrument $method" adb shell am instrument -w -r -e class "$CLASS#$method" "$RUNNER"
    grep -E '^(OK|FAILURES|Tests run|INSTRUMENTATION_CODE)|AssertionError|Exception' "$LOG" | head -n 8 | sed 's/^/    /'
}

run_collect() {
    step "results.jsonl" as_test cat files/$WORK/results.jsonl
    as_test cat files/$WORK/results.jsonl >"$OUT/results.jsonl"
    step "files" as_test ls -la files/$WORK files/usr/var/lib/pr/containers
    step "space" as_test du -sh files/usr cache
}

run_processes() {
    step "processes" sh -c "adb shell ps -A -o USER,PID,PPID,NAME | grep -E 'proot|nginx|redis|postgres' || echo none"
}

run_uninstall() {
    step "uninstall" adb uninstall "$PKG"
}

for run in $RUNS; do
    LOG="$OUT/$run.txt"
    echo "run $run -> $LOG"
    case " $METHODS " in
        *" $run "*) run_method "$run" ;;
        *) "run_$run" ;;
    esac
done
