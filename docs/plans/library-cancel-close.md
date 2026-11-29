# Libraries: cancel, close, End and bootstrap: Implementation Plan

> Execute this plan task by task, with a review after each. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** cancelling a command never leaves a guest process running outside proot and never signals a reused pid; `ProotLauncher.Session.close()` ends the child even while another thread is blocked in `read`; End finishes a session whose proot is gone while something still holds the terminal; and a link error at app start is reported instead of crashing the app on every launch.

**Architecture:** the shared libraries only: `:session-core` (`ProcessRunner.kt`, `ProotProcesses.kt`, `ProotPty.kt`, `ManagedSession.kt`, `Pty.kt`, `PrBootstrap.kt`, `NativeLinks.kt`) and `:proot-engine` (`ProotLauncher.kt`, `PtyNative.kt`, `cpp/ptyjni.c`). Public APIs stay source-compatible for hr and rs (new interface members get default bodies; `PrBootstrap.run()` keeps working when its result is ignored). The pr app changes only where it reads `PrBootstrap.run()`'s result. hr and rs pick this up in the sibling bump (PR 11).

**Tech Stack:** Kotlin, C (JNI, NDK r27c), JUnit 4 JVM tests (`:session-core:testDebugUnitTest`, `:proot-engine:testDebugUnitTest`), instrumented tests (`:proot-engine:connectedDebugAndroidTest`) on the kept x86_64 Android 11 emulator (`-PprTestAbis=x86_64`) and on the phone; one APK for the phone check.

**Spec:** `docs/audit-2026-11-16.md` (local): A15, A16, A23, A24, A26; details in `docs/audit-2026-11-16-details/findings-libraries.md` (S2, S3, S4, S5, S8) and `verify-android.md` (S2–S5).

## Findings this plan relies on

- **Cancel (A15, S2).** `ProcessRunner.stop` (`ProcessRunner.kt:73-86`) signals the root (the `ProcessBuilder` pid: proot itself for `login`, which `exec`s; pr-cli for `install`/`test`/`remove`, with proot as its child) and its descendants by parent links, then SIGKILLs root first. proot ignores SIGTERM/SIGHUP/SIGINT (`src/proot/src/tracee/event.c:311-315`), has no `PTRACE_O_EXITKILL`, and kills its tracees only from `atexit` and its SIGQUIT/ILL/ABRT/FPE/SEGV handlers (`event.c:119-129, 267, 283-291`); a SIGQUIT does not `_exit`. `--kill-on-exit` normally rescues the cancel, but not when the first guest process survives SIGTERM for `STOP_WAIT_MS` and another guest process was reparented: proot is SIGKILLed with that tracee attached, and it runs on untraced. The End path already finds tracees by `TracerPid` (`ProotPty.kt:64-76`); cancel does not.
- **Reused pid (A26, S8).** On cancel, `run` notes `natural = proc.exitValue()` for an exited process but still calls `stop(proc)`, which signals `pidOf(proc)` and its `/proc` descendants. While a descendant keeps the output pipe open, a reused pid gets SIGTERM and SIGKILL.
- **Close during read (A16, S3).** `Session.close()` (`ProotLauncher.kt:127-136`) calls `close(fd)`; a `read(2)` blocked in another thread (`ptyjni.c:286-300`) holds its own reference to the master, so the slave is not hung up until that read returns. rs closes exactly this way (`InlineTerminal.kt`, `TerminalActivity.kt`). `read`/`write`/`resize` check `closed` without a lock. SIGHUP to the process group would not help (proot ignores it; a guest shell has its own group).
- **End with proot gone (A23, S4).** A session finishes only when `pty.read` returns below zero (`ManagedSession.kt:115-134`). `signalTracees`, `kill` and `forceKill` return at once once `exitCode` is set (`ProotPty.kt:20-41`), so after `sleep 1000 & kill -9 $PPID` End sends ^D and stops; the session stays "Stopping…" with its notification until the survivor exits. Survivors keep `sid == proot pid` unless they called `setsid`.
- **Bootstrap (A24, S5).** `PrBootstrap.run()` calls `links.ensure()` unguarded when the stored version is current (`PrBootstrap.kt:22-27`); `Os.symlink` (ErrnoException) or `canonicalPath` (IOException) then crash `Application.onCreate` on every launch (pr `App.kt:75`, hr `HrApp.kt:196`). `NativeLinks.ensure` deletes then creates (`NativeLinks.kt:44-53`).

## Global Constraints

- AGENTS.md: no comments; follow each file's patterns; commits `fix|test|docs|chore: …`, subject and body ≤ 72 columns, no trailers; no device identifiers; `vendor/` read only.
- Red first: every behaviour change has a test that fails before it (JVM where the logic can be reached with `FakeProcFs`, a recording `signal` lambda or a fake pty; instrumented for the native close).
- Source compatibility for hr and rs: no public signature removed; a new `Pty` member has a default body.
- Builds: JVM tests freely; the instrumented run (emulator, then phone), the APK and the phone check only in the last task, after asking.

## Review Focus

1. A cancel of `install`/`test` (root = pr-cli, proot a child) and of `login` (root = proot) both reach every tracee, and the tracers are signalled last.
2. No signal ever goes to a pid that `ProcessRunner` did not see alive in the same scan; a root that has already exited is never signalled.
3. `Session.read` after `close()` returns -1 promptly; `write`/`resize` after `close()` return -1 and never touch a reused fd; concurrent `close()` calls are safe.
4. End still spares nothing it should not: the survivor sweep runs only when proot has exited and the reader has not returned after the grace period.
5. A failed bootstrap leaves the app running and reports why; a link is never missing between delete and create.

---

### Task 1: Cancel finds every tracee and never signals a reaped root

**Files:**
- Modify: `android/session-core/src/main/java/id/or/oo/pr/session/ProcessRunner.kt`, `ProotProcesses.kt`, `ProotPty.kt`
- Test: `android/session-core/src/test/java/id/or/oo/pr/session/ProcessRunnerTest.kt`, `ProotProcessesTest.kt`

**Interfaces:**
- `ProotProcesses.cancelTargets(roots: List<Int>): CancelTargets` with `data class CancelTargets(val members: List<Int>, val tracers: List<Int>)`: `members` = roots, their descendants, and every process whose `TracerPid` is any of those; `tracers` = the members that appear as some member's `TracerPid` (proot), in discovery order. When `/proc/<pid>/status` is unreadable it falls back to the parent walk, like `endTargets`.
- `ProcessRunner.stop`:
  - if `proc.isAlive` is false when the cancel arrives, signal nothing and only close the stream (A26);
  - otherwise: SIGTERM to `members` (non-tracers first), `proc.destroy()`, wait up to `stopWaitMs`; then SIGQUIT (3) to each of `tracers` and wait up to `QUIT_WAIT_MS = 500` for them; then a fresh `cancelTargets` and SIGKILL to whatever is alive, non-tracers first, tracers and the root last; `destroyForcibly()`.
- `ProotPty.forceKill()`: SIGQUIT to proot, wait up to `QUIT_WAIT_MS`, then the existing `forceKillTargets` SIGKILL list (proot last).

- [ ] **Step 1: Write the failing tests** (`FakeProcFs`, recording `signal`):
  - `cancelReachesATraceeReparentedToInit`: root 100 = pr-cli, child 200 = proot (`TracerPid 0`), tracee 300 with `PPid 1`, `TracerPid 200` → 300 is SIGTERMed and SIGKILLed; 200 gets SIGQUIT before any SIGKILL; 200 and 100 are the last SIGKILLs.
  - `cancelOfALoginRootedAtProotQuitsItFirst`: root 100 = proot with tracee 300 (`PPid 1`) → SIGQUIT to 100 precedes SIGKILL to 100.
  - `aCancelAfterTheProcessExitedSignalsNothing`: the shell exits while a background child holds stdout; cancel → the recorded signals are empty and `run` returns the natural exit code.
  - `cancelTargetsFallsBackToTheParentWalk` (status unreadable).
  - `ProotProcessesTest`: `cancelTargets` lists members and tracers as above.
- [ ] **Step 2–4:** red (`./gradlew :session-core:testDebugUnitTest`), implement, green.
- [ ] **Step 5: Commit** `fix: cancel reaches every tracee and never signals a reaped pid`.

---

### Task 2: `Session.close()` ends the child while a read is blocked

**Files:**
- Modify: `android/proot-engine/src/main/java/id/or/oo/pr/engine/ProotLauncher.kt` (`Session`), `PtyNative.kt`, `src/main/cpp/ptyjni.c`
- Test: `android/proot-engine/src/androidTest/java/id/or/oo/pr/engine/SessionReapTest.kt` (extend) or a new `SessionCloseTest.kt`

**Interfaces:**
- Native: `nativeWakeFd(): Int` (an `eventfd(0, EFD_CLOEXEC | EFD_NONBLOCK)`), `nativeWake(fd)` (writes 1), and `nativeRead(fd, wakeFd, buf, offset, length)`: `poll` on the master and the wake fd; returns -1 when the wake fd is readable, otherwise reads as today (EINTR/EAGAIN → 0).
- `Session` keeps one lock-guarded in-flight count for `read`, `write` and `resize`. `close()`: marks closed, wakes the reader, and closes the master (and the wake fd) when no call is in flight; otherwise the last call to leave does it. After `close()`, `read`/`write`/`resize` return -1 without touching the fd. Public signatures unchanged; the KDoc of `close()` now holds.

- [ ] **Step 1: Write the failing instrumented test** `closeWithAReaderBlockedEndsTheChild`: start `/system/bin/sh` through the launcher's PTY path, park a thread in `session.read`, call `close()` → the reader returns -1 within 2 s and `exitCode` is set within 5 s. Also `readAfterCloseReturnsMinusOne`, `closeTwiceIsSafe`.
- [ ] **Step 2:** (Ask first.) Run red on the emulator: `./gradlew :proot-engine:connectedDebugAndroidTest -PprTestAbis=x86_64` with `ANDROID_SERIAL` set to the emulator.
- [ ] **Step 3:** Implement; `:proot-engine:testDebugUnitTest` stays green.
- [ ] **Step 4:** Green on the emulator (same command).
- [ ] **Step 5: Commit** `fix: close the terminal even while a read is blocked`.

---

### Task 3: End finishes a session whose proot is gone

**Files:**
- Modify: `android/session-core/src/main/java/id/or/oo/pr/session/Pty.kt`, `ProotPty.kt`, `ProotProcesses.kt`, `ManagedSession.kt`
- Test: `android/session-core/src/test/java/id/or/oo/pr/session/ManagedSessionTest.kt`, `ProotProcessesTest.kt`

**Interfaces:**
- `Pty.killSurvivors(): Set<Int>` with a default body returning `emptySet()`; `ProotPty` implements it as SIGKILL to every process whose session id (`/proc/<pid>/stat` field 6) is the proot pid, through `ProotProcesses.sessionMembers(sid: Int): List<Int>`.
- `ManagedSession.end()`: after `forceKill()`, if the reader has not returned within `endGraceMs` and `pty.exitCode != null`, call `pty.killSurvivors()`, then `pty.close()` (Task 2 makes that wake the reader), so `finish()` runs and `exit` is set.

- [ ] **Step 1: Write the failing tests:** `endFinishesWhenProotIsGoneButTheTerminalIsHeld` (`FakePty` with `exitCode` set and `read` blocking until `close()`): `end()` → `exit` becomes non-null within the test's grace; `killSurvivors` was called. `sessionMembersFindsProcessesBySessionId` (`FakeProcFs`).
- [ ] **Step 2–4:** red, implement, green (`:session-core:testDebugUnitTest`).
- [ ] **Step 5: Commit** `fix: End finishes a session whose proot is gone`.

---

### Task 4: A link error at start is reported, not a crash

**Files:**
- Modify: `android/session-core/src/main/java/id/or/oo/pr/session/PrBootstrap.kt`, `NativeLinks.kt`; `android/app/src/main/java/id/or/oo/pr/App.kt`
- Test: `android/session-core/src/test/java/id/or/oo/pr/session/PrBootstrapTest.kt`, `NativeLinksTest.kt`

**Interfaces:**
- `PrBootstrap.run(): Boolean` (true when the links are in place); both branches catch `IOException`/`ErrnoException`/`SecurityException`, log, and return false. Callers that ignore the result keep compiling.
- `NativeLinks.ensure()`: creates the new link under a temporary name in the same directory, then `Files.move(…, ATOMIC_MOVE, REPLACE_EXISTING)` over the old one; a stale temporary name is removed first.
- pr `App.kt`: keeps starting when `run()` returns false and logs it (the app already shows pr-cli errors in operations).

- [ ] **Step 1: Write the failing tests:** `aLinkErrorOnALaterStartIsReportedNotThrown` (throwing `symlink`, current version stored) → `run()` returns false, no exception; `ensureReplacesALinkWithoutAGap` (the link resolves to the old or the new target at every step; no state where it is missing); `aLeftoverTemporaryLinkIsReplaced`.
- [ ] **Step 2–4:** red, implement, green.
- [ ] **Step 5: Commit** `fix: report a link error at start instead of crashing`.

---

### Task 5: Docs, instrumented runs, APK and the phone check

- [ ] **Step 1:** Docs: `docs/design/session-core.md`, `docs/design/proot-engine-library.md` and `docs/design/background-sessions.md` (cancel order with SIGQUIT; close semantics; End's survivor sweep; `run()`'s result), `docs/android-apk-architecture.md` where it describes cancel and End, AGENTS.md (test counts). Commit `docs: cancel, close and End as they are now`.
- [ ] **Step 2:** (Ask first.) Instrumented tests on the emulator and on the phone: `./gradlew :proot-engine:connectedDebugAndroidTest` (read the HTML report over wireless debugging).
- [ ] **Step 3:** (Ask first.) APK; install.
- [ ] **Step 4:** (Ask first.) Phone, through the app (foreground and keyboard checked before each input):
  - Start Test on `alpine`, Cancel mid-suite → no process from the container is left (`run-as … ps -A -o PID,PPID,ARGS` plus `TracerPid` from `/proc/<pid>/status`: none with `TracerPid 0` whose cwd or exe is under the container).
  - In an `alpine` session run `sleep 1000 & kill -9 $PPID`, then End from the notification or the Leave prompt → the session ends (no "Stopping…" left), the notification goes, and no `sleep` is left.
  - Normal End and Remove of a running session still work.
  - `ubtest` and `hermes` untouched.

## Not in this PR

- S6 (`startSession(isolated = …)` ignored), S7 (CI running `:proot-engine` tests) and the release/CI items: PR 9.
- Adopting the fixed `Session.close()` in rs and the bump in hr: PR 11.
