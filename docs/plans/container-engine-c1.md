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
| `tree` | `sh -c 'sleep 3600 & exec sleep 3601'` | a guest tree with a grandchild: orphaned descendants |
| `short` | `sh -c 'sleep 5; exit 7'` | a natural exit: the wait result the app gets (7) |
| `pty` | `launch a1-busybox -- sh` under a PTY (`PtyNative`, as the app's terminals) | the terminal path |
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
3. snapshot: the service's own snapshot, `ps` for the app's UID, `TracerPid` per process, and
   whether nginx answers;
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
| `kill-app` | `run-as … kill -9 <app pid>` | terminate just the app process |
| `force-stop` | `am force-stop` | force stop |
| swipe | `begin swipe`, the operator swipes the probe away in recents, `end swipe` | swipe the UI |
| Task Manager | `begin task-manager`, the operator stops the app in the notification shade's active-apps list, `end task-manager` | Task Manager Stop |

## Results

Recorded from the device request.
