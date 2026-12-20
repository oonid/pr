# Container engine C1: lifecycle observation probe

> Part of the container engine exploration (`docs/container-engine-exploration.md`, §9.2, §9.5,
> §12 C and §13 M3). Branch `c1/probe`, merged into `explore/container-engine`, never `main`.

**Goal:** observed answers, on the device and in an app process, to what M3's design depends
on. When Android ends the app in each way it can, which of the processes `pr-cli launch`
started (proot tracers and their tracees) survive? What exit evidence does the app get? Can the
app tell a surviving process from a reused PID when it starts again? M3's lock protocol, state
machine and recovery rules (§9.2, §9.5) are designed from these results, not before.

**Decisions this plan follows** (agreed 2026-12-14):
1. Observe first: C1 runs before the M3 design is written.
2. The probe is a foreground service and a trivial activity in `:proot-engine`'s test APK,
   started with `am`, not an instrumented test. Android force-stops a package when its
   instrumentation finishes, so a service started from a test method cannot outlive the run.
   Both components are exported but require `android.permission.DUMP`, which `adb shell`
   holds and ordinary apps cannot obtain.
3. Stop paths that `adb` can drive or the operator can drive through the UI. Reboot and the
   30-minute screen-off run are left out; each needs its own request and the user's consent.

**Throwaway.** Nothing here changes pr-cli, proot, the app or `:proot-engine`'s main code, and no
binary in `jniLibs` changes. What M3 builds is designed from these results, not copied from the
probe.

## The probe

`ProbeService` (`android/proot-engine/src/androidTest/.../c1/`) reuses `A1Harness` (pr-cli path,
its environment, process start) and A1's installed fixtures (`a1-busybox`, `a1-nginx`,
`a1-python`), and writes one JSON line per event to `files/c1/journal.jsonl`.

Actions (`am start-foreground-service -a id.or.oo.pr.engine.c1.<ACTION>`):

| Action | Does |
|--------|------|
| `START --es scenarios a,b,… [--es cycle <label>]` | starts each scenario on its own thread |
| `KILL --es target tracer:<role>` or `guest:<role>` | SIGKILL to that scenario's proot, or to one of its tracees (one that is not proot's direct child, if any) |
| `SNAPSHOT` | every process of the app's UID: PID, PPID, state, start time, tracer, command line |
| `STOP` | `stopSelf()` |

Scenarios, each one `pr-cli launch` (`ProcessBuilder`, as the app starts commands) unless noted:

| Scenario | Command | Learns |
|----------|---------|--------|
| `nginx` | nginx through its entrypoint, `--bind dev-basic`, 127.0.0.1:8083 | a service: readiness, and whether it keeps serving after each stop path |
| `tree` | `sh -c 'sleep 3600 & exec sleep 3601'`, `--bind dev-basic` (015 ran it without) | a guest tree with a grandchild: orphaned descendants |
| `short` | `sh -c 'sleep 5; exit 7'` | a natural exit: the wait result the app gets (7) |
| `pty` | `launch a1-busybox -- sh` under a PTY (`PtyNative`, as the app's terminals); after 2 s it types `echo c1-pty-$((6*7))` and logs `pty_answered` when `c1-pty-42` comes back | the terminal path |
| `lock` | `flock /tmp/c1.lock sleep 3600`, then a second launch with `flock -n` (expect 1) | whether a guest-held lock outlives the app process with its holder |
| `lockcheck` | `flock -n /tmp/c1.lock true` | after a stop path: 0 = free, 1 = still held |
| `pidfd` | Python: `os.pidfd_open(os.getpid())` | whether the app's seccomp filter allows `pidfd_open` (a tracee inherits the app's filter) |

Journal events:
- `service_created`: PID, start time, UID, `boot_id` (or the error reading it), SELinux context
  and seccomp mode.
- `exit_info`: `ApplicationExitInfo` for the package's last five process deaths (reason, status,
  description).
- `previous`: every process recorded by an earlier service process, re-checked by PID **and**
  start time: `SAME`, `REUSED`, `ZOMBIE` or `GONE` (`ProcFacts.identity`, JVM-tested).
- `started` (role, PID, start time), `tracees` (3 s later), `ready`, `exited` (wait result),
  `kill`, `task_removed`, `service_destroyed`, `cycle`, `snapshot`.

`scripts/explore/c1.sh <out> cycle <path>` runs one stop path:
1. clean up;
2. start the activity and every scenario;
3. snapshot: the service's own snapshot, `ps` for the app's UID, `TracerPid` per process,
   whether nginx answers, and the app's `cgroup.freeze`;
4. apply the path;
5. snapshot after 5 s and again after 60 s;
6. start the service again (`lockcheck`), so it reconciles the journal and logs `exit_info`;
7. snapshot, then clean up.

`begin <label>` and `end <label>` do the same around a stop path the operator applies by hand.

## Stop paths

| Path | How | §12 C name |
|------|-----|------------|
| `none` | nothing: the baseline, and `short`'s natural exit | natural exit |
| `kill-guest` | `KILL guest:tree` | terminate just a guest child |
| `kill-tracer` | `KILL tracer:nginx` | terminate just a tracer |
| `stop-service` | `am stopservice` (the process stays) | stop the foreground service |
| `background` | `am stopservice`, then the Home key: the process becomes cached | (added after 015) |
| `kill-app` | `run-as … kill -9 <app pid>` | terminate just the app process |
| `force-stop` | `am force-stop` | force stop |
| swipe | `begin swipe`, the operator swipes the probe away in recents, `end swipe` | swipe the UI |
| Task Manager | `begin task-manager`, the operator stops the app in the notification shade's active-apps list, `end task-manager` | Task Manager Stop |

## Results

### Request 015 (2026-12-20, Android 17, SDK 37, commit `bd92323`)

Steps 1–9 ran, the six adb cycles and the two manual ones; every cycle took 99–101 s and left
no process behind. The journal has 1,033 lines. The app `id.or.oo.pr` was not touched. The
operator fixed one line of `c1.sh` locally before step 4 (Android 17 prints `appId=`, not
`userId=`); that fix is now in the repository.

Each container is a `libproot.so` tracer, a direct child of the app process, with its guests
traced by it. Before every stop path there were three (`tree`, `lock`, `nginx`), and nginx
answered.

| Path | Guests afterwards | nginx | `lock` released | App's evidence |
|------|-------------------|-------|-----------------|----------------|
| `none` | all running | 200 | no | `short` exited 7, `pidfd` 0, contender 1 |
| `kill-guest` | `tree`'s container ended (see below), the others running | 200 | no | `tree` exited 137, proot: `vpid 1: terminated with signal 9` |
| `kill-tracer` | **nginx master and worker still running, untraced, PPID 1** | **200** | no | `nginx` exited 137 |
| `stop-service` | all running, in the same process | 200 | no | `service_destroyed`; `am stopservice` exits 255 although it worked |
| `kill-app` | none, within 5 s | none | yes | `exit_info` reason 2 (signaled), status 9 |
| `force-stop` | none, within 5 s | none | yes | `exit_info` reason 10, `[FORCE STOP] … due to from pid N`; no callback |
| swipe | all running (the process stays, importance 125) | 200 | no | `task_removed` |
| Task Manager | none (first look ~14 s after) | none | yes | `exit_info` reason 10, `[STOP APP] fully stop … by user request`; no callback |

What this answers:
1. **A container lives as long as the app process, not the service.** Stopping the service,
   or the user swiping the task away, leaves every guest running. Anything that ends the
   process ends them all, even a plain `kill -9` sent from outside the system: Android then
   kills the app's whole process group. A guest-held `flock` is released with it.
2. **A tracer's death lets its guests escape.** After SIGKILL to nginx's proot, nginx is
   reparented to init, has `TracerPid: 0`, and keeps serving: outside proot's path translation,
   fake root and seccomp handling, and no longer a child of the app. Only the end of the app
   process removed it. proot does not set `PTRACE_O_EXITKILL`
   (`src/proot/src/tracee/event.c`, `default_ptrace_options`), which makes the kernel kill
   every tracee when its tracer dies.
3. **Killing a guest's main process ends the container**: proot exits 128+9 and says so on
   stderr. The app gets that as the wait result of the process it started.
4. **Task Manager Stop and force stop give no callback.** The only evidence is
   `ApplicationExitInfo` on the next start, which tells them apart by its description. A swipe
   gives `onTaskRemoved` and nothing else.
5. **PID identity:** 747 `previous` re-checks, all `GONE` and none `REUSED`. Every cycle ends in
   a force stop, so this shows the check reports no false survivors, not that it catches one.
6. The app's seccomp filter allows `pidfd_open` (`pidfd` exited 0 in all 8 cycles). Every
   process runs as `untrusted_app_34` with seccomp mode 2.
7. nginx answered 205 ms after `launch` started, in every cycle.

What it left open:
- **`pty` exited 125 within ~15 ms in all 8 cycles**, a `pr-cli launch` failure before proot
  started. The probe discarded the terminal's output, so the error code is unknown. It now
  keeps it, and checks that the shell answers an `echo` through the terminal.
- **`kill-guest` never hit a grandchild.** Without a `/dev` bind, busybox `sh` cannot open
  `/dev/null` for the background job (`can't open '/dev/null'`), so `sleep 3600` never ran:
  it stayed a zombie under `sleep 3601`, and the KILL picked the main process. `tree` now
  launches with `--bind dev-basic`. Plain `launch` without a `/dev` bind is not enough for a
  shell script with `&`; M3 or M4 should decide the default binds.
- **A backgrounded app.** In `stop-service` the activity stayed in front, so the process never
  became cached. Android's cached-app freezer and the low-memory killer act on cached
  processes, so this is the case where guests are frozen or killed with no user action. The
  new `background` path stops the service and presses Home, and every snapshot now reads the
  app's `cgroup.freeze`.

### Request 016 (2026-12-20, same phone and boot, commit `d3cab07`)

Cycles `none`, `kill-guest` and `background`. Nothing left running after any cycle. The
operator's result is `016-device-c1-rerun.result.md` (016 was already taken by another
project's request, so the next request from here takes a free number).

1. **`pty`: a probe bug, not a terminal one.** Its output was
   `pr-cli: launch: CONTAINER_NOT_FOUND: a1-busybox is not installed`. `PtyNative.forkPtyWithPid`
   takes the environment as flat key/value pairs (`"APP_PREFIX", path, …`, as
   `ProotLauncher.buildEnvVars` builds it). The probe passed `"KEY=VALUE"` strings, so pairs
   merged and `APP_PREFIX` became `<prefix>=PROOT_TMP_DIR=<cache>`. The probe now passes pairs.
   The terminal path was not rerun: a PTY child is a direct child of the app process like the
   others, so it falls in the same process group, and M3's device checks start containers
   through the app's own launcher anyway.
2. **Killing a guest's child leaves the container running.** `tree` had both processes
   (`sleep 3601`, parent the tracer; `sleep 3600`, its child). The KILL hit `sleep 3600`;
   `sleep 3601` and the tracer kept running and `tree` never exited. The killed child stayed a
   **zombie** under `sleep 3601`: a guest has no init, and a main process that never waits
   leaves its dead children unreaped until the container ends.
3. **Backgrounded with the service stopped and the screen on, nothing was frozen or killed in
   60 s.** `cgroup.freeze` read `0` in every snapshot (the app keeps its own cgroup,
   `/apps/uid_<n>/pid_<n>`); nginx answered and every process stayed. 60 s with the screen on
   is not long enough to rule out the freezer or the low-memory killer later, or with the screen
   off: M3 should keep the foreground service while any container runs rather than rely on
   this.

## Conclusions for M3

- A container's lifetime is bounded by the app process. The foreground service is what keeps
  that process alive and ranked when the UI is gone; stopping it does not stop containers, so
  M3 must stop them explicitly when it means to.
- Every way the process ends (kill, force stop, Task Manager Stop) also ends every container.
  Force stop and Task Manager Stop give no callback; the evidence is `ApplicationExitInfo` on the
  next start, plus PID and start-time checks of what was recorded.
- A tracer that dies leaves its guests running untraced under init until the process ends.
  `PTRACE_O_EXITKILL` in proot's options closes that.
- A dead main process ends its container with proot's exit status (128 + signal); a dead child
  does not, and may remain a zombie.
- `pidfd_open` works under the app's seccomp filter.
