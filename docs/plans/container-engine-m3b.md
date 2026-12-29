# Plan: M3b, locks, exec and races

Design: [`docs/design/container-engine-m3b.md`](../design/container-engine-m3b.md) (the six
decisions agreed 2026-12-20). One branch per step from `explore/container-engine`, each with a
PR back.

| Step | Branch | Status |
|------|--------|--------|
| 1. Run leases: proot `--lease-fd`, pr-cli leases for `login`, `launch`, `test` and `copy`, `CONTAINER_BUSY`, the in-use message, two `exit` suite cases (§4–§6) | `m3b/lease` | Done 2026-12-21: PR #99, request 028 |
| 2. Supervisor `exec`, record fields, drain, crash-window tests, the app's Remove (§7–§10) | `m3b/exec` | Done 2026-12-29: PR #100, request 051 |
| 3. Harness additions and device request (§12) | `m3b/harness` | Done 2026-12-29: PR #102, requests 051 and 055 |

## Step 1: run leases

`src/pr-cli/src/lease.rs` takes the container directory's `ContainerLock` shared, then checks
that the container still resolves to the same rootfs and source; a missing or unfinished
container is `Gone`, an exclusive holder makes it `Busy`.

| Caller | Holds the lease | Busy |
|--------|-----------------|------|
| `login` | proot, through `--lease-fd` | "'X' is busy: an install, removal, rename or restore is running; …", exit 1 |
| `launch` | proot, through `--lease-fd` | `CONTAINER_BUSY`, exit 125; a container gone or changed meanwhile is `CONTAINER_NOT_FOUND` |
| `test` | pr-cli itself, until the suites end | as `login` |
| `copy` | pr-cli itself, for each container named on either side | as `login` |

`ContainerLock::exclusive` (install, remove, rename, restore) now answers a held lock with
"'X' is in use: a session, a running container, a test or a backup holds it. Stop it and try
again." and the error `in use` (was `backup running`).

The `exit` suite gains two cases on a scratch directory under the proot cache
(`pr-lease-<pid>`), locked shared and passed to a `sleep 30 & exec sleep 31` proot:

- **the guest does not inherit the lease:** `/proc/<tracer>/fd` holds the directory and no
  tracee's `/proc/<pid>/fd` does;
- **a killed tracer releases the lease:** an exclusive lock fails while proot runs and succeeds
  within 2 s of SIGKILL to proot.

Commits: `09c90f7` and its binaries `32eca9a` pass the descriptor without `--lease-fd` (the
device red: the guest holds it); `b83ae87` adds proot's option and pr-cli's flag, and
`baea7d8` carries both binaries (green).

## Request 028 (step 1 on the device)

Run 2026-12-21 on the same phone as 026 and 027 (Android 17), over `adb`, with no hand action
on the phone; result in `~/nomad-requests/028-device-m3b-lease.result.md`.

| Check | Result |
|-------|--------|
| Red build (`32eca9a`), `pr-cli test alpine -s exit` | 6/7, exit 1: "the guest does not inherit the lease: guest processes … hold the lease"; "a killed tracer releases the lease" passes |
| Head build (`baea7d8`), the same suite | 7/7, exit 0 |
| The app's Test, head build | **94/94** on `alpine:latest` and on Ubuntu 26.04.1 |
| `login m3b-scratch -- sleep 120` held | proot's fd 3 is `containers/m3b-scratch`; the guest `sleep` has only fds 0–2 (`/dev/null`) |
| `remove m3b-scratch` while held | exit 1, "'m3b-scratch' is in use: a session, a running container, a test or a backup holds it. Stop it and try again."; `list` still has it |
| SIGKILL to that proot, then `remove` | the `sleep` went with it; `remove` exit 0, and `list` no longer has it |

A `login`'s proot shows as `proot` in `ps`, not `libproot.so` (pr-cli execs it through the
`proot` link in `usr/bin`); request 028's lookup by the library name found nothing, and the
operator read the descriptors by PID instead.

## Step 2: exec, drain and the app's Remove

`ContainerSupervisor.exec(alias, argv, options)` (§7) admits a command only beside a main that
is `live`; a main still starting, draining, ended or left by another app process answers
`NotRunning`. Under the alias's mutex it writes the exec's record (`role: exec`,
`main_instance`, the main's generation), spawns `pr-cli launch <alias> --json --entrypoint
<argv[0]> --bind dev-basic [--env K=V]… [--cwd D] [-- <argv[1..]>]` and finds the guest's first
process as for a main, then releases the mutex and waits. The answer is `Ended` with the
outcome and the 4 KiB log tail, or `Failed` for a launch error (`CONTAINER_BUSY` among them).
Cancelling the call stops the command and records it.

| Event | What happens |
|-------|--------------|
| `stop` | The main is marked draining (`desired: stop`); every live exec gets SIGTERM, its own grace, SIGKILL, then the tracer backstop, in parallel; then the main gets its M3a sequence |
| The main ends by itself | Its record is written ended, and its execs are stopped the same way; the alias stays in `running` and `start` answers `AlreadyRunning` with the main's instance until the last exec has ended |
| An exec left `unknown` | The alias stays draining until its tracer exits; the exec's caller gets `Ended(unknown)` |
| An exec admitted as the main ends | It is stopped as soon as it is registered |

Two choices made while building it:

- **`stop` runs in the supervisor's own scope.** A caller cancelled mid-stop (the app's Remove
  cancelled, for example) used to leave the run marked stopping, which the exit watcher then
  never finished. The stop now carries on and records its outcome.
- **Records:** `role` is always written; `main_instance` only for an exec. Pruning keeps three
  ended runs per role. Records are read in generation order, then request order, since execs
  share their main's generation; `status` shows the newest main.

**The app's Remove** (§10): `DistroOperations` takes the supervisor as `ManagedContainers`.
For a container it runs, Remove shows "Stopping the <name> container…", stops it, and cancels
with "Couldn't stop the <name> container; removal cancelled." if it is still running
afterwards. A terminal session is then ended as before. The session step is skipped when only
the supervisor's container was running, because `SessionManager` learns of the stop a moment
later.

**Crash windows** (§9), on the JVM:

| Row | Test |
|-----|------|
| record written, no spawn or tracer | `ReconcilerTest.aStartingRunWithoutProcessesWasInterruptedWhenItsAppIsGone` (M3a) |
| tracer recorded, tracer gone or alive | `aRunWhoseProcessesAreGoneWasInterrupted…`, `aSurvivingTracerLeavesTheRunUnresolvedAndUntouched` (M3a) |
| `draining` | `aDrainingRunIsReconciledLikeALiveOne` (M3a) |
| main and execs live | `aMainAndItsExecLeftLiveAreEachInterrupted`, `aSurvivingExecLeavesItUnresolved` (new) |
| an unresolved exec blocks `start` and `exec` | `ContainerSupervisorTest.anExecLeftByAnotherAppProcessBlocksStartAndExec` (new) |

Tests: session-core 327 → 350 (supervisor 14, records 3, store 2, reconcile 2, launch
arguments 2), app 72 → 77 (Remove 5).

Commits: `d20476b` and `615af14` are the tests with stubs (CI red: 16 of 347 session-core tests,
then 3 of 77 app tests, fail); `42deaf7` and `8c50989` implement them; `ca4bafe` drops a
flag that repeated the record's observation. From the mutation check: `75db833` adds three
tests (red: records of one generation came back in directory order), `2a3f03b` orders them by
request time within a generation, and `4354d75` drops a redundant condition in Remove.

## Step 3: harness and device checks

The M3a harness (`session-core` test APK, its own `a1-busybox` and `a1-nginx`) gains actions,
and `scripts/explore/m3b.sh` runs §12 of the design with them:

| §12 check | Script check | Harness |
|-----------|--------------|---------|
| nginx running, remove refused, nginx still answers | `remove-held` | `START nginx`, `REMOVE nginx` (exit, tail, nginx's answer) |
| stop nginx, remove, install again | `remove-stopped` | `STOP`, `REMOVE`, `INSTALL` |
| SIGKILL the tracer, removed within 2 s | `kill-remove` | `KILL_REMOVE`: SIGKILL, then `remove` every 200 ms until exit 0, timed from the kill |
| a held login refuses remove; removed after it ends | `login` | `LOGIN` (`pr-cli login a1-busybox -- sleep 600`, descriptors of proot and its guest), `REMOVE short`, `LOGIN_END`, `REMOVE short` |
| `exec nginx -t` | `exec-test` | `EXEC nginx test`: `nginx -t -c /etc/nginx/m3.conf` (its lease is read in `exec-stop`: `nginx -t` ends before the descriptors are read) |
| exec on a stopped container | `exec-stopped` | `EXEC` after `STOP` |
| exec `sleep 3600`, then stop: exec first, then nginx | `exec-stop` | `EXEC nginx sleep` (the exec proot holds `containers/a1-nginx`), `STOP nginx` |
| exec `sleep 3600`, the main ends: exec drained, admission reopens | `exec-drain` | scenario `brief` (busybox `sh -c "echo m3b-brief; sleep 8; exit 3"`), `EXEC brief sleep`, then `START brief` again |
| exec running, kill the app, reopen: both interrupted | `exec-kill-app` | `EXEC nginx sleep`, kill the app, reopen |
| start while the alias installs: never a half-installed start | `install-race` | `INSTALL_RACE`: install `m3b-race` from nginx's cached blobs, `START` every 200 ms while it runs, with the install marker read before and after each, once more after, then remove |

The drain check uses a main that ends by itself instead of killing nginx's master: the
supervisor sees a main end when its tracer exits, and nginx's workers, also tracees, can keep
the tracer alive after the master dies.

## Request 051 (steps 2 and 3 on the device)

Run 2026-12-29 on the same phone and boot as 028 (Android 17), over `adb`, the operator driving
the app's Test; result in `~/nomad-requests/051-device-m3b-exec.result.md`. Commit `5ce6e75`.

| Check | Result |
|-------|--------|
| `remove-held` | `remove` exit 1, "'a1-nginx' is in use"; still installed; nginx still answers `m3-nginx` |
| `remove-stopped` | stopped, removed (exit 0), installed again |
| `kill-remove` | removed **48 ms** after SIGKILL to the tracer, on the first attempt |
| `login` | proot holds `containers/a1-busybox`, its guest holds nothing; `remove` refused while held, exit 0 after |
| `exec-test` | `Exited(code=0)`, "syntax is ok"; record `role` `exec` with `main_instance`; descriptors empty (below) |
| `exec-stopped` | `NotRunning` |
| `exec-stop` | the exec proot holds `containers/a1-nginx`; the exec ended 58 ms before nginx; nothing left |
| `exec-drain` | `brief` exited 3, the exec was `Stopped` 7 ms after the main ended; the next `start` is `Started` |
| `exec-kill-app` | after the reopen, two `Interrupted` records for `a1-nginx`, one `main`, one `exec` |
| `install-race` | 1 `Started` counted during the install, in the requested run and in one of four more; a harness count, settled by request 055 (below) |
| The app's Test, this commit | **94/94** on `alpine:latest` and on Ubuntu 26.04.1 |

`exec-test`'s `nginx -t` ended 56 ms before the harness read its descriptors; the exec lease is
shown instead by the `sleep` execs of `exec-stop`, `exec-drain` (`a1-busybox`) and
`exec-kill-app`.

`install-race` refused 10 to 17 starts with `CONTAINER_NOT_READY` in each of five runs; in two,
the last start, after which the loop saw the install complete, was `Started`, and its
`nginx -v` exited 0. pr-cli removes the install marker only after the container is written
(`install_container`), then prints "Finished." and exits, and `launch` answers `Ready` only
when the marker is absent both before and after it reads the container. The harness counted a
start as during the install until its own `install.isCompleted`, which comes after pr-cli's
exit, so a start between the marker's removal and that point was counted. In the requested
run, that start was requested at …012981 and its `nginx -v` ended at …013141; the start after
the install, at …013244.

The harness now reads the marker before and after each start:
`started_during_install` counts a `Started` with the marker still there after the start
returned (the marker is not put back during an install, so it was there throughout), and
`started_at_finish` one with the marker there before and gone after, reported with its record.
Request 055 runs `install-race` five times with it.

## Request 055 (`install-race` against the install marker)

Run 2026-12-29 on the same phone and boot as 051, commit `140846f`; result in
`~/nomad-requests/055-device-m3b-install-race.result.md`. Five runs as requested, then 20 more
the owner approved because the five did not show 051's case.

| Over 25 runs | Result |
|--------------|--------|
| Starts made with the marker present before and after | **343, all refused** with `CONTAINER_NOT_READY` |
| `started_during_install` | **0** in 25 of 25 |
| `started_at_finish` | 0 in 25 of 25 |
| `started_after_finish` | 1, in run 14: the last start, markers `[false, false]`, its `nginx -v` exited 0 |
| `install_code` 0, `after_started` true, `remove` exit 0 | 25 of 25 |

Run 14's start was requested at …266109 with the marker already gone and ended at …266240, before
the harness saw the install complete; the start after the install came at …266363. That is 051's
case, a start on a written container between the marker's removal and pr-cli's exit, now told
apart from a start during the install. 051's two cases cannot be checked afterwards (that build
did not read the marker); they had the same shape. The case came up in 2 of 5 runs in 051 and in
1 of 25 here, a matter of timing at the install's last moment.

M3b is done: every §12 check holds on the device, with `install-race` counted against the
marker. M4, embedding with a consumer (the hr gateway pilot), is next.
