# Plan: M3a, supervised lifecycle

Design: [`docs/design/container-engine-m3.md`](../design/container-engine-m3.md) (decisions 1–4
agreed 2026-12-20; the four §14 choices are still to confirm before step 3). One branch per step
from `explore/container-engine`, each with a PR back.

| Step | Branch | Status |
|------|--------|--------|
| 1. proot `PTRACE_O_EXITKILL`, `exit` suite case 5 (§4) | `m3/exitkill` | In review; device check pending |
| 2. Identity check, runtime record, reconcile (§7, §9) | | Not started |
| 3. Supervisor start and stop, wait statuses, logs, foreground service (§5, §6, §8, §10) | | Not started |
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
