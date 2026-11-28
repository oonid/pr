# Terminal keys and Paste: Implementation Plan

> Execute this plan task by task, with a review after each. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** with any soft keyboard, a terminal session can send Ctrl (so `Ctrl+C` interrupts `sleep 1000`), Alt, Esc, Tab and the four arrows from a key row above the keyboard, and the terminal's text menu offers Paste.

**Architecture:** `:app` only (`android/app/src/main/java/id/or/oo/pr`). termlib already takes both hooks the app leaves unset: `Terminal(modifierManager = …)`, which its `KeyboardHandler` consults for every key and every committed IME text (`vendor/termlib/…/KeyboardHandler.kt:445-453`), and `Terminal(onPasteRequest = …)`, which adds Paste to the selection menu and answers the IME's paste action (`Terminal.kt:1891-1900`, `ImeInputView.kt:316-321`). Row keys go to termlib's own key handling as Android key events sent to its editor view, so termlib merges the sticky modifiers, queues the key and clears the one-shot modifiers; pasted text goes to `TerminalEmulator.pasteText(text)`, which keeps bracketed paste. The decisions live in small plain classes with JVM tests; the layout is checked on the phone. `:session-core`, `:proot-engine` and termlib (`vendor/`, read only) are unchanged, so hr and rs are unaffected.

**Tech Stack:** Kotlin, Jetpack Compose (Material 3), termlib 0.3.14 (vendored), JUnit 4 JVM tests (`:app:testDebugUnitTest`); one APK for the phone check.

**Spec:** `docs/audit-2026-11-16.md` (local): A18; details in `docs/audit-2026-11-16-details/findings-app.md` (U5) and `verify-android.md` (U5).

## Findings this plan relies on

- `TerminalActivity.kt:163-174` calls `Terminal(...)` without `modifierManager` or `onPasteRequest`. With a keyboard that has no Ctrl key, `sleep 1000`, `ping` or `tail -f` can only be stopped by ending the session; there is no Tab completion, no arrow-key history and no Esc for vi. Paste works only through the keyboard's own clipboard strip.
- `ModifierManager` (`vendor/termlib/…/ModifierManager.kt:19-45`): `isCtrlActive()`, `isAltActive()`, `isShiftActive()`, `clearTransients()`; `KeyboardHandler` calls `clearTransients()` after each key it dispatches, and switches the IME to its shortcut mode while Ctrl or Alt is active, so a committed `c` with Ctrl active is sent as Ctrl+C.
- `KeyboardHandler.onKeyEvent` maps `KEYCODE_ESCAPE`, `KEYCODE_TAB` and the `KEYCODE_DPAD_*` arrows to `VTermKey` (`KeyboardHandler.kt:563-…`) and adds the `ModifierManager`'s bits (`SHIFT = 1`, `ALT = 2`, `CTRL = 4`, `KeyboardHandler.kt:91-94`).
- The "Session ended" banner is an overlay at the bottom of the terminal's `Box`, padded for the IME and the navigation bar (PR #68).

## Global Constraints

- AGENTS.md: no comments; follow each file's patterns; commits `fix|test|docs|chore: …`, subject and body ≤ 72 columns, no trailers; no device identifiers; `vendor/` is read only.
- Red first: every behaviour change has a JVM test that fails before it, except the layout (the row's position, the banner, Paste in the menu), which is checked on the phone.
- `:session-core`, `:proot-engine` and termlib are not changed.
- Builds: `./gradlew :app:testDebugUnitTest` freely; the APK only in the last task, after asking.

## Review Focus

1. Ctrl and Alt are one-shot: a second tap before a key cancels them, and they never stay on after a key from the row, the soft keyboard or a hardware keyboard.
2. A hardware keyboard's own modifiers still work, combined with the row's.
3. Paste with an empty clipboard, or with text that is not plain, does nothing.
4. The terminal shrinks to make room for the row, so the last line is never under it, with the keyboard up or down; the "Session ended" banner stays visible.
5. Nothing reaches a session that has ended (the emulator drops input once the session is closed, as it does for typing).

---

### Task 1: Modifier state and the row's keys

**Files:**
- Create: `android/app/src/main/java/id/or/oo/pr/TerminalKeys.kt`
- Test: `android/app/src/test/java/id/or/oo/pr/TerminalKeysTest.kt`

**Interfaces:**
- `class StickyModifiers : ModifierManager` with `val ctrl: StateFlow<Boolean>`, `val alt: StateFlow<Boolean>`, `fun toggleCtrl()`, `fun toggleAlt()`; `isShiftActive()` is always false; `clearTransients()` turns both off.
- `interface KeySink { fun paste(text: String) }` and `fun TerminalEmulator.asKeySink(): KeySink` (calls `pasteText`).
- `enum class RowKey(val label: String) { Esc("Esc"), Tab("Tab"), Ctrl("Ctrl"), Alt("Alt"), Left("←"), Down("↓"), Up("↑"), Right("→") }`, in that order, and `fun RowKey.keyCode(): Int?`: `KeyEvent.KEYCODE_ESCAPE`, `KEYCODE_TAB`, null for Ctrl and Alt, `KEYCODE_DPAD_LEFT`, `_DOWN`, `_UP`, `_RIGHT`.
- `fun press(key: RowKey, modifiers: StickyModifiers, sendKey: (Int) -> Unit)`: Ctrl and Alt toggle; any other key calls `sendKey(key.keyCode())` and leaves the modifiers alone, because termlib's key handling adds the armed Ctrl and Alt to the key and then clears them.
- `fun clipText(mimeTypes: List<String>, text: CharSequence?): String?`: the text when one of the clip's MIME types is `text/*` and the text is not null or empty, otherwise null.
- `fun pasteClip(text: CharSequence?, modifiers: StickyModifiers, sink: KeySink)`: sends `text.toString()` when it is not null or empty, then clears the modifiers.

- [ ] **Step 1: Write the failing tests:** `ctrlIsOneShot` (toggle → active; `clearTransients()` → inactive), `aSecondTapCancelsCtrl`, `aSecondTapCancelsAlt`, `ctrlAndAltToggleAndSendNoKey`, `aRowKeySendsItsKeyCodeAndLeavesTheModifiersToTermlib` (Ctrl then Up → `sendKey(KEYCODE_DPAD_UP)`, Ctrl still armed), `rowKeysMapToAndroidKeyCodes`, `theRowIsInOrder` (labels), `pasteSendsTheClipText`, `anEmptyOrMissingClipPastesNothing`, `pasteClearsAnArmedCtrlAndAlt`, `aPlainTextClipPastesItsText`, `anImageClipPastesNothing`, `aUriListClipPastesNothing`.
- [ ] **Step 2–4:** red (`./gradlew :app:testDebugUnitTest`), implement, green.
- [ ] **Step 5: Commit** `fix: add one-shot Ctrl and Alt and the terminal key row's keys`.

---

### Task 2: The key row and Paste in the terminal

**Files:**
- Modify: `android/app/src/main/java/id/or/oo/pr/TerminalActivity.kt`
- Create: `android/app/src/main/java/id/or/oo/pr/KeyRow.kt` (the composable)

**Interfaces:**
- Consumes Task 1's `StickyModifiers`, `RowKey`, `keyCode`, `press`, `clipText`, `pasteClip`, `asKeySink`.
- Layout: a `Column` with `systemBarsPadding().imePadding()` holds a `Box(Modifier.weight(1f))` with the `Terminal` (now `Modifier.fillMaxSize()`) and the "Session ended" banner (aligned to the bottom, no inset padding of its own any more), then the `KeyRow` below it. So the row sits on top of the keyboard, or on top of the navigation bar when the keyboard is hidden, and the terminal resizes above it.
- `KeyRow(modifiers: StickyModifiers, onKey: (RowKey) -> Unit)`: one row of equal-width text buttons in `RowKey` order, 40 dp high, on a background slightly lighter than the terminal's; Ctrl and Alt show as selected while active (collected from their `StateFlow`). Tapping a key must not take focus from the terminal (the IME stays up): use non-focusable clickables.
- `Terminal(...)` gets `modifierManager = stickyModifiers` and `onPasteRequest = { pasteClip(clipText(mime types, text), stickyModifiers, emulator.asKeySink()) }`, reading the primary clip's description's MIME types and its first item's `text` (never `coerceToText`, which turns a URI or intent clip into text) from `ClipboardManager`.
- `KeyRow`'s `onKey` calls `press(key, stickyModifiers, ::sendKey)`. `sendKey` sends a `KeyEvent` with `ACTION_DOWN` and then `ACTION_UP`, with no meta state, to the editor view that `findTextEditor(window.decorView)` returns, with `view.dispatchKeyEvent`, and does nothing when there is none. termlib's listener on that view runs its `KeyboardHandler`, which queues the key off the main thread, merges `StickyModifiers`, clears them, handles a selection and scrolls to the bottom.
- `stickyModifiers` is created once per activity (a field, like `selectionController`).

- [ ] **Step 1:** No new JVM test (Task 1 covers the decisions); `./gradlew :app:testDebugUnitTest` must stay green and compile the activity.
- [ ] **Step 2:** Implement.
- [ ] **Step 3: Commit** `fix: give the terminal a key row and Paste`.

---

### Task 3: Docs, APK and the phone check

- [ ] **Step 1:** Docs: `docs/android-apk-architecture.md` (the terminal section: the key row, one-shot Ctrl and Alt, Paste; the banner's place above the row), AGENTS.md (app test count and list). Commit `docs: terminal key row and Paste`.
- [ ] **Step 2:** (Ask first.) APK (`cd android && ./gradlew assembleDebug`); install.
- [ ] **Step 3:** (Ask first.) Phone, through the app with the stock keyboard (foreground and keyboard checked before each input):
  - In `alpine`: `sleep 1000`, then Ctrl and `c` → the prompt returns; Ctrl turns off by itself.
  - `ls /e` then Tab → completes to `/etc/`; `echo one`, Enter, then ↑ → `echo one` again; ← and → move the cursor.
  - `vi /tmp/k`, `i`, `x`, Esc, `:q!` → back at the prompt.
  - Select text on screen, Copy, then Paste from the menu → the text appears at the prompt.
  - In `cat -v`, Ctrl then ← prints `^[[1;5D`, and a second tap on Ctrl cancels it.
  - With the keyboard hidden, the row sits above the navigation bar and the last terminal line is above the row; `exit` shows the banner above the row.
  - `ubtest`, `hermes` untouched; the `alpine` session ended at the end.

## Not in this PR

- The same key row in hr and rs, which have their own terminals (`hr …/TerminalActivity.kt`, `rs …/TerminalActivity.kt`, `InlineTerminal.kt`): once this one is proven, it can move to a shared module.
- More keys (Home, End, PgUp, PgDn, F-keys, `|`, `/`, `-`), a locked Ctrl, or a setting to hide the row for hardware keyboards.
- Volume-key shortcuts.
