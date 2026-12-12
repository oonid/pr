#!/usr/bin/env bash
set -u

PKG=id.or.oo.pr
HERE=$(cd "$(dirname "$0")" && pwd)
GUEST="$HERE/m0-a0"
OUT=${1:-}
if [ -z "$OUT" ]; then
    echo "usage: scripts/explore/m0-a0.sh <output-dir> [facts|1..8|f1|f2|f4|app|fetch|cleanup ...]" >&2
    exit 2
fi
shift
RUNS=${*:-facts 1 2 3 4 5 6 7 8}
mkdir -p "$OUT"
LOG=/dev/null

declare -A REF=(
    [m0-ubuntu]=ubuntu@sha256:7e7957462d7b6db141de67623f46135d82a6bc131bc2ff369aedfccfa91c0a1b
    [m0-busybox]=busybox@sha256:a4b7bbbb14a7e50bec3f6cbc4e2560c9b6792a7ae7062637bdfc25793817d4ff
    [m0-alpine]=alpine@sha256:e233f2058b0628266762f745a2c17e623b418e0090f47d223909d1f9a7d4367e
    [m0-python]=python@sha256:9cf2fdca7b3dd6082fd160ff5b8664f108c7441e200018a36554b2e8028f45df
    [m0-node]=node@sha256:286344ef340c151df65af44a8c8cf2996c1783073d49b88fabcf90a56ea82023
    [m0-nginx]=nginx@sha256:4bd7abff67b3541b9f2ff905196b1f29d204c167c238af6f05f49f2fb061788f
    [m0-redis]=redis@sha256:52d1ea8a654b10f06af3ecda4e9dbcd035c7868b5c49ee7975de917f81de13db
    [m0-postgres]=postgres@sha256:e5f8ac607c7d44a0da3a42712a3e978b75fb1757e9f3e1488cd0cca4dbec76e9
)

as_app() {
    adb shell -T "run-as $PKG env PROOT_TMP_DIR=/data/data/$PKG/cache $*" </dev/null
}

prcli() {
    as_app files/usr/bin/pr-cli "$@"
}

step() {
    local name=$1
    shift
    local start=$SECONDS
    echo "### $name" >>"$LOG"
    "$@" >>"$LOG" 2>&1
    local rc=$?
    echo "### $name: exit=$rc seconds=$((SECONDS - start))" >>"$LOG"
    echo "  $name: exit=$rc seconds=$((SECONDS - start))"
    return $rc
}

install() {
    local alias=$1
    step "install $alias" prcli install "docker.io/library/${REF[$alias]}" --override-alias "$alias" &&
        step "inspect $alias" prcli inspect-install "$alias" --json
}

put() {
    local alias=$1 script=$2
    local root="files/usr/var/lib/pr/containers/$alias/rootfs"
    adb shell "run-as $PKG mkdir -p $root/root" &&
        adb shell -T "run-as $PKG sh -c 'cat > $root/root/$script'" <"$GUEST/$script"
}

guest() {
    local alias=$1 script=$2
    put "$alias" "$script" && step "$script" prcli login "$alias" -- "'sh /root/$script'"
}

processes() {
    step "processes $1" sh -c "adb shell ps -A -o PID,PPID,NAME | grep -E 'proot|$2' || true"
}

survivors() {
    step "survivors $1" sh -c "adb shell ps -A -o PID,PPID,NAME | grep -E 'proot|$2' || echo none"
}

run_facts() {
    step "branch and commit" git -C "$HERE" log -1 --format='%D %H'
    step "android release" adb shell getprop ro.build.version.release
    step "sdk" adb shell getprop ro.build.version.sdk
    step "abi" adb shell getprop ro.product.cpu.abi
    step "kernel" adb shell uname -r
    step "page size" adb shell getconf PAGESIZE
    step "app package" sh -c "adb shell dumpsys package $PKG | grep -E 'versionName|targetSdk|lastUpdateTime' | sort -u"
    step "run-as context" as_app id -Z
    step "app process context" sh -c "adb shell ps -A -Z | grep -F $PKG || echo 'app not running'"
    step "free space" as_app df -h files
}

run_1() {
    install m0-ubuntu || return
    guest m0-ubuntu 1-ubuntu-a.sh
    guest m0-ubuntu 1-ubuntu-b.sh
}

run_2() {
    install m0-busybox || return
    guest m0-busybox 2-busybox-a.sh
}

run_3() {
    install m0-alpine || return
    guest m0-alpine 3-alpine-a.sh
    guest m0-alpine 3-alpine-b.sh
}

run_4() {
    install m0-python || return
    guest m0-python 4-python-a.sh
}

run_5() {
    install m0-node || return
    guest m0-node 5-node-a.sh
}

run_6() {
    install m0-nginx || return
    guest m0-nginx 6-nginx-a.sh
    put m0-nginx 6-nginx-serve.sh && put m0-nginx 6-nginx-probe.sh || return
    step "6-nginx-serve.sh started" true
    prcli login m0-nginx -- "'sh /root/6-nginx-serve.sh'" >>"$OUT/6-serve.txt" 2>&1 &
    local serve=$!
    sleep 10
    processes "while nginx serves" nginx
    step "second tracer: 6-nginx-probe.sh" prcli login m0-nginx -- "'sh /root/6-nginx-probe.sh'"
    wait $serve
    echo "### 6-nginx-serve.sh: exit=$?" >>"$OUT/6-serve.txt"
    survivors "after nginx stops" nginx
}

run_7() {
    install m0-redis || return
    put m0-redis 7-redis-a.sh || return
    step "7-redis-a.sh started" true
    prcli login m0-redis -- "'sh /root/7-redis-a.sh'" >>"$OUT/7-serve.txt" 2>&1 &
    local serve=$!
    sleep 8
    processes "while redis serves" redis
    wait $serve
    echo "### 7-redis-a.sh: exit=$?" >>"$OUT/7-serve.txt"
    guest m0-redis 7-redis-b.sh
    survivors "after redis stops" redis
}

run_8() {
    install m0-postgres || return
    put m0-postgres 8-postgres-a.sh || return
    step "8-postgres-a.sh started" true
    prcli login m0-postgres -- "'sh /root/8-postgres-a.sh'" >>"$OUT/8-serve.txt" 2>&1 &
    local serve=$!
    sleep 30
    processes "while postgres serves" 'postgres|postmaster'
    wait $serve
    echo "### 8-postgres-a.sh: exit=$?" >>"$OUT/8-serve.txt"
    guest m0-postgres 8-postgres-b.sh
    survivors "after postgres stops" 'postgres|postmaster'
}

run_f1() {
    guest m0-nginx f1-nginx-80.sh
}

run_f2() {
    put m0-redis f2-redis-a.sh && put m0-redis f2-redis-b.sh || return
    step "f2-redis-a.sh started (isolated)" true
    prcli login m0-redis --isolated -- "'sh /root/f2-redis-a.sh'" >>"$OUT/f2-serve.txt" 2>&1 &
    local serve=$!
    sleep 4
    processes "while redis serves" redis
    wait $serve
    echo "### f2-redis-a.sh: exit=$?" >>"$OUT/f2-serve.txt"
    step "f2-redis-b.sh (isolated)" prcli login m0-redis --isolated -- "'sh /root/f2-redis-b.sh'"
    survivors "after redis stops" redis
}

run_f4() {
    guest m0-node f4-node.sh
}

run_app() {
    local alias script
    for alias in m0-nginx m0-node; do
        for script in app-context.sh f1-nginx-80.sh f4-node.sh app-f1.sh app-f4.sh; do
            step "put $alias $script" put "$alias" "$script"
        done
    done
}

run_fetch() {
    step "app-f1.out" as_app cat files/usr/var/lib/pr/containers/m0-nginx/rootfs/root/app-f1.out
    step "app-f4.out" as_app cat files/usr/var/lib/pr/containers/m0-node/rootfs/root/app-f4.out
}

run_cleanup() {
    local alias
    for alias in "${!REF[@]}"; do
        step "remove $alias" prcli remove "$alias"
    done
    step "clear cache" prcli clear-cache
}

for run in $RUNS; do
    LOG="$OUT/$run.txt"
    echo "run $run -> $LOG"
    "run_$run"
done
