#!/usr/bin/env bash
set -u

PKG=id.or.oo.pr.session.test
SERVICE=$PKG/id.or.oo.pr.session.m3.HarnessService
ACTIVITY=$PKG/id.or.oo.pr.session.m3.HarnessActivity
ACTION=id.or.oo.pr.session.m3
PORT=8084
HERE=$(cd "$(dirname "$0")/../.." && pwd)
APK="$HERE/android/session-core/build/outputs/apk/androidTest/debug/session-core-debug-androidTest.apk"
CHECKS="remove-held remove-stopped kill-remove login exec-test exec-stopped exec-stop exec-drain exec-kill-app install-race"
OUT=${1:-}
if [ -z "$OUT" ]; then
    echo "usage: scripts/explore/m3b.sh <output-dir> <command> [argument]" >&2
    echo "commands: facts badging install fixtures check <name> act <ACTION> [scenario] [grace] [exec] snapshot <label> cleanup collect uninstall" >&2
    echo "checks: $CHECKS" >&2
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

journal_lines() {
    as_test cat files/m3/journal.jsonl 2>/dev/null | wc -l
}

events_since() {
    as_test cat files/m3/journal.jsonl 2>/dev/null | tail -n +"$(($1 + 1))" | grep -c "\"event\":\"$2\""
}

wait_event() {
    local since=$1 event=$2 count=$3 timeout=$4 waited=0
    while [ "$(events_since "$since" "$event")" -lt "$count" ]; do
        if [ "$waited" -ge "$timeout" ]; then
            echo "timed out after ${timeout}s waiting for $count $event"
            return 1
        fi
        sleep 2
        waited=$((waited + 2))
    done
    echo "$event seen after ${waited}s"
}

open_activity() {
    adb shell am start -n "$ACTIVITY" </dev/null
}

service() {
    adb shell am start-foreground-service -n "$SERVICE" -a "$ACTION.$1" "${@:2}" </dev/null
}

act() {
    local action=$1 scenario=${2:-} grace=${3:-} exec=${4:-} event=status count=1 timeout=60 since
    since=$(journal_lines)
    case "$action" in
        INSTALL) event=installed; count=2; timeout=1800 ;;
        RECONCILE) event=reconciled ;;
        STATUS) count=5 ;;
        EXEC) event=exec_started ;;
        REMOVE) event=remove ;;
        KILL_REMOVE) event=kill_remove ;;
        LOGIN) event=login ;;
        LOGIN_END) event=login_ended ;;
        INSTALL_RACE) event=remove; timeout=600 ;;
    esac
    local extras=()
    [ -n "$scenario" ] && extras+=(--es scenario "$scenario")
    [ -n "$grace" ] && extras+=(--el grace "$grace")
    [ -n "$exec" ] && extras+=(--es exec "$exec")
    step "service $action ${scenario}${grace:+ grace $grace}${exec:+ exec $exec}" service "$action" "${extras[@]}"
    step "wait for $action" wait_event "$since" "$event" "$count" "$timeout"
}

processes() {
    adb shell ps -A -o USER,PID,PPID,S,STIME,NAME,ARGS </dev/null | awk -v user="$(app_user)" 'NR == 1 || $1 == user'
}

serving() {
    adb forward tcp:$PORT tcp:$PORT >/dev/null && curl -s -m 3 "http://127.0.0.1:$PORT/" || echo "no answer"
}

snapshot() {
    step "processes $1" processes
    step "nginx $1" serving
}

kill_app() {
    as_test kill -9 "$(adb shell pidof "$PKG" </dev/null | tr -d '\r')"
}

reopen() {
    local since
    since=$(journal_lines)
    step "activity" open_activity
    step "service STATUS (starts the service, which reconciles)" service STATUS
    step "wait for reconcile" wait_event "$since" reconciled 1 60
    step "wait for status" wait_event "$since" status 5 60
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
    step "clear journal" as_test rm -rf files/m3
    step "activity" open_activity
}

run_fixtures() {
    act INSTALL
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


wait_exec() {
    step "wait for the exec's answer" wait_event "$1" exec 1 "${2:-60}"
}

run_check() {
    local since
    case "$1" in
        remove-held) step "activity" open_activity; act START nginx; act REMOVE nginx; snapshot after-remove ;;
        remove-stopped) act STOP nginx; act REMOVE nginx; snapshot after-remove; act INSTALL ;;
        kill-remove) act START nginx; act KILL_REMOVE nginx; snapshot after-remove; act INSTALL ;;
        login) act LOGIN; act REMOVE short; act LOGIN_END; act REMOVE short; snapshot after-remove; act INSTALL ;;
        exec-test) act START nginx; since=$(journal_lines); act EXEC nginx "" test; wait_exec "$since" ;;
        exec-stopped) act STOP nginx; since=$(journal_lines); act EXEC nginx "" test; wait_exec "$since" ;;
        exec-stop) act START nginx; since=$(journal_lines); act EXEC nginx "" sleep; act STOP nginx; wait_exec "$since"; sleep 2; snapshot after-stop ;;
        exec-drain) since=$(journal_lines); act START brief; act EXEC brief "" sleep; wait_exec "$since" 60; act STATUS; act START brief; sleep 10; act STATUS; snapshot after-drain ;;
        exec-kill-app) act START nginx; act EXEC nginx "" sleep; step "kill app" kill_app; sleep 3; snapshot after-kill; reopen; snapshot reopened ;;
        install-race) act INSTALL_RACE; snapshot after-race ;;
        *) echo "unknown check: $1" >&2; return 2 ;;
    esac
}

run_collect() {
    as_test cat files/m3/journal.jsonl >"$OUT/journal.jsonl"
    step "journal lines" wc -l "$OUT/journal.jsonl"
    step "runtime records" as_test sh -c "'for f in no_backup/pr-runtime/*/*.json; do echo == \$f; cat \$f; echo; done'"
    step "space" as_test du -sh files/usr no_backup/pr-runtime
}

run_uninstall() {
    step "uninstall" adb uninstall "$PKG"
}

echo "run $COMMAND $ARG -> $LOG"
case "$COMMAND" in
    facts | badging | install | fixtures | cleanup | collect | uninstall) "run_$COMMAND" ;;
    check) run_check "$ARG" ;;
    act) act "${@:2}" ;;
    snapshot) snapshot "$ARG" ;;
    *) echo "unknown command: $COMMAND" >&2; exit 2 ;;
esac
