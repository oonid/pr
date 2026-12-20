#!/usr/bin/env bash
set -u

PKG=id.or.oo.pr.engine.test
SERVICE=$PKG/id.or.oo.pr.engine.c1.ProbeService
ACTIVITY=$PKG/id.or.oo.pr.engine.c1.ProbeActivity
ACTION=id.or.oo.pr.engine.c1
SCENARIOS=nginx,tree,short,pty,lock,pidfd
PORT=8083
HERE=$(cd "$(dirname "$0")/../.." && pwd)
APK="$HERE/android/proot-engine/build/outputs/apk/androidTest/debug/proot-engine-debug-androidTest.apk"
PATHS="none kill-guest kill-tracer stop-service background kill-app force-stop"
OUT=${1:-}
if [ -z "$OUT" ]; then
    echo "usage: scripts/explore/c1.sh <output-dir> <command> [argument]" >&2
    echo "commands: facts badging install cycle <path> begin <label> end <label> snapshot <label> cleanup collect uninstall" >&2
    echo "paths for cycle: $PATHS" >&2
    exit 2
fi
shift
COMMAND=${1:-}
ARG=${2:-}
mkdir -p "$OUT"
LOG="$OUT/${COMMAND}${ARG:+-$ARG}.txt"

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
    echo "  $name: exit=$rc"
    return $rc
}

app_user() {
    local uid
    uid=$(adb shell dumpsys package "$PKG" </dev/null | grep -m1 -o -E '(userId|appId)=[0-9]+' | cut -d= -f2)
    echo "u0_a$((uid - 10000))"
}

service() {
    adb shell am start-foreground-service -n "$SERVICE" -a "$ACTION.$1" "${@:2}" </dev/null
}

processes() {
    adb shell ps -A -o USER,PID,PPID,S,STIME,NAME,ARGS </dev/null | awk -v user="$(app_user)" 'NR == 1 || $1 == user'
}

tracers() {
    for pid in $(processes | awk 'NR > 1 { print $2 }'); do
        echo "$pid $(as_test grep -E "'^(TracerPid|State):'" /proc/"$pid"/status | tr '\n' ' ')"
    done
}

serving() {
    adb forward tcp:$PORT tcp:$PORT >/dev/null && curl -s -m 3 -o /dev/null -w '%{http_code}\n' "http://127.0.0.1:$PORT/" || echo "no answer"
}

frozen() {
    local pid group
    pid=$(adb shell pidof "$PKG" </dev/null | tr -d '\r')
    if [ -z "$pid" ]; then
        echo "no app process"
        return 0
    fi
    group=$(adb shell cat /proc/"$pid"/cgroup </dev/null | tr -d '\r' | sed -n 's/^0:://p')
    echo "pid $pid cgroup $group"
    adb shell cat "/sys/fs/cgroup$group/cgroup.freeze" </dev/null
}

background() {
    adb shell am stopservice -n "$SERVICE" </dev/null
    adb shell input keyevent KEYCODE_HOME </dev/null
}

snapshot() {
    local label=$1
    step "processes $label" processes
    step "tracers $label" tracers
    step "nginx $label" serving
    step "frozen $label" frozen
}

run_facts() {
    step "branch and commit" git -C "$HERE" log -1 --format='%D %H'
    step "android release" adb shell getprop ro.build.version.release
    step "sdk" adb shell getprop ro.build.version.sdk
    step "kernel" adb shell uname -r
}

run_badging() {
    step "apk sha256" sha256sum "$APK"
    step "native libraries" sh -c "unzip -l '$APK' | grep 'lib/arm64-v8a/'"
}

run_install() {
    step "install" adb install -r -t "$APK"
    step "user" app_user
    step "clear journal" as_test rm -rf files/c1
}

run_cleanup() {
    step "force-stop" adb shell am force-stop "$PKG"
    sleep 2
    for pid in $(processes | awk 'NR > 1 { print $2 }'); do
        step "kill leftover $pid" as_test kill -9 "$pid"
    done
    sleep 1
    step "left after cleanup" processes
}

run_begin() {
    run_cleanup
    step "activity" adb shell am start -n "$ACTIVITY"
    step "start scenarios" service START --es scenarios "$SCENARIOS" --es cycle "$ARG"
    sleep 20
    step "service snapshot" service SNAPSHOT
    snapshot before
}

run_apply() {
    case "$1" in
        none) step "apply none" true ;;
        kill-guest) step "apply kill-guest" service KILL --es target guest:tree ;;
        kill-tracer) step "apply kill-tracer" service KILL --es target tracer:nginx ;;
        stop-service) step "apply stop-service" adb shell am stopservice -n "$SERVICE" ;;
        background) step "apply background" background ;;
        kill-app) step "apply kill-app" as_test kill -9 "$(adb shell pidof "$PKG" </dev/null | tr -d '\r')" ;;
        force-stop) step "apply force-stop" adb shell am force-stop "$PKG" ;;
        *) echo "unknown path: $1" >&2; return 2 ;;
    esac
}

run_end() {
    sleep 5
    snapshot after-5s
    sleep 55
    snapshot after-60s
    step "restart" service START --es scenarios lockcheck
    sleep 10
    step "service snapshot" service SNAPSHOT
    snapshot restarted
    run_cleanup
}

run_cycle() {
    ARG=$1
    run_begin
    run_apply "$1"
    run_end
}

run_collect() {
    as_test cat files/c1/journal.jsonl >"$OUT/journal.jsonl"
    step "journal lines" wc -l "$OUT/journal.jsonl"
    step "outputs" as_test sh -c "'for f in files/c1/run-*; do echo == \$f; tail -c 600 \$f; done'"
    step "space" as_test du -sh files/usr files/c1
}

run_uninstall() {
    step "uninstall" adb uninstall "$PKG"
}

echo "run $COMMAND $ARG -> $LOG"
case "$COMMAND" in
    facts | badging | install | cleanup | collect | uninstall) "run_$COMMAND" ;;
    cycle) run_cycle "$ARG" ;;
    begin) run_begin ;;
    end) run_end ;;
    apply) run_apply "$ARG" ;;
    snapshot) snapshot "$ARG" ;;
    *) echo "unknown command: $COMMAND" >&2; exit 2 ;;
esac
