# Design Spec: M3b, locks, exec and races

**Date:** 2026-12-20
**Branch:** `m3b/design`, from `explore/container-engine` at `d0e191c`
**Inputs:** [exploration report](../container-engine-exploration.md) §9.1–§9.3 and §9.5;
[M3a design](container-engine-m3.md) and its device result (request 027,
[M3a plan](../plans/container-engine-m3.md) step 4); `src/pr-cli/src/install_marker.rs`,
`commands_extra.rs`, `login.rs`, `launch.rs`, `cmd_test.rs`; the app's `DistroOperations`.

## 1. Goal

A container that is running cannot be removed, reset, renamed or restored over, by the app or
by any `pr-cli` caller, and the refusal says so. A managed container can run commands beside
its main program (`exec`), and stopping the container, or its main ending, ends those commands
first. The windows where the app can die between deciding to start and knowing what it started
are named and tested.

This is the second half of the roadmap's M3 (§13): "main and auxiliary generation model, locks
… races, drain and no unsafe delete or signal on ambiguous recovery".

### In scope (M3b)

1. A run lease: every proot that `pr-cli` starts holds the container's lock, shared, for as
   long as its tracer lives (§4, §5).
2. Destructive operations refuse a container in use, with a message that names the cause, and
   `launch` refuses a container being changed with `CONTAINER_BUSY` (§6).
3. `exec` in the supervisor: auxiliaries into a live managed main, recorded and drained (§7, §8).
4. The crash windows of start and exec, tested on the JVM (§9).
5. The app's Remove stops a managed container through the supervisor (§10).
6. Device acceptance (§12).

### Out of scope

| Item | Where |
|------|-------|
| `pidfd` signalling | later (decision 4) |
| A second supervisor process; admission across processes | not needed while the app is one process (decision 6) |
| Store locks and image GC (exploration §9.2 item 5, §8.6) | M5 |
| Separate permanent lock files (exploration §9.2's candidate) | not needed (decision 1) |
| A terminal for `exec`; `attach` | later, with the `tty` option (M3a §14.1) |
| An app UI for start, stop and exec | M4 |
| Excluding backup while a container runs | not done (decision 6) |

## 2. What M3a and the code settled

| Fact | Consequence for M3b |
|------|---------------------|
| pr-cli already coordinates with `flock`: an install marker file (`.<alias>.pr-cli-installing`, exclusive) and a lock on the container directory itself (`ContainerLock`: exclusive for install, remove, rename, restore; shared for backup), retried 10 × 20 ms, with a dev/inode recheck after locking | One primitive exists and works across processes; M3b extends who takes it instead of adding another |
| `login`, `launch` and `test` take no lock; nor does `copy`, which copies files into and out of containers | `remove` or `reset` can wipe the rootfs under a running guest today |
| Every proot the app starts goes through `pr-cli login` (terminal sessions, `ProotSessionFactory`, `ProotLauncher`) or `pr-cli launch` (the supervisor) | A lock taken in pr-cli covers every path, with no native code in the app |
| `login` and `launch` exec proot, so the tracer is the process the caller spawned | A lock held by the tracer lives exactly as long as the tracer |
| proot reads `--guest-env-fd` and closes it before the guest starts | An fd option in proot's CLI is an existing pattern |
| A SIGKILLed tracer takes its tracees with it: none left 105 ms later (027) | A lease held by the tracer is released at most about 100 ms before the last guest process dies |
| Kill, force stop and Task Manager Stop end every app process, guests included; reconcile records `interrupted` (027) | The app cannot die and leave a spawned child behind it; the crash windows reduce to records (§9) |
| A guest-held `flock` is released when the app dies (C1) | Leases never outlive the processes that hold them |
| `pidfd_open` works under the app's seccomp filter (C1) | Possible later; Java has no API for it |
| Since M3a, `SessionManager.running` includes managed aliases, but `DistroOperations.remove` only ends sessions, then waits for the alias to leave `running` | Removing a running managed container would time out with "Couldn't stop"; latent until M4 gives the app a start button |

## 3. Decisions agreed 2026-12-20

1. **Reuse the existing directory lock.** Every proot start takes `ContainerLock` shared; the
   destructive operations keep taking it exclusive and now refuse with a message that names a
   container in use. No new lock files. The CLI never kills anything to get the lock.
2. **The tracer holds the lease.** `login` and `launch` pass the locked descriptor to proot
   with `--lease-fd=N`; proot marks it close-on-exec, so the tracer keeps it and no guest
   program inherits it. Released when the tracer exits.
3. **A minimal `exec`.** No terminal; its own tracer, record and log; its own lease; drained
   before the main on stop and after the main ends by itself; the call returns the command's
   outcome, and cancelling the call stops it.
4. **No pidfd.** The PID, start time and parent recheck before each signal stays (M3a §6.3).
5. **Crash windows by tests and argument**, no new mechanism (§9).
6. **Backup stays allowed while a container runs** (shared lock, unchanged). No admission
   across processes. The app's Remove stops a managed container through the supervisor.

## 4. The lock

The primitive is `flock(2)` on the container directory, opened `O_RDONLY | O_DIRECTORY |
O_NOFOLLOW`: `containers/<alias>` for OCI installs, `installed-rootfs/<distro>` for legacy ones
(the directories `ContainerLock` already locks). A missing directory is not locked and the
caller sees "not installed". After locking, the descriptor's dev and inode are compared with
the path's, so a directory removed and created again is never mistaken for the locked one.
All attempts are non-blocking with the existing 10 × 20 ms retry.

| Operation | Lock | Change |
|-----------|------|--------|
| `login` | shared, held by the tracer (lease) | new |
| `launch` (managed main, `exec`, plain) | shared, held by the tracer (lease) | new |
| `test` | shared, held by `pr-cli test` until its last proot ends | new |
| `copy` | shared on each container named on either side, while it copies | new |
| `backup` | shared | unchanged |
| `install`, retrying an interrupted install | marker + exclusive | message only |
| `remove`, `reset` | marker + exclusive | message only |
| `rename`, `restore` | marker(s) + exclusive | message only |
| `inspect-install`, `list`, `clear-cache` | none | unchanged |

Shared holders coexist: two terminal sessions, a managed main with its execs, a session and a
backup. Any shared holder makes the exclusive operations fail busy, and an exclusive holder
makes a start fail busy.

`ContainerLock::exclusive` today turns a busy lock into "a backup of 'X' is running". It becomes
"'X' is in use: a session, a running container, a test or a backup holds it. Stop it and try
again." The process exit status stays 1 and no JSON is added to these legacy commands (§9.4 of
the exploration: their output and exit behaviour are a contract).

## 5. proot: `--lease-fd`

```
--lease-fd=N   keep descriptor N open in proot itself; no tracee inherits it
```

The handler checks that N is an open descriptor (as `--guest-env-fd` does) and sets
`FD_CLOEXEC` on it. proot starts the first tracee with fork and execve, so the descriptor closes
in the tracee at that execve and stays open in the tracer, which never execs again. The
option may be given more than once. Nothing else in proot reads the descriptor.

pr-cli takes the lock, clears close-on-exec on that one descriptor and execs proot with
`--lease-fd=<n>`. `login` and `launch` lock after their checks and before building the proot
command, then recheck under the lock that the container is still installed (its rootfs, and for
OCI its `manifest.json`); a container removed meanwhile is "not installed", as before. `test`
spawns proot rather than exec'ing it, so it holds the lease in its own process instead and
passes no option.

Rust's `Command` marks every other descriptor close-on-exec, so only the lease reaches proot.

## 6. pr-cli errors

| Caller | When | Result |
|--------|------|--------|
| `launch --json` | the lock is held exclusive (install, remove, rename or restore running) | `{"schema":1,"error":{"code":"CONTAINER_BUSY",…}}`, exit 125 |
| `launch --plan` | as now: no lock, no lease | unchanged |
| `login` | the lock is held exclusive | the message above, exit 1 |
| `test` | the lock is held exclusive | the message above, exit 1 |
| `remove`, `reset`, `rename`, `restore`, `install` | any holder | the message above, exit 1 |

The supervisor maps `CONTAINER_BUSY` to `StartResult.Failed`, as every other launch error.

## 7. `exec`

### 7.1 API

```kotlin
data class ExecOptions(val env: Map<String, String> = emptyMap(), val cwd: String? = null, val graceMs: Long = 10_000)

sealed interface ExecResult {
    data class Ended(val instance: String, val outcome: Outcome, val log: String) : ExecResult
    data class Failed(val instance: String?, val code: String, val message: String) : ExecResult
    data object NotRunning : ExecResult
}

suspend fun ContainerSupervisor.exec(alias: String, argv: List<String>, options: ExecOptions = ExecOptions()): ExecResult
```

`argv` is the guest program and its arguments, not a shell line. `log` is the tail of the
command's own log (4 KiB), as for a main. Cancelling the coroutine runs the stop sequence on that
command (SIGTERM, grace, SIGKILL, tracer), records the outcome, then rethrows.

### 7.2 Start

Under the alias's mutex:

1. The alias must have a main that is `live` and not draining; otherwise `NotRunning`.
2. A record is written before the spawn (`starting`), as for a main.
3. Spawn `pr-cli launch <alias> --json --entrypoint <argv[0]> --bind dev-basic [--env K=V]…
   [--cwd D] -- <argv[1..]>`, stdin `/dev/null`, stderr into stdout, into
   `pr-runtime/<alias>/<instance>.log`.
4. The tracer is the spawned process, the guest's first process is found as for a main, and the
   record becomes `live`.

The mutex is released before waiting for the command, so stop and other execs are not blocked.
An exec does not appear in `running`: the foreground service is already up for its main.

### 7.3 Record

The runtime record gains two fields; the schema number stays 1 and a record without them reads
as a main:

| Field | Main | Exec |
|-------|------|------|
| `role` | `"main"` | `"exec"` |
| `main_instance` | absent | the instance of the main it ran beside |

An exec record shares the main's generation. Pruning keeps three ended runs per alias **per
role**, so execs cannot push the last mains out. Reconcile treats an exec record as it treats a
main (§9 of M3a): a surviving one is unresolved and the alias refuses `start` and `exec`.

## 8. Stop and main exit with auxiliaries

**Stop.** Under the mutex the main is marked `draining` (the fence; a later `exec` returns
`NotRunning`), and the set of live execs is taken. Each exec gets its own stop sequence in
parallel: SIGTERM after the identity recheck, its own `graceMs`, SIGKILL, 2 s, `quitThenKill` on
its tracer, 2 s. When every exec has ended or is unknown, the main gets its M3a sequence
unchanged. An exec left unknown keeps the alias draining, as an unknown main does.

**Main exits by itself.** The waiter records the main's exit, marks the generation draining and
runs the same exec sequence. Admission reopens when the last exec has ended.

**End All** calls `stopAll`, which stops each alias as above. Exec outcomes are recorded as for
a main: `stopped` or `killed` when the supervisor ended it, `exited` with code and signal when
it ended by itself.

## 9. Crash windows

Android ends every process of the app when the app process dies (027: kill, force stop, Task
Manager Stop), so no spawned child outlives the supervisor. What remains is what the records say:

| The app dies … | Record left | Reconcile | Test |
|----------------|-------------|-----------|------|
| after the record, before the spawn | `starting`, no tracer | `interrupted`, app-exit context | JVM |
| after the spawn, before the tracer is written | `starting`, no tracer | `interrupted` (the tracer died with the app) | JVM |
| after the tracer, before the main is found | `starting`, tracer only | `interrupted` if the tracer is gone; unresolved if it is the same process | JVM |
| while `draining` | `draining` | `interrupted` | JVM |
| with execs live | main and exec records `live` | each `interrupted` | JVM, device (kill-app with an exec) |

In every row the lease was held by a process that is gone, so the lock is free again and remove
works on the next start. A record found unresolved keeps refusing `start` and `exec` until an
explicit `stop`, as in M3a.

## 10. The app's Remove

`DistroOperations.remove` first asks the supervisor whether the alias has a managed main. If it
has, it calls `stop(alias)` and waits for `Ended`; on `NotRunning` it continues, and if the
container is still draining afterwards it cancels with "Couldn't stop the <name> container;
removal cancelled." Terminal sessions are ended as today. If `pr-cli remove` still meets a holder (a
session the app does not own, a backup), the message from §4 is shown in the operation's lines.

## 11. Testing

- **Red first** for each behaviour, as in M3a.
  - proot: two new cases in the `exit` suite, run by pr-cli itself:
    `lease_released_with_tracer` (a login-style proot holds the lease; an exclusive lock fails;
    SIGKILL the tracer; the exclusive lock succeeds within 2 s) and `lease_not_in_guest`
    (no file descriptor of the guest's processes, read from `/proc/<pid>/fd` on the host side,
    is the container directory). The second is shown red on the device first: a commit where
    pr-cli passes the locked descriptor to proot without `--lease-fd` leaves it open in the
    guest, because nothing sets close-on-exec on it.
  - pr-cli: unit tests for taking the lease, clearing close-on-exec on that descriptor only,
    the recheck under the lock, `CONTAINER_BUSY`, the new busy message, `copy`'s shared lock.
  - Kotlin: exec start, `NotRunning`, the fence, drain order, cancellation, the record's new
    fields and their absence, pruning per role, the crash-window rows, the app's Remove.
- **Mutation:** `cargo-mutants` is not installed here, so the pr-cli changes get a hand mutation
  check like the Kotlin; survivors noted in each PR.
- Counts move: the app's Test goes from 83 tests and 92 runs to 85 and 94.

## 12. Device acceptance

The M3a harness gains an `EXEC` action, a `REMOVE` action (runs `pr-cli remove` and reports its
exit and output) and a `LOGIN` scenario (a held `login` with `sleep`).

| Check | Expect |
|-------|--------|
| nginx running, `REMOVE a1-nginx` | refused, the in-use message; nginx still answers |
| stop nginx, `REMOVE` | removed; then `fixtures` installs it again |
| nginx running, SIGKILL the tracer, `REMOVE` | removed within 2 s of the kill |
| `LOGIN` held, `REMOVE a1-busybox` | refused; after the login ends, removed |
| `exec` `nginx -t` in the running nginx | `Ended`, `exited 0`, log holds `syntax is ok` |
| `exec` on a stopped container | `NotRunning` |
| `exec` `sleep 3600`, then stop nginx | the exec ends first (`stopped`), then nginx `stopped`; no process left |
| `exec` `sleep 3600`, then nginx's main is killed | the exec is drained (`stopped`); admission reopens |
| `exec` running, kill the app, start the service | main and exec both `interrupted` |
| an install of a new alias running, `START` of it | `CONTAINER_BUSY` or not installed, never a half-installed start |
| the app's Test on Alpine and Ubuntu | 94/94, with the two new exit cases |

## 13. Later

- **pidfd.** `pidfd_open` and `pidfd_send_signal` would remove the last gap between the identity
  recheck and the signal. It needs JNI, and kernels older than 5.3, possible on Android 11
  devices, lack it, so the PID path stays as the fallback either way.
- **Admission across processes.** If a second process ever starts managed containers, the
  per-alias mutex becomes a lock file under `pr-runtime/<alias>/`, taken around the record write
  and the spawn.
- **Backup consistency.** A backup of a running database is a copy of files in motion. If a
  consumer needs a consistent backup, it stops the container first, or backup gains an option
  that takes the lock exclusive.

## 14. Order of work

| Step | Content | PR |
|------|---------|----|
| 1 | The two exit-suite cases and pr-cli leases for `login`, `launch`, `test` (red commit: the descriptor passed without `--lease-fd`); proot `--lease-fd` (green); `copy`'s lock, `CONTAINER_BUSY`, the busy message; rebuilt binaries for each commit | one PR, one device request running the app's Test on the red and the green commit |
| 2 | Supervisor `exec`, record fields, drain on stop and main exit, crash-window tests; the app's Remove | one PR |
| 3 | Harness additions and script; device request for §12 | one PR, one device request |

The proot option and the pr-cli leases share a step because the red case needs pr-cli to pass
the descriptor, and the green needs proot to close it.
