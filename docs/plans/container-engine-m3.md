# Plan: M3a, supervised lifecycle

Design: [`docs/design/container-engine-m3.md`](../design/container-engine-m3.md) (decisions 1–4
and the four §14 choices agreed 2026-12-20). One branch per step
from `explore/container-engine`, each with a PR back.

| Step | Branch | Status |
|------|--------|--------|
| 1. proot `PTRACE_O_EXITKILL`, `exit` suite case 5 (§4) | `m3/exitkill` | Done: PR #91, request 026 |
| 2. Identity check, runtime record, reconcile (§7, §9) | `m3/record` | Done: PR #92 (JVM only; 14 of 14 mutants killed) |
| 3. Supervisor start and stop, wait statuses, logs, foreground service (§5, §6, §8, §10) | `m3/supervisor` | In progress: PR #94 (JVM only) |
| 4. Acceptance harness and device request (§12) | | Not started |

## Step 1: tracees die with the tracer

proot adds `PTRACE_O_EXITKILL` to `default_ptrace_options` (proot-improvement §38).

pr-cli's `exit` suite gains a fifth case, run on the device by the app's Test:
1. proot runs `sleep 30 & exec sleep 31`;
2. pr-cli finds both tracees by `TracerPid`, with their start times;
3. it SIGKILLs proot and expects both gone, reused or zombies within 2 s;
4. anything still running is SIGKILLed, so the case leaves nothing behind.

The pure parts (`tracer_of`, `proc_identity`, `survivors`, `wait_for`) have host tests, red
against stubs before the code.

**Mutation check by hand:** 8 mutants, 7 killed. The survivor is `>=` → `>` on `wait_for`'s
deadline, which is equivalent in practice: two `Instant`s are never equal at that granularity,
so the loop ends on the next 50 ms poll either way.

The red on the device is C1's request 015 (nginx served on after its proot was SIGKILLed).
The device request runs the app's Test on Alpine and Ubuntu (83 tests, 92 runs, case 5
included) and C1's `kill-tracer` cycle, which should now leave no nginx process.

### Request 026 (2026-12-20, Android 17, same phone and boot as 015, commit `931c690`)

- **C1's `kill-tracer` cycle:** SIGKILL to nginx's proot. Its `exited` line is 137. At 5 s, at
  60 s and after the restart, neither nginx's master nor its worker was left, and nginx no longer
  answered. The other three containers kept running, all still traced, and no process was
  reparented to init. In 015, nginx kept answering `200` throughout.
- **The terminal scenario now runs:** its own tracer with `sh` as guest, and `pty_answered`
  within 2 s. This confirms 016's fix for passing the environment as pairs.
- **The app's Test**, with the app rebuilt from this commit (same signing key, data kept):
  **92/92 on Alpine 3.24 and 92/92 on Ubuntu 26.04.1**. The `exit` suite passed all five cases on
  both, including "a killed tracer takes its tracees with it".
