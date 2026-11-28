# App behaviour: Remove, results, names and the ended banner: Implementation Plan

> Execute this plan task by task, with a review after each. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Remove asks before it deletes a container; an operation that failed says Failed; the app checks names with pr-cli's rules and lists only names pr-cli accepts; cancelling a custom install without an alias cleans up like one with an alias; the "Session ended" banner shows above the soft keyboard.

**Architecture:** `:app` only (`android/app/src/main/java/id/or/oo/pr`): `DistroOperations.kt`, `InstalledContainers.kt`, `App.kt`, `MainActivity.kt`, `TerminalActivity.kt`. No change to pr-cli, proot, `:session-core` or `:proot-engine`, so hr and rs are unaffected. Behaviour that lives in Compose is moved into small plain functions where a JVM test can reach it; the rest is checked on the phone.

**Tech Stack:** Kotlin, Jetpack Compose (Material 3), JUnit 4 JVM tests (`:app:testDebugUnitTest`); one APK for the phone check.

**Spec:** `docs/audit-2026-11-16.md` (local): A17, A22, A19, A27, A28; details in `docs/audit-2026-11-16-details/findings-app.md` (U1, U6, U2, U8, U9, U10) and `verify-android.md`.

## Findings this plan relies on

- `MainActivity.kt:198` calls `app.operations.remove(...)` straight from the ⋮ menu item under Test (`:429-447`) and from the Incomplete row's button (`:451-463`). The only `AlertDialog` in the file is the image suggestions (`:304`). pr-cli claims the install marker first, so even an immediate Cancel leaves the row Incomplete.
- `OutputConsoleContent` (`MainActivity.kt:528-534`) shows `if (isCancelled) "Cancelled" else "Completed"`; `Operation.exitCode` is recorded but not passed (`:214-222`). Failed paths that show "Completed": a non-zero exit (install, Test with failures: `cmd_test.rs` returns `Err("tests failed")`), a command that cannot run (`ERROR: …`), the invalid alias posted without running (`DistroOperations.kt:56-61`), and "Couldn't stop the … session; removal cancelled." (`:74-77`).
- `DistroOperations.isValidOverrideAlias` uses `isLetterOrDigit` (Unicode); pr-cli's `validate_alias_format` (`install.rs`) and `is_valid_container_name` (`shared.rs`) are ASCII only. `InstalledContainers.aliases()` lists any directory name; pr-cli refuses invalid names, so such a row can never be logged into, tested or removed.
- `DistroOperations.installing` cleans up a cancelled install only when the alias is known (`isNew = alias.isNotEmpty() && …`); a custom install with an empty alias lets pr-cli derive the name, so a cancel leaves "<name> ● Incomplete". `aCancelledCustomInstallWithoutAnAliasRemovesNothing` pins that.
- `TerminalActivity.kt:162-186`: only the `Terminal` has `imePadding()`; the banner is aligned to the bottom of a full-window `Box` with `navigationBarsPadding()` only. At targetSdk 35 Android 15+ draws edge to edge, so the banner sits under the keyboard after `exit`.

## Global Constraints

- AGENTS.md: no comments; follow each file's patterns; commits `fix|test|docs|chore: …`, subject and body ≤ 72 columns, no trailers; no device identifiers.
- Red first: every behaviour change has a JVM test that fails before it, except the two Compose layout changes (the dialog's presence and the banner's position), which are checked on the phone.
- `:session-core` and `:proot-engine` are not changed (hr and rs consume them).
- Builds: `./gradlew :app:testDebugUnitTest` freely; the APK only in the last task, after asking.

## Review Focus

1. Remove from both places (the ⋮ menu and the Incomplete row) goes through the confirmation; dismissing it runs nothing.
2. Every way an operation can end maps to exactly one of Completed, Failed, Cancelled, and a cancel still wins over a failure caused by the cancel.
3. A catalog alias (`alpine`, `alpine-edge`, `debian-testing`, …) and every alias pr-cli accepts still pass the app's check; a container installed before this change still lists.
4. The no-alias cleanup removes only a container this install started, never one that was already Incomplete or installed.
5. The banner change does not shift the terminal itself (its insets stay as they are).

---

### Task 1: Names follow pr-cli's rules

**Files:**
- Modify: `android/app/src/main/java/id/or/oo/pr/DistroOperations.kt` (`isValidOverrideAlias`), `InstalledContainers.kt` (`aliases`)
- Test: `android/app/src/test/java/id/or/oo/pr/DistroOperationsTest.kt`, `InstalledContainersTest.kt`

**Interfaces:**
- `DistroOperations.isValidOverrideAlias(alias: String): Boolean` accepts exactly what pr-cli's `validate_alias_format` accepts: non-empty, not ending in `.sh`, no `/`, `\` or `..`, first character ASCII letter or digit, all characters ASCII letters, digits or `_ . + -`.
- `InstalledContainers.aliases()` and `contains(alias)` apply the same predicate, so a directory whose name pr-cli refuses is neither listed nor "installed".

- [ ] **Step 1: Write the failing tests:**
  - `aliasRulesMatchPrCli` (replaces `overrideAliasRulesAreUnchanged`, keeping its cases): also `débian`, `ub١` (Arabic-Indic digit), `ｆｕｌｌ` (fullwidth) and `Ålpine` are refused.
  - `namesPrCliRefusesAreNotListed`: `containers/débian/rootfs`, `containers/.stray/rootfs`, `installed-rootfs/a b` exist next to `containers/alpine/rootfs` → `aliases()` is `{alpine}` and `contains("débian")` is false.
- [ ] **Step 2–4:** red (`./gradlew :app:testDebugUnitTest`), implement, green.
- [ ] **Step 5: Commit** `fix: check container names with pr-cli's rules`.

---

### Task 2: Cancelling a custom install without an alias cleans up

**Files:**
- Modify: `DistroOperations.kt` (constructor, `installing`), `App.kt` (wiring)
- Test: `DistroOperationsTest.kt`

**Interfaces:**
- `DistroOperations` takes one more constructor parameter, `unfinishedNames: () -> Set<String>` (wired to `containers::unfinished` in `App.kt`), placed after `isUnfinished`.
- When the alias is empty, `installing` records `unfinishedNames()` before running; on cancel it removes (`pr-cli remove <name>`, same `cleanUp` as today) each name in `unfinishedNames()` after minus before. With an alias the behaviour is unchanged.

- [ ] **Step 1: Write the failing tests:**
  - `aCancelledCustomInstallWithoutAnAliasRemovesTheContainerItStarted` (replaces `aCancelledCustomInstallWithoutAnAliasRemovesNothing`): `debian` becomes unfinished during the run → calls end with `remove debian`; the sheet ends "Cancelled.".
  - `aCancelledCustomInstallWithoutAnAliasLeavesOlderIncompleteContainers`: `old` is unfinished before the run and `debian` during it → only `remove debian`.
  - `aCancelledCustomInstallWithoutAnAliasThatCreatedNothingRemovesNothing`.
- [ ] **Step 2–4:** red, implement, green.
- [ ] **Step 5: Commit** `fix: clean up a cancelled install without an alias`.

---

### Task 3: An operation that failed says Failed

**Files:**
- Modify: `DistroOperations.kt` (`Operation`, the failing paths), `MainActivity.kt` (`OutputConsoleContent` header)
- Test: `DistroOperationsTest.kt`

**Interfaces:**
- `DistroOperations.Operation` gets `val failed: Boolean = false`, set true when: `execute` sees a non-zero exit code; `execute` catches a non-cancellation exception (`ERROR: …`); `installCustom` posts the invalid-alias message; `remove` gives up because the session did not stop. `cancelled` takes precedence: `finish` sets `failed = false` when it marks the operation cancelled.
- `enum class EndState { Completed, Failed, Cancelled }` and `fun Operation.endState(): EndState?` (null while running) in `DistroOperations.kt`.
- `OutputConsoleContent` takes `endState: EndState?` instead of `isCancelled`, shows "Completed" (primary colour), "Failed" (error colour) or "Cancelled" (primary colour, as today).

- [ ] **Step 1: Write the failing tests:**
  - `aNonZeroExitEndsFailed` (extend `aNonZeroExitEndsWithTheExitCode`): `endState()` is Failed.
  - `aCommandThatCannotRunEndsFailed`.
  - `anInvalidAliasEndsFailed` (the posted operation's `endState()` is Failed).
  - `aRemoveThatCannotStopTheSessionEndsFailed`.
  - `aCancelledRunEndsCancelledNotFailed` (also when the command fails as it is cancelled).
  - `aSuccessfulRunEndsCompleted`; a running operation's `endState()` is null.
- [ ] **Step 2–4:** red, implement, green.
- [ ] **Step 5: Commit** `fix: show Failed when an operation fails`.

---

### Task 4: Remove asks first; the ended banner clears the keyboard

**Files:**
- Modify: `MainActivity.kt` (`DistroCard`), `TerminalActivity.kt` (the banner's modifier)
- Test: `android/app/src/test/java/id/or/oo/pr/RemovePromptTest.kt` (new)

**Interfaces:**
- `data class RemovePrompt(val title: String, val text: String)` and `fun removePrompt(displayName: String, sessionRunning: Boolean): RemovePrompt` in a new `RemovePrompt.kt`: title `Remove <displayName>?`; text `This deletes the container and everything in it.`, plus ` Its running session will be ended first.` when `sessionRunning`.
- `DistroCard`: both Remove entries (the ⋮ item and the Incomplete row's button) open an `AlertDialog` built from `removePrompt(distro.displayName, isRunning)`, with a "Remove" confirm button in the error colour and a "Cancel" dismiss button; only the confirm calls `onRemove()`.
- `TerminalActivity`: the banner is padded for the IME as well as the navigation bar (`windowInsetsPadding(WindowInsets.navigationBars.union(WindowInsets.ime))`), so it sits just above the keyboard when it is up; the terminal's own modifier is unchanged.

- [ ] **Step 1: Write the failing test** `RemovePromptTest`: the two texts above, exactly.
- [ ] **Step 2–4:** red, implement (prompt function, dialog, banner), green. The dialog and the banner are checked on the phone in Task 5.
- [ ] **Step 5: Commit** `fix: confirm Remove and keep the ended banner above the keyboard`.

---

### Task 5: Docs, APK and the phone check

- [ ] **Step 1:** Docs: `docs/android-apk-architecture.md` (Remove's confirmation; the three end states; the no-alias cleanup; the name rules), AGENTS.md (app test count and list). Commit `docs: app behaviour for Remove, results and names`.
- [ ] **Step 2:** (Ask first.) APK (`cd android && ./gradlew assembleDebug`); install.
- [ ] **Step 3:** (Ask first.) Phone, through the app (foreground and keyboard checked before each input, cards found by alias):
  - Install `docker.io/library/alpine:latest` as `rmtest`; ⋮ → Remove shows "Remove rmtest?"; Cancel keeps it; Remove again → confirm → removed. Then on a fresh `rmtest` with a session open, the dialog mentions the running session.
  - Custom install `docker.io/library/debian:stable` with no alias, Cancel during the download → "Cancelled", and no debian "Incomplete" row.
  - Custom install `docker.io/library/nosuchimage:x` → header "Failed"; alias `débian` → the app's own invalid-alias message, "Failed".
  - Open `alpine`, type `exit` with the keyboard up → the "Session ended" banner shows above the keyboard.
  - `alpine`, `ubtest` and `hermes` untouched apart from the session ended in `alpine`.

## Not in this PR

- A result notification when an operation ends with the app in the background (U6's second half): it belongs in `:session-core`, shared with hr and rs.
- Making Cancel during Remove leave the container installed: pr-cli claims the marker first by design.
- The other U10 test gaps (`TerminalStart`, `NotificationAccess`, the list merge in `refreshDistros`).
