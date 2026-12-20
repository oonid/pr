# Design Spec: M3, supervised lifecycle

**Date:** 2026-12-20
**Branch:** `m3/design`, from `explore/container-engine` at `5c9ce69`
**Inputs:** [exploration report](../container-engine-exploration.md) §9.1–§9.3, §9.5, §12 C and
§13; [C1 plan and results](../plans/container-engine-c1.md) (requests 015 and 016, on PR #89);
[M2 design](container-engine-m2.md).

## 1. Goal

Let the app start an installed OCI container's default program **in the background**, keep it
running while the app process lives, stop it with the image's stop signal and a grace period,
record how it ended, and on the next app start tell the truth about runs that ended while
nobody was watching. M2's `pr-cli launch` is the primitive; M3 adds the supervisor around it.

This is the first half of the roadmap's M3 (§13): "main and auxiliary generation model, locks,
bounded logs, observed exits and stop/recovery semantics using existing Android sessions".
**M3 is split in two** (decision 2 below):

### In scope (M3a)

1. proot kills every tracee when the tracer dies (`PTRACE_O_EXITKILL`, §4).
2. A container supervisor in `:session-core`: one managed main instance per container,
   `start`, `stop`, status, an observed exit, a bounded log (§5–§8).
3. A runtime record per run, and reconciliation on the next app start (§7, §9).
4. The foreground service stays up while any managed container runs (§10).
5. `/dev` basics bound by default for a managed start (§5.2).
6. Device acceptance through the stop paths C1 used, plus the stop policy (§12).

### Out of scope

| Item | Where |
|------|-------|
| The cross-process lock protocol (§9.2): admission and filesystem-use locks, `remove`/`reset` excluded while a container runs, store locks | M3b |
| `exec` (auxiliaries into a running main), drain of auxiliaries on stop | M3b |
| Races between start, stop, exec and remove across processes; crash during spawn hand-off | M3b |
| `pidfd`-based signalling (§6.3) | M3b |
| An app UI for start and stop; hr gateway as a managed container | M4 |
| Restart policies, health checks beyond nginx-style readiness, ports | later (§13 DEFER) |
| Reboot, and a 30-minute screen-off run | each its own device request with the user's consent |

`login`, terminal sessions, command sessions and `pr-cli launch` keep working as they do. A
managed container is a third kind of running thing next to sessions and tasks.

## 2. What C1 settled

| Observation (015, 016) | Consequence for M3 |
|------------------------|--------------------|
| Stopping the service and swiping the task leave every guest running in the same process | Stopping containers is the supervisor's job; the service's end is not a stop |
| A kill, force stop or Task Manager Stop ends every guest within 5 s (Android kills the app's process group); a guest-held `flock` is released | After a new process starts, a run recorded as live in an earlier process is gone, unless identity says otherwise |
| Force stop and Task Manager Stop give no callback; `ApplicationExitInfo` on the next start has reason 10 with distinct descriptions; `kill -9` gives reason 2, status 9 | The outcome of such a run is `interrupted, exit unknown`, with the exit-info reason as context |
| A SIGKILLed tracer leaves its guests running untraced under init until the process ends | proot must set `PTRACE_O_EXITKILL` (§4) |
| A guest's main process dying ends the container with `128+signal`; a child dying does not, and stays a zombie | The main's exit is the container's exit; zombies are a guest matter (no init), not a supervisor one |
| A plain `launch` has no `/dev/null`; `sh` cannot start a background job | Managed start binds `dev-basic` by default (§5.2) |
| `pidfd_open` works under the app's seccomp filter | Available for M3b |
| PID plus start time told 747 dead processes from live ones with no false survivor | The identity check (§9) uses PID, start time, UID and boot id |
| Backgrounded with the service stopped, nothing was frozen or killed within 60 s (screen on) | Not relied on: the service stays foreground while a container runs |

## 3. Decisions agreed 2026-12-20

1. **proot sets `PTRACE_O_EXITKILL`**, checked on the device by repeating C1's kill-tracer path.
2. **M3 splits** into M3a (this document's scope) and M3b (locks, `exec`, races).
3. **The foreground service stays up while any managed container runs.** A dead app process is
   taken as proof that its containers ended; on the next start an unfinished run becomes
   `interrupted, exit unknown` once the identity check confirms nothing survived. No UID-wide
   kill as cleanup.
4. **Managed `start` binds `/dev` basics by default**; plain `pr-cli launch` stays as it is.

## 4. proot: kill the tracees when the tracer dies

`src/proot/src/tracee/event.c` sets `default_ptrace_options` on the first tracee and lets the
kernel copy them to every auto-attached child (`TRACEFORK`, `TRACEVFORK`, `TRACECLONE`). Add
`PTRACE_O_EXITKILL` (`0x00100000`, Linux 3.8) to that set, and define it in `compat.h` next to the
other options. Both `PTRACE_SETOPTIONS` calls (with and without `TRACESECCOMP`) then carry it.

- **Effect:** if proot dies for any reason, including SIGKILL, the kernel sends SIGKILL to every
  process it traces. `--kill-on-exit` still covers proot's own orderly exit.
- **Guest-level ptrace** (`strace` or `gdb` inside a guest) is emulated by proot
  (`src/proot/src/ptrace/`); the guest's options are kept in `as_ptracee.options` and never
  reach the kernel, so a guest cannot clear `EXITKILL`, and a guest asking for `EXITKILL` keeps
  its emulated meaning. The ptrace-emulation path needs no change; its tests in the integration
  suite must still pass.
- **Test first (red):** a fifth case in pr-cli's `exit` suite (`run_exit_suite` in
  `src/pr-cli/src/cmd_test.rs`), since only pr-cli can kill proot from outside: start proot with
  `/bin/sh -c 'sleep 30 & exec sleep 31'`, find its tracees by `TracerPid`, SIGKILL proot, and
  expect every tracee gone (or a zombie) within 2 s. It fails on today's proot (C1 saw the guests
  live on) and passes with the option. It runs on the device through the app's Test; the host
  `cargo test` gets a unit test for the tracee-finding and the wait.
- Binaries rebuilt by CI and committed with the change, as for every proot change.

## 5. Managed start

### 5.1 API

`:session-core` gains a `ContainerSupervisor`, owned by the `SessionHost` like `SessionManager`:

```kotlin
class ContainerSupervisor(...) {
    fun start(alias: String, options: StartOptions = StartOptions()): StartResult
    fun stop(alias: String, graceMs: Long? = null): StopResult
    fun status(alias: String): ContainerStatus
    val running: StateFlow<List<String>>
    fun reconcile(): List<Reconciled>
}

data class StartOptions(
    val args: List<String> = emptyList(),
    val binds: Set<String> = setOf("dev-basic"),
    val graceMs: Long = DEFAULT_GRACE_MS,
)
```

Names are candidates; the shape is what matters. One main instance per alias: `start` on an
alias that is `starting`, `live` or `draining` returns `AlreadyRunning` with its instance id.

As built (step 3, PR #94): the supervisor is owned by `App`, not by `SessionHost`. `start`, `stop` and
`stopAll` are suspend functions; `status` returns the record and the last 4 KiB of the log.
Reconciliation runs from `App.onCreate` through `Reconciler` rather than a supervisor method.
`StartResult.Failed` carries pr-cli's code, or one of the supervisor's own: `INVALID_NAME`,
`PLAN_UNREADABLE`, `STOP_SIGNAL_UNSUPPORTED`, `SPAWN_FAILED`, `RECORD_UNWRITABLE`, or `PLAN_CANCELLED` when the caller is
cancelled while the plan is read.

### 5.2 How it starts

1. Under the alias's in-process lock, write the runtime record (§7) with `desired: run`,
   `observation: starting`, a new instance id and generation, the boot id and the app's PID and
   start time. **The record is on disk before anything is spawned.**
2. Ask for the plan: `pr-cli launch <alias> --plan --json [--bind …] [-- args]`. A plan error
   ends the run as `failed` with pr-cli's code (`CONTAINER_NOT_FOUND`, `USER_UNSUPPORTED`, …) and
   message; nothing is spawned. The plan supplies the stop signal (`stop_signal`) and the program
   for the status.
3. Start `pr-cli launch <alias> --json --bind dev-basic [--bind …] [-- args]` as a child of the
   app process, with the environment `ProotLauncher` uses. pr-cli execs proot, so the child's PID
   is the tracer's. Record the tracer's PID and start time.
4. Once proot's direct child appears (the guest main), record its PID and start time and move
   to `live`.
5. If the child exits 125–127 and its last output line is pr-cli's JSON error, the run is
   `failed` with that code; otherwise any exit is the main's exit (§6.2).

`dev-basic` gives `/dev/null`, `/dev/zero`, `/dev/urandom` and `/dev/random`, the set M2 already
validates. A caller can drop it by passing a `binds` set without it.

### 5.3 Standard streams

A managed container runs **without a terminal** by default (§14, confirmed): stdin is
`/dev/null`, stdout and stderr go to one pipe that feeds the log (§8). This is what an image's
default program expects when it runs as a service, and it avoids a terminal's CRLF output,
colours and job-control signals. A later `tty` option can start it through `PtyNative` as
command sessions do.

## 6. Stop

### 6.1 Policy

`stop(alias, graceMs)`:
1. Under the alias's lock, set `desired: stop`, `observation: draining`, persist.
2. Recheck the guest main's identity (PID, start time, parent = the recorded tracer) and send the
   plan's stop signal to it (`SIGTERM` when the image names none). Only the main: the image chose
   that signal for it, and `--kill-on-exit` ends the rest when it exits.
3. Wait up to `graceMs` (default 10 s, Docker's default) for the tracer to exit.
4. Then SIGKILL the main (identity rechecked), wait 2 s.
5. Then the existing backstop: `quitThenKill` on the tracer (SIGQUIT, then SIGKILL to the tracer
   and every tracee found by `TracerPid`). With `EXITKILL`, killing the tracer alone suffices.
6. Persist the outcome: `stopped` (exited within the grace), `killed` (after SIGKILL), or
   `unknown` (the tracer did not exit within the last wait; the record keeps `draining` and the
   alias refuses a new start until a later reconcile resolves it).

`stop` on an alias that is not running returns `NotRunning` and changes nothing. `stop` during
`starting` waits for the spawn to finish (or fail) and then stops it. The notification's End All
stops every managed container with this policy, as it ends every session.

### 6.2 Observed exit

The supervisor waits for its child (the tracer) and records its status:

| Wait status | Recorded as |
|-------------|-------------|
| 0–125 | `exited`, that code |
| 126, 127 with pr-cli's JSON error | `failed`, pr-cli's code |
| 126, 127 without it | `exited`, that code (the guest's own "cannot execute" or "not found") |
| 128+n | `exited`, code 128+n, with `signal: n` as proot's reading (a program may also exit with such a code itself; proot's stderr line `vpid 1: terminated with signal n` in the log tells them apart) |

Whether the exit followed a stop request is recorded beside it (`after_stop: true`, and which
step of §6.1 it followed).

As built (step 3): the outcome says it instead. A run that ends during a stop is `stopped` (within
the grace) or `killed` (after SIGKILL), and its exit status is not kept.

### 6.3 Signalling safely

Every signal to a guest process goes through one function that rereads `/proc/<pid>/stat` and
checks the recorded start time and parent immediately before `kill`. A guest PID can only be
reused after proot reaps it, and the main's death ends the container within milliseconds, so the
remaining window is small; M3b replaces the recheck with `pidfd_open` plus `pidfd_send_signal`
where the kernel has them. The tracer is the app's own child and is never reaped before its
status is recorded, so its PID cannot be reused while it is signalled.

## 7. Runtime record

One JSON file per run in the app's no-backup directory: `noBackupFilesDir/pr-runtime/<alias>/`.
Outside every rootfs and every default bind; not copied by Auto Backup, because a record of
processes means nothing on another device.

| Field | Meaning |
|-------|---------|
| `schema` | 1 |
| `alias`, `instance`, `generation` | the container, a random 128-bit id, a per-alias counter |
| `desired` | `run` or `stop` |
| `observation` | `starting`, `live`, `draining`, `ended` |
| `outcome` | when ended: `exited` (code, signal), `failed` (pr-cli code, message), `stopped`, `killed`, `interrupted` (exit unknown), `unknown` |
| `boot_id`, `app` | boot id; the app process's PID and start time |
| `tracer`, `main` | PID and start time of each, when known |
| `plan` | program, argv, stop signal, binds (from the plan) |
| `times` | requested, started, live, stop requested, ended (wall clock and elapsed-realtime) |
| `context` | for `interrupted`: the matching `ApplicationExitInfo` reason, status and description |

Writes are atomic (write a temporary file, `fsync`, rename). Every transition happens under the
alias's in-process lock, so a late exit callback cannot overwrite a newer generation: a callback
carries its generation and is dropped if the record has moved on. Three ended records per alias
are kept, with their logs; older ones are removed.

## 8. Logs

The child's merged output goes to `pr-runtime/<alias>/<instance>.log`, at most 1 MiB, then rotated
once to `.log.1` (so at most 2 MiB per run). The reader thread never blocks the child: if the
write fails, output is dropped and the failure counted in the record. `status` returns the last
lines; the whole file is readable for the UI later.

As built (step 3): the count of dropped bytes stays in memory (`ContainerLog.dropped`); the record
does not carry it yet.

## 9. Reconciliation on app start

`reconcile()` runs once per app process, off the main thread, before the supervisor accepts a
`start`. For every record not `ended`:

1. **Different boot id:** `interrupted`, exit unknown, context "reboot".
2. **Same boot, recorded `app` process is this process:** nothing to do (the supervisor's own run).
3. **Same boot, earlier process:** check the recorded tracer and main by PID, start time and UID.
   - Both gone (or reused): `interrupted`, exit unknown. The context is the `ApplicationExitInfo`
     whose PID and time match the recorded app process, when there is one.
   - Either still the same process: **unresolved**. Shown as running but unmanaged; never
     signalled automatically; the alias refuses `start`. An explicit `stop` acts on it with
     identity rechecks. C1 never saw this case, so it is a guard, not a path.

The identity check is a JVM-tested function over a `ProcFs` (`ProotProcesses` already reads
`/proc` through one); C1's `ProcFacts` showed the parsing, and this is a new production
implementation, not a copy of the probe.

## 10. Foreground service

`SessionService` already stays foreground while `SessionManager.running` or its tasks are
non-empty. The supervisor's `running` flow joins them: the service starts when the first managed
container starts and stops when the last one ends. The notification counts containers with the
sessions. The "keep CPU awake" toggle covers them as it covers sessions. Stopping the service
never stops a container (C1); only the supervisor does.

As built (step 3): the app feeds `ContainerSupervisor.running` to `SessionManager.setManaged`, which
merges it into `running` (one entry per name), and End All reaches the supervisor through
`SessionManager.onEndAll`, which calls `stopAll`.

## 11. Testing (repository policy)

- **Red first** for each behaviour: the identity check, record transitions and generations,
  the stop policy's steps (with a fake clock, fake `ProcFs` and a recording signal function),
  the wait-status table, plan errors, log rotation, reconciliation cases 1–3.
- **Mutation check by hand** on the Kotlin (change a comparison or a branch, see a test fail);
  survivors noted in the PR. `cargo-mutants` is not installed here; the pr-cli test helper is
  checked by hand the same way.
- **proot** change: the new exit-suite case, red on the device before the change (C1 is that red
  already) and green after; the integration suites (91 runs) must stay green.
- Counts in `AGENTS.md` and `docs/integration-tests.md` move with the new tests.

## 12. Device acceptance (a request after the code lands)

A harness like C1's: a service in a test APK, guarded by `android.permission.DUMP`, driven by a
script with `am`, but calling the real `ContainerSupervisor` instead of the probe's
`ProcessBuilder`. Fixtures as in A1 (`a1-busybox`, `a1-nginx`).

| Check | Expect |
|-------|--------|
| start nginx, then status | `live`; nginx answers on its port; the record has tracer and main |
| start the short command (`exit 7`) | `exited 7`; log holds its output |
| start an alias that is not installed | `failed CONTAINER_NOT_FOUND`; nothing spawned |
| stop nginx | `stopped` within the grace; no process left |
| stop a guest that ignores SIGTERM (`trap '' TERM; sleep 3600`), grace 2 s | `killed`; no process left |
| SIGKILL nginx's tracer | **every nginx process gone** within 2 s (`EXITKILL`); outcome `exited 137` or `killed` |
| kill the app process, start again | reconcile: `interrupted`, context reason 2 |
| force stop, start again | `interrupted`, context reason 10 `[FORCE STOP]` |
| swipe the task away | still `live`, nginx answers |
| Task Manager Stop (by hand), start again | `interrupted`, context `[STOP APP] … by user request` |
| a record naming a live unrelated PID with another start time | reconcile reports it gone (reused); nothing signalled |
| start the same alias twice | the second returns `AlreadyRunning` |
| app's Test on Alpine and Ubuntu | all runs pass, including the new exit case |

Result (request 027, 2026-12-20, Android 17): every row as expected. Stop took 77 ms, the
stubborn guest was killed after 2025 ms, and after a SIGKILL of the tracer both tracees were gone
within 105 ms (recorded `exited 137`). Reconciliation recorded reason 2 (empty description) for a
killed process and reason 10 for force stop and Task Manager Stop, each with its own description,
and restarted nothing. The app built from the same commit passed Test 92/92 on Alpine and Ubuntu.
Details in the plan, step 4.

## 13. M3b, for orientation

The §9.2 protocol: stable lock files outside removable directories, one `flock` primitive
shared by Rust and Kotlin, admission and filesystem-use locks, `remove`/`reset` refusing a
running container, `exec` with drain on stop, the spawn hand-off crash windows, and pidfd
signalling. Designed after M3a's device results. Designed in [`container-engine-m3b.md`](container-engine-m3b.md).

## 14. Smaller decisions (confirmed 2026-12-20, as recommended)

1. **No terminal by default** for a managed start (§5.3); a `tty` option later.
2. **Runtime records and logs in `noBackupFilesDir/pr-runtime/`** (§7), bounded at 2 MiB of log
   per run and three ended runs per alias.
3. **Default grace 10 s**, caller-settable (§6.1).
4. **The acceptance harness lives in `:session-core`'s test APK**, with A1's fixture installer
   moved to a test-fixtures source set both test APKs share (§12). The app `id.or.oo.pr` is not
   touched until M4.

## 15. Order of work

| Step | Content | PR |
|------|---------|----|
| 1 | proot `PTRACE_O_EXITKILL` + exit-suite case 5 + rebuilt binaries; device run of the app's Test and C1's kill-tracer cycle | one PR, one device request |
| 2 | Identity check, runtime record and reconcile (JVM only) | one PR |
| 3 | Supervisor start, stop policy, wait-status table, logs; foreground-service wiring | one PR |
| 4 | Acceptance harness and script | one PR, then the device request for §12 |
