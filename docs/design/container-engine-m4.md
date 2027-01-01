# Design Spec: M4, embed with a consumer (the hr gateway pilot)

**Date:** 2027-01-01
**Branch:** `m4/design`, from `explore/container-engine` at `c527938`
**Inputs:** [exploration report](../container-engine-exploration.md) §3.6, §8.2, §10.2, §12 E
and §13; [M3a design](container-engine-m3.md), [M3b design](container-engine-m3b.md) and their
device results (requests 027, 028, 051, 055); hr at `37e8a29` (`HrApp.kt`, `Hermes.kt`,
`gateway/GatewayController.kt`, `image/ImageStore.kt`, `image/InstallInspector.kt`,
`setup/HermesCommand.kt`, `setup/ControllerRestart.kt`); the Hermes image's
`image/Dockerfile.alpine` (oonid/hermes-agent-image).

## 1. Goal

hr runs its Hermes gateway as a container managed by pr's supervisor instead of a command
session, with the same behaviour for the user. The parts of hr that guess pr's state from its
directory layout go, because pr now answers those questions itself. How much of hr's glue
disappears is measured, and the result decides whether the engine's API is worth keeping
as it is.

This is the roadmap's M4 (§13): "Pilot hr gateway and install inspection. Validate rs
regression and let rs adopt useful pieces independently", with experiment E as its evidence.

### In scope (M4)

1. The launch options hr's gateway needs: program, arguments, environment and working
   directory on `start` (§5.1), and one app-owned directory bound at an approved guest path
   (§5.2).
2. Live output from a managed container to its consumer (§5.3).
3. A device probe of the Hermes image under the supervisor, before hr changes (§7, step 3).
4. An hr pilot branch: the gateway over the supervisor, and ImageStore without layout and
   marker guesses (§6).
5. Experiment E on the phone: the pilot against hr's current gateway (§8).
6. An rs regression check against this pr-cli (§9).

### Out of scope

| Item | Where |
|------|-------|
| An app UI for start, stop and exec in pr's own app | later: M4's consumer is hr; pr's app keeps Test and Remove |
| Image and container interfaces (pull/create, offline store, GC) | M5 |
| More than one bound directory, read-only binds, binds outside the app's files | M7, on demand |
| Restart policies, health checks in pr | later (§13 DEFER); hr keeps its readiness probe |
| Moving hr's terminal, Codex login, model catalog or settings off `login` | not planned: they stay command sessions and `pr-cli login` |
| Merging the pilot into hr's `main` | after E, and after `explore/container-engine` reaches pr's `main` (§3, decision 4) |
| rs adopting the supervisor | rs's own choice; M4 only checks that rs still works |

## 2. What hr does today

| Concern | hr at `37e8a29` |
|---------|-----------------|
| Gateway start | `CommandSessionFactory` (`HrApp.prepareGateway`): `pr-cli login <alias> --user root --custom-bind <profile>:<guest> -- "cd /root && HERMES_HOME=/root/.hermes exec hermes gateway run"`, on a PTY, output to `LogBuffer` (which redacts secrets), key `hermes-gateway` in the `SessionManager` |
| Gateway stop | `sessions.end`, signal wait 65 s (`Hermes.GATEWAY_SIGNAL_WAIT_MS`); `GatewayController` waits for the exit, then `Stopped`, `StoppedUnexpectedly` or `Failed("couldn't stop…")` |
| Readiness | `GatewayController.follow` polls `GET /health` on 127.0.0.1:8642 every second until `{"status":"ok"}`; `ControllerRestart` allows 120 s |
| Port check | before a start, anything answering on 8642 fails the start (`PORT_IN_USE`) |
| Profile | `ProfileStore` owns `files/hr/profile`, bound at `/root/.hermes/profiles/android`; `writeRootEnv` writes `root/.hermes/.env` into the rootfs from the host before each start |
| Image defaults | `Env HERMES_HOME=/root/.hermes/profiles/android`, `Cmd ["hermes"]`, no `WorkingDir`, no `StopSignal`; hr overrides all three |
| Image updates | `ImageStore`: install, update into a second alias, switch, roll back, remove; record in `image.properties`; `InstallInspector` (`inspect-install --json`) already checks state and manifest digest before reusing an alias |
| Layout guesses left in ImageStore | `present()` (rootfs is a directory and no marker), `marker()`, `onDisk()`, `leftovers()` (scans `.…pr-cli-installing` names), `containerOnDisk()`, `HrFiles.containerDir/rootfs` |
| In use | `imageInUse`: any session running or the gateway active; ImageStore refuses Remove and blocks updates on it |
| pr version | `vendor/pr` at `4ee2873` (pr `main`): no run lease, no `PTRACE_O_EXITKILL`, no supervisor |

What the pr `main` that hr pins does when the app process dies (C1): proot dies with the app,
and the guests it traced keep running, untraced. The gateway would then still answer on 8642,
and hr's next start fails with `PORT_IN_USE`. This is expected from C1 but has not been shown
with hr; E checks it (§8).

## 3. Decisions to agree

Recommendations; none is final until agreed.

1. **One bound directory, validated by pr-cli.** `launch` gains `--volume <host>:<guest>`,
   at most one, read-write. The host path must resolve, without symlinks, to a directory under
   the app's files directory and outside pr's prefix (`files/usr`). The guest path is
   absolute, resolved inside the rootfs like `--cwd`, and created as a directory if it is
   missing (hr's profile path may not exist in a fresh image). This is §10.2's "bind app-owned
   data only at an explicitly approved guest path"; a second volume waits for a consumer that
   needs one.
2. **Live output through a line listener; the log file stays.** `StartOptions` gains
   `onOutput: ((String) -> Unit)?`, called for each line of the main's output while this app
   process supervises it. The bounded log file in `no_backup/pr-runtime` is kept as it is.
   hr keeps redacting in its own `LogBuffer`; pr does not redact. The file is app-private,
   like the profile's `.env` hr already writes into the rootfs, and is not logcat or UI.
3. **hr keeps its policy.** Readiness (`/health`), the port check, the 65 s stop budget, the
   120 s start budget, image selection, the update transaction, rollback, free-space and
   cache timing stay in hr (§8.2). pr supplies start, stop, exit observation, the run lease and
   install inspection.
4. **The pilot lives on a branch of hr, not its `main`.** An hr branch `m4/pilot` pins
   `vendor/pr` to an `explore/container-engine` commit, with a draft PR in oonid/hr. It merges
   only after E passes and pr's `main` contains M2–M4, so hr never pins pr's exploration
   trunk on its `main`.
5. **hr's other guest commands stay as they are.** The terminal, Codex login, model catalog and
   settings keep using `SessionManager` and `pr-cli login`. Only the gateway moves. The
   supervisor's `running` feeds `SessionManager.setManaged`, as in pr's app, so the
   foreground service stays up while the gateway runs.

## 4. What changes for hr

| hr today | Pilot |
|----------|-------|
| `CommandSessionFactory` with a shell string | `supervisor.start(alias, StartOptions(args = ["hermes","gateway","run"], env = {HERMES_HOME: /root/.hermes}, cwd = "/root", volume = profile, graceMs = 65 000, onOutput = gatewayLog::append))` |
| `sessions.end(GATEWAY_KEY)` and the session's exit flow | `supervisor.stop(alias)`; `StopResult`/`Outcome` map to `Stopped`, `StoppedUnexpectedly`, `Failed` |
| `OpenResult.Ending` (a previous gateway still ending) | `StartResult.AlreadyRunning` |
| A killed app may leave the gateway running untraced | proot's `PTRACE_O_EXITKILL` ends it with the tracer; the next app start reconciles the record as `Interrupted`, and hr can say the gateway was stopped when hr was closed |
| `imageInUse` guards removal | still guards it (it explains why), and `pr-cli remove` now refuses a running container itself (`in use`) |
| `present()`, `marker()`, `onDisk()`, `leftovers()`, `containerOnDisk()` | `inspect-install --json` (`ready`, `busy`, `interrupted`, `absent`) for each alias hr records; interrupted installs of hr's aliases are found from hr's own record (`pending`) instead of a directory scan |
| `files.rootfs(alias)` for `writeRootEnv` | kept for the pilot: writing the `.env` is hr's policy; moving it behind the volume is a later choice |

`GatewayState`, `ControllerRestart` and the UI stay as they are. The pilot is a change of
mechanism under them.

## 5. What changes in pr

### 5.1 `StartOptions`

```kotlin
data class StartOptions(
    val args: List<String> = emptyList(),
    val entrypoint: String? = null,
    val env: Map<String, String> = emptyMap(),
    val cwd: String? = null,
    val volume: Volume? = null,
    val binds: Set<String> = setOf(DEV_BASIC),
    val graceMs: Long = DEFAULT_GRACE_MS,
    val onOutput: ((String) -> Unit)? = null,
)
data class Volume(val host: File, val guest: String)
```

`launchArgs` adds `--entrypoint`, `--env K=V` (sorted), `--cwd` and `--volume`, as `execArgs`
already does for the first three. `launch` already accepts `--entrypoint`, `--env` and
`--cwd`. The record keeps only what it keeps today; options are not persisted.

### 5.2 `pr-cli launch --volume`

- Parsed into `LaunchOptions.volume`; one at most; `--plan` shows it.
- Host: canonical path under `APP_PREFIX`'s parent (the app's files directory), not under
  `APP_PREFIX` itself, an existing directory; otherwise `VOLUME_NOT_ALLOWED`, exit 125.
- Guest: absolute, resolved with `guest_path::resolve` in the rootfs; a missing leaf directory
  is created, a file or a path that leaves the rootfs is `VOLUME_NOT_ALLOWED`.
- proot gets `--bind=<host>:<guest>`. The run lease, `PTRACE_O_EXITKILL` and the rest of the
  plan are unchanged.
- `exec` does not take a volume in M4; an exec sees the main's rootfs, not its binds. If hr
  needs one, it is added with the same check.

### 5.3 Output

The supervisor already reads the main's stdout and stderr into `ContainerLog`. With
`onOutput`, it also splits the bytes into lines (UTF-8, `\n`, a partial line flushed at exit,
a line capped at 4 KiB) and calls the listener on its reader thread. A listener that throws is
dropped for that run and the log continues. After an app restart, a reconciled run has no
listener; `status(alias).log` gives its tail.

### 5.4 Binds and the guest environment

`launch` gives a minimal environment (`dev-basic`, no `/proc`, no `/sys`, no shm), where
`login` binds the app's broad defaults, and pipes instead of a PTY. Whether the gateway needs
more (`proc` for Python's `os` calls, `shm`, a resolver file, `PYTHONUNBUFFERED` for output
without a TTY) is not known. Step 3 finds out on the phone before hr changes, and the pilot
adds only what it shows.

## 6. ImageStore: what is expected to go

| Goes | Because |
|------|---------|
| `present`, `marker`, `onDisk`, `MARKER_SUFFIX` | `inspect-install` answers `ready`/`busy`/`interrupted`/`absent` |
| `leftovers()` and its directory scan | hr's record names every alias it created (`current`, `previous`, `pending`, `older`) |
| `containerOnDisk()` and `containerPresent` | inspection of the current alias |
| Part of the in-use reasoning | the run lease refuses removal of a running container |

| Stays | Because |
|-------|---------|
| Registry resolution, `image.properties`, switch and roll back, free space, cache timing | hr's policy (decision 3) |
| `InstallInspector` | already on inspection; unchanged |

The measure is the lines and branches removed from ImageStore and GatewayController, reported
in E with the hr tests that cover them. If little goes, that is a finding, not a failure of
the pilot.

## 7. Order of work

| Step | Where | What | Evidence |
|------|-------|------|----------|
| 1 | pr `m4/launch` | `launch --volume` in pr-cli, binaries rebuilt | red-first Rust tests, `cargo-mutants` on the changed files |
| 2 | pr `m4/options` | `StartOptions` fields, `launchArgs`, the output listener | red-first JVM tests, manual mutation check |
| 3 | pr harness, request | the Hermes image under the supervisor: explicit args/env/cwd, a sentinel volume, binds from `dev-basic` up until `/health` answers; stop within the budget; app kill and reopen | device result |
| 4 | hr `m4/pilot` | gateway over the supervisor; ImageStore inspection; hr tests | hr CI; hr's AGENTS.md rules |
| 5 | request | experiment E (§8) with the pilot and current hr | device result |
| 6 | request | rs regression (§9) | device result |

Steps 1 and 2 can run in parallel. Step 4 starts after step 3 names the binds. Each step is
its own PR and its own device request with the user's approval.

## 8. Experiment E

Same phone, same image digest, same profile contents, the screen on, one run each of current
hr (its `main` build) and the pilot:

| Check | Pass |
|-------|------|
| First `/health` after start | pilot within current hr's time + 5 s |
| `/health` response and gateway version | identical |
| Gateway output in hr's Logs | present, redacted as today, no secret in logcat |
| Stop from hr | exit observed, no `proot`, `hermes` or `python` left; time reported for both |
| Restart (settings change) | `ControllerRestart` succeeds within its 120 s |
| Chat request through the gateway | answered |
| App killed while the gateway runs, then reopened | pilot: no gateway left on 8642, record `Interrupted`, start works; current hr: result reported (expected: gateway left running, `PORT_IN_USE`) |
| Update to a newer build, then switch back | both succeed; previous image kept; profile unchanged |
| Update cancelled by killing the app mid-install | next start finds the interrupted install through inspection and removes it |
| Remove while the gateway runs | refused by hr, and by `pr-cli` if reached |
| Profile retention | files in the profile identical before and after all of the above |
| Glue removed | lines and branches, per file, with their tests (§6) |

Acceptance (§12 E): behaviour equivalent for every row, and a real reduction of duplicated
bookkeeping in hr.

## 9. rs regression

rs pins an older pr and uses only `:proot-engine` and the CLI: install
`docker.io/library/alpine:latest` as `alpine`, start BusyBox `httpd` on 8080 through
`login -- "<script>"`, stop it with `pkill -f`. The check runs that path with this branch's
`pr-cli` and `proot`: first install, launch, a request to 8080, stop, relaunch. rs adopting
inspection or the supervisor is rs's decision (§13).

## 10. Open questions

- Where rs's source lives for the regression check; it is not among the repositories this
  exploration has read.
- Whether hr wants the Interrupted notice in its UI in the pilot, or only in E's result.
- Whether the gateway's `signalWaitMs` of 65 s should become the supervisor's stop grace
  as is, or whether the gateway honours SIGTERM sooner (E reports the stop time).
