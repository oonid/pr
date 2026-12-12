# Container engine M0: feasibility runs

> Part of the container engine exploration (`docs/container-engine-exploration.md`, §12 and
> §13). Branch `explore/m0-feasibility`, merged into `explore/container-engine`, never `main`.

**Goal:** named, reproducible outcomes for application images on the current pr, before any
launch, schema or lifecycle code is written. M0 ends when §13's gate holds: an existing
distribution, one direct short command and one candidate service each have a recorded
outcome, every failure has a first named cause, and the decisions A1 needs are made.

**Scope:** A0 (the existing install and login path, by hand) and the early network, identity,
IPC and recovery probes that need no code. A1 (the throwaway direct-launch harness) is
planned here but starts only after the decisions at the end of this document.

**Agreed 2026-12-12:** A0 runs as written below.

**No code changes in A0.** Images are installed from the app's image field and run from the
app's terminal, which is the normal untrusted app process. `adb run-as` and `adb shell` are
used only to observe (process lists), never to run a fixture: their seccomp context differs.

## Fixtures

Verified on 2026-12-12 against Docker Hub: each manifest and config was fetched by digest and
both hashed to their digests. All are `linux/arm64/v8` OCI image manifests (not indexes) with
gzip layers only, so pr-cli's zstd refusal does not apply. Pins are manifest digests; install
them with `docker.io/library/<repo>@sha256:<manifest>`.

| Alias | Manifest (`sha256:`) | Config (`sha256:`) | Layers, compressed | Entrypoint | Cmd | WorkingDir | StopSignal | Ports, volumes |
|-------|----------------------|--------------------|--------------------|------------|-----|------------|------------|----------------|
| `m0-busybox` | `a4b7bbbb14a7e50bec3f6cbc4e2560c9b6792a7ae7062637bdfc25793817d4ff` | `dd49c0d573f5889338e0eea7d5ee614e94914f3a576f087e058e1dadd17368cc` | 1, 0.9 MB | — | `["sh"]` | — | — | — |
| `m0-alpine` | `e233f2058b0628266762f745a2c17e623b418e0090f47d223909d1f9a7d4367e` | `062964a69725bb96611dae2ac911a5a1ab3f8d32fe6f096f267d77f09e55a99c` | 1, 4.1 MB | — | `["/bin/sh"]` | `/` | — | — |
| `m0-python` | `9cf2fdca7b3dd6082fd160ff5b8664f108c7441e200018a36554b2e8028f45df` | `e75e9b18dfb7545737705492a76e260e4e23082807bc910c3f85f490c6122700` | 4, 17.4 MB | — | `["python3"]` | `/` | — | — |
| `m0-node` | `286344ef340c151df65af44a8c8cf2996c1783073d49b88fabcf90a56ea82023` | `fd6e7c5e242aaf648004a761573a2b930792eb46b1be852862b595dfdaa11b36` | 4, 61.2 MB | `["docker-entrypoint.sh"]` | `["node"]` | `/` | — | — |
| `m0-nginx` | `4bd7abff67b3541b9f2ff905196b1f29d204c167c238af6f05f49f2fb061788f` | `1d470c503b923f348600398423c1cd4b0bb0681cc53336ad286704e8df448f82` | 8, 28.7 MB | `["/docker-entrypoint.sh"]` | `["nginx","-g","daemon off;"]` | `/` | `SIGQUIT` | 80/tcp |
| `m0-redis` | `52d1ea8a654b10f06af3ecda4e9dbcd035c7868b5c49ee7975de917f81de13db` | `eab78b9649d5ca8b91192621c91136c9c1465a81338fb686fbc02bac4dd851ae` | 7, 16.9 MB | `["docker-entrypoint.sh"]` | `["redis-server"]` | `/data` | — | 6379/tcp, `/data` |
| `m0-postgres` | `e5f8ac607c7d44a0da3a42712a3e978b75fb1757e9f3e1488cd0cca4dbec76e9` | `952102c847d67f9a4237d6398f04f5bcfcdfb2c33cbdc3fbc3175fba22bd2bda` | 9, 115.2 MB | `["docker-entrypoint.sh"]` | `["postgres"]` | `/` | `SIGINT` | 5432/tcp, `/var/lib/postgresql/data` |
| `m0-ubuntu` | `7e7957462d7b6db141de67623f46135d82a6bc131bc2ff369aedfccfa91c0a1b` | `bbf0c3acf77c22871590aa7e904b993b20c780696ecf5aa7c04ca1fc0ed1496d` | 2, 41.1 MB | — | `["/bin/bash"]` | — | — | — |

No fixture sets `User`. Image `Env`, other than `PATH` (which `/bin/sh -l` sets from the
guest's own profile):

| Alias | Env to export by hand |
|-------|-----------------------|
| `m0-python` | `LANG=C.UTF-8 PYTHON_VERSION=3.13.18` |
| `m0-node` | `NODE_VERSION=22.23.5 YARN_VERSION=1.22.22` |
| `m0-nginx` | `NGINX_VERSION=1.30.8 PKG_RELEASE=1 DYNPKG_RELEASE=1 NJS_VERSION=1.0.2 NJS_RELEASE=1 ACME_VERSION=0.4.2` |
| `m0-redis` | `REDIS_VERSION=7.4.12` |
| `m0-postgres` | `LANG=en_US.utf8 PG_MAJOR=17 PG_VERSION=17.12 GOSU_VERSION=1.20 PGDATA=/var/lib/postgresql/data` |

`PYTHON_SHA256`, `GPG_KEY`, `PG_SHA256` and `DOCKER_PG_LLVM_DEPS` are build-time values the
running programs do not read; they are left out. Distroless and scratch fixtures (§12 A) are
not built yet; they belong to A1, where shell-free launch is the question.

## Before the runs

1. Install the trunk's APK (`explore/container-engine`; its binaries equal `main`'s at
   `4ee2873`). Record the device facts in the template below, masked as AGENTS.md requires.
2. Stock settings: no developer-option process limits changed, default battery policy, the
   app not exempted from optimization unless a run says so. Wi-Fi, no VPN.
3. Free space: about 300 MB compressed downloads plus the extracted roots; check
   `Settings > Storage` before and after.
4. No real secrets anywhere. PostgreSQL and Redis use throwaway passwords on loopback.
5. In a fresh clone or worktree, run `git submodule update --init --recursive` before
   building: the APK build needs `vendor/termlib`.

## Running A0 by script

The app has no entry point `adb` can drive, so `scripts/explore/m0-a0.sh <output-dir>` runs
runs 1–8 from a host with `adb`: it installs each fixture with
`adb shell run-as id.or.oo.pr files/usr/bin/pr-cli install …`, pushes the guest script for
each step from `scripts/explore/m0-a0/` into the container's `/root`, runs it with
`pr-cli login <alias> -- 'sh /root/<script>'`, and samples processes while services run.
`PROOT_TMP_DIR` is set to the app's cache directory, as the app sets it; guest DNS falls back
to the public resolvers because `APP_DNS_SERVERS` is not set. Output goes to one file per run
in the output directory; `facts` records the device facts and `cleanup` removes every
`m0-*` container and clears the download cache.

These results are **`run-as` context**: no app seccomp filter (AGENTS.md). Manual steps in
the app's terminal (run 2 and run 6 as written below) and the recovery probe give the app
context, and comparing them with the script's results shows whether the `run-as` results
stand in for the app on this device.

## A0 runs

Each run: install from the image field (reference and alias from the table), wait for
"Finished", check that the list shows the alias as installed, and record the install outcome
and time. Open the container's terminal (Login) and type the commands below in it. The app
runs one terminal per container, so a service runs in the background of that terminal (`&`,
output to a log file) and its client runs in the foreground. Record each step's output, exit
code and anything unexpected.

A second proot tracer on the same rootfs, as an auxiliary command would be, cannot be started
from the app yet. Where a run marks a step **(diagnostic)**, it can be tried with
`adb shell run-as id.or.oo.pr files/usr/bin/pr-cli login <alias> -- '<command>'`; record it
as a `run-as` result, separate from the app results.

### 1. `m0-ubuntu` — distribution control

```sh
apt-get update && apt-get install -y --no-install-recommends curl; echo "exit=$?"
id; uname -r; echo "$PATH"
exit
```

Log in again and check `curl --version`. Expected: everything as with the catalog Ubuntu.

### 2. `m0-busybox` — direct short command

```sh
/bin/busybox printf '%s' ok; echo " exit=$?"
sh -c 'exit 7'; echo "exit=$?"
/bin/busybox printf '%s' ok </dev/null >/root/out; echo "exit=$?"; cat /root/out
```

Expected: `ok exit=0`, `exit=7`, `ok`. Note any login error first: the image has no
distribution setup, so this run also measures how login copes with a minimal root.

### 3. `m0-alpine` — interactive and persistence

```sh
echo persist > /root/a0; apk add --no-cache htop; echo "exit=$?"
exit
```

Log in again: `cat /root/a0; htop --version`. Then press the terminal's End on a running
`sleep 300` and check in `adb shell ps -A -o PID,PPID,NAME | grep -E 'proot|sleep'` that
nothing remains.

### 4. `m0-python` — compiled program with image env

```sh
export LANG=C.UTF-8 PYTHON_VERSION=3.13.18; cd /
python3 -c 'import json, sqlite3, ssl, sys, os; print(sys.version.split()[0], os.getcwd(), os.environ["LANG"])'; echo "exit=$?"
python3 -c 'raise SystemExit(7)'; echo "exit=$?"
```

Expected: `3.13.18 / C.UTF-8`, `exit=0`, `exit=7`.

### 5. `m0-node` — entrypoint script and JIT

```sh
export NODE_VERSION=22.23.5 YARN_VERSION=1.22.22; cd /
docker-entrypoint.sh node -e 'console.log(process.version)'; echo "exit=$?"
time node -e 'let s=0;for(let i=0;i<1e8;i++)s+=i;console.log(s)'
time node --jitless -e 'let s=0;for(let i=0;i<1e8;i++)s+=i;console.log(s)'
```

Expected: `v22.23.5`; both loops print `4999999950000000`. Record both times, or the first
error (a seccomp or executable-memory failure is a result, not a setup problem).

### 6. `m0-nginx` — candidate service, ports and stop signal

```sh
export NGINX_VERSION=1.30.8 PKG_RELEASE=1 DYNPKG_RELEASE=1 NJS_VERSION=1.0.2 NJS_RELEASE=1 ACME_VERSION=0.4.2; cd /
/docker-entrypoint.sh nginx -g 'daemon off;'
```

Record what happens with the default port 80 (expected: a bind error on Android; record the
exact message). Then:

```sh
sed -i 's/listen  *80;/listen 127.0.0.1:8080;/; /listen  *\[::\]:80;/d' /etc/nginx/conf.d/default.conf
sed -i 's/^worker_processes .*/worker_processes 1;/' /etc/nginx/nginx.conf
/docker-entrypoint.sh nginx -g 'daemon off;' >/root/nginx.log 2>&1 &
sleep 2; wget -qO- http://127.0.0.1:8080/ | head -3
nginx -g 'daemon off;'; echo "exit=$?"
kill -QUIT "$(cat /run/nginx.pid)"; wait; echo "exit=$?"; tail -5 /root/nginx.log
```

Expected: the welcome page; the second nginx fails with "Address in use" and a nonzero exit;
the first exits after SIGQUIT. Start it again the same way and check it binds again. Count
processes while it runs: `adb shell ps -A -o PID,PPID,NAME | grep -E 'proot|nginx'`.
**(diagnostic)** With nginx running in the app, `wget -qO- http://127.0.0.1:8080/` through
`run-as` checks that a second tracer reaches it.

### 7. `m0-redis` — service with data and identity

```sh
export REDIS_VERSION=7.4.12; cd /data
docker-entrypoint.sh redis-server --bind 127.0.0.1 --port 6380 --save 1 1 >/root/redis.log 2>&1 &
sleep 2; redis-cli -p 6380 ping; redis-cli -p 6380 set a0 kept; redis-cli -p 6380 shutdown
wait; echo "exit=$?"; tail -5 /root/redis.log
```

Start it again the same way and `redis-cli -p 6380 get a0` (expected `kept`). The entrypoint switches to
the `redis` user when it runs as root; record whether that step succeeds under fake root, and
`ls -ln /data` afterwards.

### 8. `m0-postgres` — identity and IPC

```sh
export LANG=en_US.utf8 PG_MAJOR=17 PG_VERSION=17.12 GOSU_VERSION=1.20 PGDATA=/var/lib/postgresql/data; cd /
POSTGRES_PASSWORD=a0-throwaway docker-entrypoint.sh postgres -c listen_addresses=127.0.0.1 -c port=55432 -c max_connections=10 >/root/pg.log 2>&1 &
sleep 15; tail -20 /root/pg.log
```

Record the first failure, if any, by phase: the entrypoint's user switch, `initdb`'s root
check, shared memory (SysV or POSIX), or the server start. If it starts:

```sh
PGPASSWORD=a0-throwaway psql -h 127.0.0.1 -p 55432 -U postgres -c 'create table t(x int); insert into t values (1);'
kill -INT "$(head -1 /var/lib/postgresql/data/postmaster.pid)"; wait; echo "exit=$?"
```

Start it again the same way and `select * from t` (expected one row). Count processes while it runs.
Changing one factor at a time (explicit user, shared memory settings) is a follow-up run, not
part of the first pass.

## Early recovery probe

With `m0-nginx` running in the background of its terminal (run 6), do each of these once, restarting nginx
between them, and record which processes survive (`adb shell ps -A -o PID,PPID,NAME | grep
-E 'proot|nginx'`) and what the app shows when reopened:

1. End in the terminal.
2. Swipe the app away from recents.
3. Stop from the notification's foreground-service Task Manager, where the device offers it.
4. Force stop in app settings.

## Result template

One block per run, in `## Results` below. No serials, full model names or secrets.

```text
Run / alias / manifest digest:
APK build (branch, commit) / Android release and SDK / ABI, kernel, page size / SELinux context:
Install: outcome, time, inspect-install or list state:
Commands as typed (env exported, cwd):
Output / exit code or signal / latency:
Processes while running (count by name) / survivors after stop:
First failure: phase, message, syscall if known:
Notes:
```

## Decisions before A1

These are needed before the throwaway direct-launch harness is written (§12 A1). Each has a
recommendation. **Agreed 2026-12-12** as recommended below, including the revisions after
request 006.

1. **Where the harness lives.** Options: a debug-only entry in the app, an instrumented test
   in `:proot-engine`, or a hidden pr-cli subcommand on the exploration branch. It must run
   in the normal app process.
   *Recommended:* an instrumented test in `:proot-engine` (`src/androidTest`, beside the PTY
   contract tests). The test APK is a normal untrusted app process with the app seccomp
   filter, and already carries `libproot.so` and `libproot-loader.so` in its native library
   directory (`useLegacyPackaging = true`). It leaves the app's UI and pr-cli's commands
   untouched and is removed with the branch. The test APK sets no target SDK today: the
   harness branch sets `testOptions.targetSdk = 35` and checks it in the built APK, since
   §12 requires the production target. The harness extracts a fixture with pr-cli's
   existing install into the test APK's own files, then starts proot with explicit argv,
   cwd, env and binds.
2. **Trust and binds.**
   *Recommended:* trusted means exactly the digests pinned above, plus the distroless and
   scratch fixtures once built and pinned. The bind set follows §10.2's `minimal-binds`:
   the guest root, the loader and stdio only, then `/dev/null`, `/dev/zero`,
   `/dev/urandom`, `/proc`, `/sys`, `/dev/shm`, `/tmp` and `/etc/resolv.conf` added one at a
   time, each only after a fixture fails without it, recording which fixture needed it. No
   app data, app prefix, cache or shared storage. Sentinel files in the app's files and
   cache directories check that nothing outside the plan is reachable.
3. **Identity.**
   *Recommended (revised after request 006):* fake root (`-0`) in A1, as pr does today.
   Redis's entrypoint fails at its privilege drop under fake root (`setpriv: keep process
   capabilities failed`), so A1 runs Redis twice: through the entrypoint, expecting that
   failure, and with the direct argv `redis-server …`, which skips the drop as an explicit
   launch would. Whether proot's `fake_id0` should also answer the capability calls `setpriv`
   makes is a separate NEEDS RESEARCH item, a proot change outside the harness. Emulated uid
   stays deferred.
4. **Outcomes.**
   *Recommended:* A1 runs BusyBox (short command and exit 7), Python (compiled program with
   image env) and nginx (service on 127.0.0.1:8080 with SIGQUIT stop), each through the
   shell path and the direct path with the same image and config. A pass is identical
   stdout, exit code or signal, and readiness between the two, and the A0 result reproduced.
   After A0 and request 006, A1 also runs Redis through its entrypoint and with direct argv
   (decision 3), and PostgreSQL with proot's `--sysvipc` (follow-up 3). These are
   compatibility probes: their outcomes are recorded, and they do not gate A1. The shell-path
   baseline is `login --isolated`.
   Shell-free passes when the scratch probe (static, rootfs holding only `/probe`) prints
   its expected line and exits with its expected code, and the distroless probe also shows
   which library it loaded.

## Results

### A0, 2026-12-12 (request 005)

Run by the operator over `adb` from commit `21e087c` (`explore/m0-feasibility`): steps 1–8 of
request 005; cleanup not run, so the `m0-*` containers stay for A1. Raw outputs are in
`~/nomad-requests/005-device-a0.result.md` in the agent box; device identifiers are masked
there and left out here.

**Device:** Samsung, Android 17 (SDK 37), arm64-v8a, GKI kernel 6.6 (android15), 4 KiB
pages. App: debug build, targetSdk 35. Contexts: the app process `untrusted_app_34`
(`Seccomp: 2`, one filter); the script `runas_app`. Wi-Fi, stock settings, 239 GB free.

| Run | Fixture | Context | Outcome | First named cause, if not a pass |
|-----|---------|---------|---------|----------------------------------|
| 1 | Ubuntu 26.04 | run-as | **Pass**: `apt-get update`, `curl` installed (24 packages, 40 s) and present at the next login; `uname -r` is `6.17.0-pr`; `id` is root with the Android groups | — |
| 2 | BusyBox | run-as and app | **Pass**, identical in both: `ok exit=0`, `exit=7`, redirect with closed stdin | — |
| 3 | Alpine 3.22 | run-as | **Pass**: `apk add htop` and `/root/a0` present at the next login | — |
| 4 | Python 3.13 | run-as | **Pass**: `3.13.18 / C.UTF-8` with `json`, `sqlite3`, `ssl`; `SystemExit(7)` gives 7 | — |
| 5 | Node 22 | run-as | **Pass**: entrypoint script prints `v22.23.5`; JIT works. Hot loop 7.50 s real (1.66 user, 3.47 sys) against 10.34 s `--jitless` (4.48 user, 3.41 sys) | — |
| 6 | nginx | run-as and app | **Pass** on 127.0.0.1:8080: page served, a second instance fails with `bind() … (98: Address in use)` and exits 1 (app), SIGQUIT stops master and worker with exit 0 (both), a second proot tracer on the same rootfs reaches it (run-as) | Port 80 **not reached**: in run-as nginx stopped first at `open() "/var/log/nginx/error.log" failed (13: Permission denied)` |
| 7 | Redis 7.4 | run-as | **Fail**: never answered on 6380 within the script's windows; the second start took 302 s | The guest's `/data` (Redis's `WorkingDir` and `VOLUME`) is filled by login's default binds of `/data/app`, `/data/dalvik-cache` and the app directory under `/data/data` and `/data/user/0` (`shared.rs:470-490`). The entrypoint's `find . ! -user redis -exec chown redis` therefore walked the app's whole directory, every other container included. Redis itself was not observed |
| 8 | PostgreSQL 17 | run-as | **Fail** at `initdb`'s bootstrap | `shmget(key=1073488, size=56, 03600)`: `Function not implemented`. The entrypoint's switch to `postgres` and `initdb`'s root check passed under fake root; dynamic shared memory chose `posix` |

**Run-as against the app.** Runs 2 and 6 gave the same results in both contexts, except
one run-as artifact: nginx's `error.log` is the image's symlink to `/dev/stderr`, and under
`adb shell -T` that is a socket of adbd's that the app UID cannot reopen, so opening it fails
with EACCES. It worked in run-as when stderr was a file, and in the app, where it is a PTY.
Run-as results are taken as representative for the rest, with two exceptions to confirm in
the app: Node's JIT (the app filter and SELinux domain differ), and any step whose stderr
is inherited.

**Processes.** While nginx served there were three: proot, master, worker. In the app the
master's parent was PID 1, not proot, because the shell that started it in the background
had exited. In run-as its parent was that shell. End still found it.

**Recovery probe (app):**

| Probe | Before | After | App when reopened |
|-------|--------|-------|-------------------|
| 1. End all (notification) | proot, nginx master (parent PID 1), worker | none after 4 s | container list, no session |
| 2. Swipe from recents | same | all three still running after 25 s; app process (same PID) and notification stay | list with the running session's "Keep CPU awake" bar |
| 3. Task Manager stop | — | not offered by this device's quick panel (Android 17); skipped | — |
| 4. `am force-stop` (nginx still running from probe 2) | same | none after 4 s; no app process | container list, no session |

No orphan survived either stop. After force stop the app shows no trace of the killed
session: no exit outcome is recorded, which is the gap §9.5 describes.

### What A0 settles for M0

- §13's M0 gate: the distribution control (Ubuntu), a direct short command (BusyBox) and a
  candidate service (nginx) have named outcomes, all passing; each failure has a first named
  cause.
- **Binds (§10.2):** the Redis run is a concrete case for `minimal-binds`. Under the
  default login an image's own paths under `/data` are filled by host binds, and an ordinary
  entrypoint walks the app's private directory and other containers. Fake root kept the
  `chown` calls from changing ownership, but the walk and its reach are real.
- **IPC (§12 A):** PostgreSQL needs SysV shared memory. Our proot has `--sysvipc`
  emulation, but pr-cli does not pass it.
- **Identity:** PostgreSQL's entrypoint passed its switch to `postgres` and `initdb`'s root
  check under fake root. Redis's entrypoint fails at its privilege drop (follow-up 2 below),
  so decision 3 is revised.
- **Image env:** exporting `Env` by hand was enough everywhere; nothing depended on a value
  login sets.

### Follow-up runs before A1

1. Run 6's port-80 attempt with stderr sent to a file, in the app, to see the actual bind
   result.
2. Run 7 with `pr-cli login --isolated`, to confirm the `/data` binds are the whole cause
   and to see Redis itself.
3. Run 8 with proot's `--sysvipc`. That needs pr-cli to pass the flag, so it belongs in A1's
   harness, or in a one-off debug build of pr-cli on this branch.
4. Run 5's JIT comparison in the app context.

Follow-ups 1, 2 and 4 need no code (request 006): `scripts/explore/m0-a0.sh <out> f1 f2 f4`
runs them under run-as. Run 2 uses `--isolated`. Run 1 tries nginx on `127.0.0.1:80`, `80`,
`127.0.0.1:1023` and `127.0.0.1:1024`, each for 5 s. BusyBox's `timeout` returns the
child's status, and nginx exits 0 on SIGTERM: a port that bound shows exit 0 after about 5 s,
one that failed shows exit 1 at once with an `[emerg]` line. `… app` copies `app-f1.sh` into `m0-nginx` and
`app-f4.sh` into `m0-node`, to run in each terminal as `sh /root/app-fN.sh >/root/app-fN.out
2>&1`; `… fetch` collects their output.

### Follow-ups, 2026-12-12 (request 006)

Run by the operator from commit `7fc2eb7` on the same phone and APK as request 005; raw
outputs in `~/nomad-requests/006-device-a0-followups.result.md`. Both app outputs start with
`untrusted_app_34`, `Seccomp: 2`.

| Follow-up | run-as | App | Finding |
|-----------|--------|-----|---------|
| 1. Low ports (nginx, 5 s each) | `127.0.0.1:80` bound; `80` (all addresses) bound; `127.0.0.1:1023` failed with `bind() … (13: Permission denied)`; `127.0.0.1:1024` bound. The run took 15 s: three ports × 5 s, and 1023 failed at once | Identical | Port 80 binds from the app on this device but 1023 does not, so the limit is not a plain `< 1024` rule. `/proc/sys/net/ipv4/ip_unprivileged_port_start` cannot be read from the app (EACCES), and the cause is not known yet. pr's proot does not rewrite ports here: `port_switch` needs proot's `-p`, which pr-cli never passes, and `portmap` is not wired in. The run-as stderr artifact from 005 is confirmed: with the error log in a file, run-as matches the app |
| 2. Redis, `login --isolated` | `/data` is the image's own, empty, and the entrypoint returns within seconds instead of 302. Redis still never listens: the log holds one line, `setpriv: keep process capabilities failed: Operation not permitted` | — | The `/data` binds were the cause of 005's walk, and `--isolated` removes them. The next failure is the entrypoint's privilege drop: `setpriv` asks for a capability operation the app's UID is not allowed. Fake root answers the uid calls but not that one |
| 4. Node JIT | `node -e 0` 0.18 s. Loop with JIT 6.26 s real (1.48 user, 2.61 sys), `--jitless` 5.50 s (1.89 user, 2.22 sys) | `node -e 0` 0.10 s. Loop with JIT 14.00 s real (4.82 user, 3.41 sys), `--jitless` 15.46 s (8.51 user, 2.06 sys) | The JIT works in the app context: correct output, no seccomp or executable-memory error. Startup is not the cost. The loop's wall time is two to three times its user plus system time, varies between runs (005: 7.50 s and 10.34 s under run-as), and the JIT barely helps. That points at time spent outside the guest's own CPU, probably in proot's tracing, which runs without seccomp acceleration (`PROOT_NO_SECCOMP=1`). Performance belongs to §12 D, not to A1 |

**Status of the follow-ups:** 1, 2 and 4 are answered. 3 (PostgreSQL with `--sysvipc`)
moves into A1's harness. Two items are new and outside A1: the cause of the low-port
behaviour (a few more ports plus `logcat` for SELinux denials would narrow it down, under
§12 D), and the Node timing.

**For A1:** listeners stay on configured high loopback ports, as §10.3 already proposes;
port 80 working on one device is not a basis for promising low ports. Redis joins the
fixture set in two variants (decision 3). `--isolated` is the existing login closest to
`minimal-binds` and is the shell-path baseline A1 compares against.
