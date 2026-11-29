# Design Spec: Extract `:session-core` Android Library

**Date:** 2026-10-22
**Status:** design approved; implemented (`docs/plans/session-core.md`)

## 1. Goal

Move the generic background-session code out of `:app` into an Android library module,
`:session-core`, so another app can run PRoot sessions in the background the way pr does, without
copying the code. pr's behaviour does not change. The module also gains one generic capability: a
session that runs a given command, with extra bind mounts, without a terminal.

The first other consumer is a separate app that keeps a long-running server (a Hermes Agent
gateway) running in a container. It includes `:proot-engine`, `:termlib` and `:session-core` the
way rs.oo.or.id includes `:proot-engine` today. Nothing in this module is specific to that app.

## 2. What Moves

From `android/app/src/main/java/id/or/oo/pr/` to `android/session-core/`, keeping the Kotlin
package `id.or.oo.pr.session` so pr's imports barely change:

| Code | Notes |
|------|-------|
| `session/SessionManager`, `ManagedSession`, `ServiceState`, `ProotProcesses` (with `ProcFs`), `Pty`, `ProotPty` | Unchanged |
| `session/SessionService`, `SessionNotifications`, `AndroidSessionHooks` | Host couplings removed (§3) |
| `session/ProotSessionFactory` | The interactive terminal session, unchanged (later it gained optional binds; see §4) |
| `ProcessRunner` | Moves with its package and now implements `CommandRunner` |
| `PrCliCommand` and its `DistroCommand` interface | Take a `ProotHost` instead of pr's `App` |
| The bootstrap in `App.kt` (prefix directories, native-library and busybox links, `bootstrap.sh`) | Becomes a reusable `PrBootstrap`; `assets/scripts/bootstrap.sh` moves with it. Since then the busybox links and `bootstrap.sh` are gone: `PrBootstrap` creates the directories and links with Kotlin file APIs, and `NativeLinks` deletes the old names |

Their JVM tests move with them (`session/*Test`, `ProcessRunnerTest`, and the fakes). pr keeps
`App`, `MainActivity`, `TerminalActivity`, `DistroOperations`, `InstalledContainers` and
`SessionBanners`, and their tests.

## 3. Host Couplings Removed

| Today | In `:session-core` |
|-------|-------------------|
| `SessionService` reads `(application as App).sessions` | The `Application` implements a small `SessionHost` interface that gives the `SessionManager` and the notification settings |
| Action strings `id.or.oo.pr.action.*` | Built from the host's package name |
| Notifications use pr's `R.drawable.ic_notification` and open `MainActivity` | The host gives the small icon and the intent that opens the app |
| `PrCliCommand(app: App)` | `PrCliCommand(host: ProotHost)` |
| The bootstrap reads pr's preferences and version constant | `PrBootstrap(context, host)` with the version passed in |

Notification texts stay as they are. The service stays declared in each app's manifest, because
the `specialUse` subtype text is each app's own justification; the class comes from the module.

## 4. New: Command Sessions

A second session factory runs `pr-cli login <container> --user root [--custom-bind host:guest]... --
<command>`, with the command as ONE argument that is not quoted again inside the Kotlin string,
through the existing `ProotLauncher.startCustomSession`. Its session has no terminal emulator; its output goes to a sink the host provides (for example, a bounded log buffer). It
starts, appears in the running notification, and ends with End and drain exactly like a terminal
session, because `ManagedSession` and `SessionManager` treat both the same way.

No change is needed in pr-cli or `:proot-engine`: `login` already accepts repeatable
`--custom-bind` and a trailing command.

**Later addition.** `CommandSessionFactory` takes `signalWaitMs`, the wait after SIGTERM for that
session, and `ProotSessionFactory(host, binds)` binds the same host directories into terminals.

**As executed.** The session key and the container are separate.
`CommandSessionFactory(host, container, command, sink, binds)` logs into `container`, and the key
given to `SessionManager.open(key, factory)` only names the session: the `ManagedSession` alias,
the notifications and End. A host can run `web-server` in container `debian` while a
terminal into the same container runs beside it. `open` refuses a key held by a running or
retained ended session of another kind with `OpenResult.Failed`, instead of returning that session. A same-kind `open` on a
running or retained key returns the existing session and ignores the new factory's command, binds
and sink; to change any of them, the host calls `end(key)`, waits for `exit`, then opens again. The
sink lives as long as the session, so it must be application-scoped, not tied to an Activity or
ViewModel. `SessionManager.running` lists session keys, not containers,
so a host that removes or resets containers must map keys to containers itself.

End follows an explicit `EndPolicy`. Terminal sessions keep `SPARE_LOGIN_SHELL`: the login shell
is never sent SIGTERM. Command sessions use `SIGNAL_EVERY_TRACEE`, which adds proot's direct
children. Alpine's `sh -c` execs the last command, so the server itself is proot's child, and
without this it would be SIGKILLed after the grace period instead of stopping on SIGTERM.

A sink that throws loses only that output and the failure is logged once. `Bind` paths and the
command are checked when built, and a missing pr-cli makes `open` fail. So does a bind whose host
path does not exist, because proot would only warn and run the session without that bind.

### Cancel, End and the PTY contract

**Cancel** (`ProcessRunner`, used by `PrCliCommand`). The runner signals by pid and never by
command line:

1. SIGTERM goes to the root, its descendants and every process traced by one of them (proot's
   tracees, which may have been reparented to init).
2. After `STOP_WAIT_MS` (2 s) each tracer, that is each proot, gets SIGQUIT. proot's handler
   SIGKILLs its tracees and then exits through its event loop once they are gone.
3. A rescan then SIGKILLs what is left. It starts only from the roots that are still alive and
   the tracers, so the children and tracees of a reused pid are not found. The SIGKILL list is
   still the first scan's members plus the rescan's, filtered to those still alive, and there is
   no start-time check. A first-scan pid that was reused inside the window can therefore still
   get SIGKILL; only its own children and tracees are spared. The tracers and the root are
   killed last.

A process that had already exited when the cancel arrived is not signalled at all.

**End** (`ManagedSession.end()`), when proot dies but a guest process still holds the slave: the
reader never sees the hangup, so End would never finish. `ProotPty.forceKill` sends SIGQUIT to
proot and waits `QUIT_WAIT_MS` (500 ms). If proot is still running it SIGKILLs a fresh list of
its tracees, then proot. If proot is gone it SIGKILLs the tracees found before the SIGQUIT. If
proot has exited and the reader has still not returned after that and the grace period, End
SIGKILLs every process in proot's session (the session id in `/proc/<pid>/stat`), never the app
or proot, and closes the PTY, so the session ends. A process that called `setsid` and holds the
slave is in another session and escapes the sweep: End finishes, but that process keeps running,
untraced.

**`Pty` implementers.** `ManagedSession.closePty()` marks the session closed and calls
`pty.close()` before it takes the write lock, so that `close()` can wake a blocked `read` or
`write`. A `write`, `resize` or `sendEof` that had already passed the closed check can therefore
run after `close()` has been called, and must return or fail without touching a released
descriptor. `read` after `close()` must return -1.

**Bootstrap.** `PrBootstrap.run()` returns `true` when the prefix is ready. A failure to make a
link (`IOException`, `ErrnoException` or `SecurityException`) is caught and logged, and `run()`
returns `false`; the app logs that result and starts anyway. `NativeLinks.ensure` replaces a link
atomically: it creates `.<name>.new` and renames it over the old one.

## 5. Build and CI

- `android/settings.gradle.kts` includes `:session-core`; `:app` depends on it.
- CI runs `:session-core:testDebugUnitTest` next to `:app:testDebugUnitTest`.
- The module targets arm64-v8a and minSdk 28, like `:proot-engine`.

## 6. Testing

- The moved tests pass unchanged, in the new module.
- New JVM tests: the command session's pr-cli arguments (binds and the command as one argument
  after `--`); a headless session's output reaching its sink; the action strings built from a
  package name; `PrCliCommand` with a fake host.
- Coverage of the touched code stays at or above 80%.
- On a phone, pr behaves as before: open a terminal session, leave it in the background, End it
  from the notification, keep the CPU awake, install and remove a container.

## 7. Out of Scope

Changing rs.oo.or.id to use the module (possible later), any host-specific code, and changes to
pr-cli or `:proot-engine`.
