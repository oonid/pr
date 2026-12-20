# Container engine A1: direct launch harness

> Part of the container engine exploration (`docs/container-engine-exploration.md`, §12 A1
> and §13 M0–M2). Branch `explore/a1-direct-launch`, merged into `explore/container-engine`,
> never `main`. Execute task by task, with a review after each. Steps use checkbox
> (`- [ ]`) syntax for tracking.

**Goal:** measured answers, in the normal app process, to the questions §13's M2 depends on:
can proot start an image's program directly, without a login shell, with explicit argv, cwd
and environment and only the binds a workload needs, and does the result match the shell path
for the same image? A1 ends with a results table that M2's design can rely on, and with
the bind and environment facts that §10.1 and §10.2 left as NEEDS TEST.

**Decisions this plan follows** (agreed 2026-12-12, `docs/plans/container-engine-m0.md`):
1. The harness is an instrumented test in `:proot-engine`; its test APK targets SDK 35.
2. Binds start from the guest root alone and are added one at a time, only after a fixture
   fails without them; marker files check that nothing else is reachable.
3. Fake root only; Redis runs through its entrypoint and with direct argv.
4. BusyBox, Python and nginx run through the shell path and the direct path and must match;
   Redis and PostgreSQL (`--sysvipc`) are recorded probes; scratch and distroless decide
   whether launch without a shell works. The shell path is `pr-cli login --isolated`.

**Throwaway.** Nothing here changes pr-cli, proot, the app or `:proot-engine`'s main code,
and no binary in `jniLibs` changes. The harness lives in `:proot-engine`'s test sources and
Gradle test settings on this branch only. What M2 later builds into pr-cli is designed from
these results, not copied from the harness.

## What A0 already settled

- Installs by digest work for every fixture; login's shell path runs BusyBox, Python, Node
  and nginx (run-as and app agree).
- Login's default binds put the host's `/data` under the guest's; `--isolated` removes them.
- Redis's entrypoint fails at `setpriv`'s capability call under fake root.
- PostgreSQL fails at `shmget` (ENOSYS); pr-cli never passes proot's `--sysvipc`.
- The test APK is not the app: the harness records its SELinux context and seccomp state in
  every result, as the 006 app scripts did.

## Fixtures

Installed with pr-cli into the test APK's own prefix (`<files>/usr`), separate from the app's
containers, under `a1-*` aliases. Pins and image config as in the M0 plan, plus two:

| Alias | Source | Pin | Used for |
|-------|--------|-----|----------|
| `a1-busybox` | `docker.io/library/busybox` | `sha256:a4b7bbbb14a7e50bec3f6cbc4e2560c9b6792a7ae7062637bdfc25793817d4ff` | short command; also supplies the scratch binary |
| `a1-python` | `docker.io/library/python` | `sha256:9cf2fdca7b3dd6082fd160ff5b8664f108c7441e200018a36554b2e8028f45df` | compiled program with image env |
| `a1-nginx` | `docker.io/library/nginx` | `sha256:4bd7abff67b3541b9f2ff905196b1f29d204c167c238af6f05f49f2fb061788f` | service, readiness, SIGQUIT stop |
| `a1-redis` | `docker.io/library/redis` | `sha256:52d1ea8a654b10f06af3ecda4e9dbcd035c7868b5c49ee7975de917f81de13db` | probe: entrypoint against direct argv |
| `a1-postgres` | `docker.io/library/postgres` | `sha256:e5f8ac607c7d44a0da3a42712a3e978b75fb1757e9f3e1488cd0cca4dbec76e9` | probe: `--sysvipc` |
| `a1-distroless` | `gcr.io/distroless/python3-debian12` | `sha256:6aeda548d0fb86066eba0a2d928ce548d9a10c896fdf473199b58ed2a14f32f7` | no shell, dynamically linked |
| `a1-scratch` | built by the harness | `/busybox`, sha256 `4153c38e5fae82970d47f082bd2de92cc52339220a601290b415de70e3990db0` | no shell, no `/etc`, no interpreter |

**Distroless**, verified on 2026-12-12 against gcr.io: the `nonroot` tag's index
(`sha256:7d1042ce588ab97019fe95c24ffca7bc5a82ccdac572511d5e09bda4435c89c5`) lists that arm64/v8
manifest. Manifest and config (`sha256:3cc7b5a95337f0512127ee6a8c3750ecea1a66123d2f9fb30619d867bae21623`)
hash to their digests. It is an OCI manifest with 43 gzip layers, 19.3 MB. Its config:
Entrypoint `["/usr/bin/python3.11"]`, no Cmd, WorkingDir `/home/nonroot`, User `65532`, Env
`PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin`,
`SSL_CERT_FILE=/etc/ssl/certs/ca-certificates.crt`, `LANG=C.UTF-8`. It has no shell, so
the shell path cannot run it at all; that is the point. Install it by manifest digest
(`gcr.io/distroless/python3-debian12@sha256:6aeda548…`), so no index selection is involved.

**Scratch** replaces §12's built probe without a cross toolchain or a published image. The
pinned BusyBox layer's binary (stored as `bin/[`, the other applets hard-link to it) is a
static-PIE AArch64 executable with no `PT_INTERP`. The harness copies it out of
`a1-busybox`'s rootfs, checks its SHA-256 against the value above, and makes a root that holds
only `/busybox`. That is a derived fixture, pinned by the file's hash instead of a manifest
digest.

## Harness layout

```
android/proot-engine/
  build.gradle.kts                      testOptions.targetSdk = 35; sharedTest source set
  src/androidTest/AndroidManifest.xml   INTERNET and ACCESS_NETWORK_STATE for the test APK
  src/sharedTest/java/id/or/oo/pr/engine/a1/
    DirectLaunch.kt        argv, env and bind sets for proot, built from a launch spec
    ResultLine.kt          one JSON line per run
    ShellCommand.kt        the shell path's command: cd, export, exec, each word quoted
  src/test/java/id/or/oo/pr/engine/a1/
    DirectLaunchTest.kt    JVM tests for the builder (red first)
    ResultLineTest.kt
    ShellCommandTest.kt
  src/androidTest/java/id/or/oo/pr/engine/a1/
    A1Harness.kt           prefix, installs through pr-cli, process start, stop, capture
    A1Test.kt              one test method per fixture
```

`src/sharedTest` is added to both the `test` and the `androidTest` source sets, so the pure
parts (argv, env, binds, result format) run as JVM tests in CI, and the device-only parts stay
in `androidTest`.

**Processes.** `java.lang.ProcessBuilder` with a cleared environment; the program is
`<nativeLibraryDir>/libproot.so` for the direct path and `libpr-cli.so` for installs and the
shell path, both in the test APK's native library directory (`useLegacyPackaging = true`).
stdout and stderr go to files in the test's own files directory, not to the harness's own
streams, to avoid A0's inherited-stderr artifact. A run that needs a PTY uses
`PtyNative.forkPtyWithPid` as the PTY contract tests do.

**pr-cli environment** (installs and the shell path), as `PrCliCommand` sets it:
`APP_PREFIX=<files>/usr`, `PROOT_TMP_DIR=<cache>`, `TMPDIR=<cache>`, `APP_DNS_SERVERS` from
the active network, `PATH=<files>/usr/bin:/system/bin`. The harness creates the prefix
directories `PrBootstrap.createDirectories` makes (`tmp`, `etc/pr`,
`var/lib/pr/installed-rootfs`, `var/lib/pr/dlcache`) and no symlinks: pr-cli finds
`libproot.so` beside its own executable.

**Direct path.** proot's argv, built by `DirectLaunch` from a launch spec (rootfs, guest argv,
guest cwd, guest env, bind set, extra proot options):

```
libproot.so --rootfs=<rootfs> --cwd=<cwd> --change-id=0:0 --kernel-release=6.17.0-pr
            --link2symlink --kill-on-exit -L [--bind=…]… [--sysvipc] <guest argv…>
```

Process environment: the guest env from the image config, every `Env` entry as the config
has it (configs fetched by digest on 2026-12-13 and hashed to their digests), plus
`PROOT_NO_SECCOMP=1`, `PROOT_LOADER=<nativeLibraryDir>/libproot-loader.so`,
`PROOT_TMP_DIR=<cache>` and `PROOT_L2S_DIR=<rootfs>/.l2s` when that directory exists. proot
passes its own environment to the first tracee, so the guest sees the `PROOT_*` variables;
every direct run records the keys it passed, and the exposure run prints the keys the guest
itself sees, to measure exactly that (§10.1).

**Shell path.** The same argv, cwd and env, as one login command:
`cd '<cwd>' && export K='v' … && exec '<argv0>' '<argv1>' …`, each word single-quoted
(`ShellCommand.kt`). pr-cli login prints nothing on stdout when it succeeds, so stdout
compares directly.

**Bind sets**, tried in this order; a fixture's result names the first set it passed with:

| Set | Adds |
|-----|------|
| `none` | nothing: the guest root only |
| `l2s` | `<rootfs>/.l2s` at its own host path, and also at the other app-data spelling (`/data/user/0/…` and `/data/data/…`), when `.l2s` is a directory. Added 2026-12-13 after request 007 (decision 2): BusyBox failed without it |
| `dev` | `/dev/null`, `/dev/zero`, `/dev/urandom`, `/dev/urandom:/dev/random` |
| `proc` | `/proc`, `/proc/self/fd:/dev/fd` |
| `tmp` | `<rootfs>/tmp:/dev/shm` |
| `sys` | `/sys` |

Sets are cumulative. DNS needs no bind: install writes `etc/resolv.conf` into the rootfs. A
fixture that fails with every set is recorded with its first error under the largest set.

**Exposure checks.** Before the runs, the harness writes a marker file into its files
directory, its cache directory and the prefix. For each set, a BusyBox direct run tries to
read each marker by its host path, lists `/`, `/data` and `/proc/self/fd`, and reads
`/proc/self/status` (`Uid`, `Seccomp`). Expected: no marker is readable under any set; with
`proc`, only descriptors 0, 1 and 2 are open. Where `/proc` is bound, `/proc/1/root` and
`/proc/self/cwd` are also tried, since proot translates paths but is no security boundary
(§10.2); what is reachable through them is recorded, not hidden.

**Results.** One JSON line per run in `<files>/a1/results.jsonl`: fixture, path (`shell` or
`direct`, or `install` and `remove`), bind set, argv, cwd, env keys, extra options, exit code
or signal, stdout and stderr (first 4 KiB each), readiness time where a probe applies,
duration, the harness's SELinux context and `Seccomp` line, and facts (the first line that
names an error, the stderr tail when stderr was longer, and per test: markers read,
descriptors, survivors, the stop signal sent). A status of 128+N counts as signal N only when
the harness sent N. Collected with
`adb shell run-as id.or.oo.pr.engine.test cat files/a1/results.jsonl`.

## Runs

The shell path is `pr-cli login <alias> --isolated -- '<command>'`; the direct path is proot
with the argv below. Both use the same image env, cwd and expected result.

| Fixture | Direct argv (cwd) | Shell command | Expected | Gate |
|---------|-------------------|---------------|----------|------|
| BusyBox | `/bin/busybox printf %s ok` (`/`) and `/bin/busybox false` | same, through `sh -c` | `ok`, exit 0; exit 1 | must match |
| Python | `python3 -c 'import json,sqlite3,ssl,sys,os;print(sys.version.split()[0],os.getcwd(),os.environ["LANG"])'` (`/`) and `python3 -c 'raise SystemExit(7)'` | same | `3.13.18 / C.UTF-8`, exit 0; exit 7 | must match |
| nginx | `/usr/sbin/nginx -g 'daemon off;' -c /etc/nginx/a1.conf` (`/`), config listening on 127.0.0.1:8081, error log in `/var/log/nginx/a1.err` | `/docker-entrypoint.sh nginx …` with the same config | `GET /` from the harness returns the page within 10 s; SIGQUIT from the harness to the master's PID (from its pid file) ends proot with exit 0 within 5 s; no survivors | must match |
| Redis, entrypoint | `docker-entrypoint.sh redis-server --bind 127.0.0.1 --port 6381 --pidfile /tmp/a1-redis.pid` (`/data`) | same | record: A0 saw `setpriv` fail | probe |
| Redis, direct | `redis-server --bind 127.0.0.1 --port 6381 --pidfile /tmp/a1-redis.pid --save ''` (`/data`) | — | `PING` from the harness answers `PONG`; SIGTERM ends it | probe |
| PostgreSQL | `docker-entrypoint.sh postgres -c listen_addresses=127.0.0.1 -c port=55433`, `POSTGRES_PASSWORD=a1-throwaway`, with and without `--sysvipc` | — | record how far `initdb` and the server get with each | probe |
| Distroless | `/usr/bin/python3.11 -c 'import sys,os;print(sys.version.split()[0],os.getcwd());print(open("/proc/self/maps").read().count("libc.so"))'` (`/home/nonroot`) | not possible: no shell | prints the version, `/home/nonroot`, and a nonzero libc count (the dynamic loader found glibc); exit 0 | gates no-shell launch |
| Scratch | `/busybox printf %s ok` and `/busybox false` (`/`) | not possible: no shell | `ok`, exit 0; exit 1 | gates no-shell launch |
| Privilege drop (after 007) | Python: `setgroups([])`, `setresgid(999,999,999)`, `setresuid(999,999,999)` with `getres*id` between, under `none` and `proc`; Redis: `setpriv` with `--clear-groups`, `--regid=999`, `--reuid=999`, then all three, running `id` (`/data`, `proc`) | — | record which call fails and with what | probe |
| PostgreSQL, login's binds (after 007) | as above, with `l2s` plus login's isolated binds: whole `/dev`, `/proc`, `/sys`, `/proc/self/fd:/dev/fd`, `/dev/urandom:/dev/random`, `<rootfs>/tmp:/dev/shm`; with and without `--sysvipc` | — | record whether initdb reads `/dev/fd/63` and how far it gets | probe |

The harness checks readiness itself (HTTP from Kotlin, Redis `PING` over a socket, a TCP
connect for PostgreSQL), so no client program runs inside the guest. Services are stopped by
the signal named above, sent to the PID in their pid file (proot does not change PIDs, so
the guest's PID is the host's); nginx and Redis write theirs to the guest's `/tmp`,
PostgreSQL to `$PGDATA/postmaster.pid`, which the harness removes before each PostgreSQL
attempt. After each service run, any process of the test APK's UID whose command line names
the service or `libproot` is a survivor: recorded, then killed.

## Acceptance

- **Direct matches shell** for BusyBox, Python and nginx: same stdout, exit code or signal and
  readiness, with each fixture's smallest passing bind set recorded.
- **No-shell launch** passes for scratch and distroless as expected above.
- **Exposure:** no marker readable under any set; descriptors and what `/proc` exposes
  recorded.
- **Environment:** the guest env keys recorded for every direct run, showing which `PROOT_*`
  variables reach the guest.
- **Probes recorded** with their first named cause: Redis both ways, PostgreSQL with and
  without `--sysvipc`.
- Every result line carries the harness's context; the test APK targets SDK 35 (checked
  with `aapt2 dump badging` on the built APK).

## Tasks

### Task 1: shared source set and launch builder, red first

- [x] Add `src/sharedTest/java` to the `test` and `androidTest` source sets in
      `proot-engine/build.gradle.kts`.
- [x] Write `DirectLaunchTest` (JVM) first: argv order as above; `--sysvipc` only when
      asked; each bind set adds exactly its rows; `PROOT_L2S_DIR` only when `.l2s` exists;
      the env holds the guest env plus the four `PROOT_*` values and nothing from the host.
      See it fail.
- [x] Write `DirectLaunch` until it passes.
- [x] Same for `ResultLineTest` and `ResultLine`: JSON escaping, output capped at 4 KiB,
      signal against exit code.
- [x] Manual mutation check (AGENTS.md): flip the bind-set order and an env filter, and see
      a test fail.

Done 2026-12-13, in CI only (this box has no JDK). Red: run 49091121369, 15 of the 16
DirectLaunch and ResultLine tests fail with `NotImplementedError` against stubs (the
bind-set order test passes against the stub's enum); run 49091480538, the 3 ShellCommand
tests fail the same way. Green: run 49092009422. Mutation check: eight mutants in one
throwaway PR (#77, closed unmerged), run 49093041352, 11 tests fail and each mutant fails at
least one test no other mutant fails: `dev` and `proc` swapped; `--sysvipc` inverted;
the guest env put over proot's values; `.l2s` taken when it is a file; any status over 128
taken as the sent signal; the cap at `>=`; the single quote escaped as `\'`; `export` with an
empty env.

### Task 2: test APK settings

- [x] `testOptions.targetSdk = 35` in `proot-engine/build.gradle.kts`.
- [x] `src/androidTest/AndroidManifest.xml` with `android.permission.INTERNET`.
- [x] CI's `:proot-engine:assembleDebugAndroidTest` builds it; the device request checks the
      target SDK with `aapt2 dump badging`.

### Task 3: harness runtime

- [x] `A1Harness`: prefix directories, pr-cli environment, install by digest (skipped when
      `inspect-install` reports `ready` with the expected `manifest_digest`), process start
      with output files, stop by signal, timeouts, context capture, result lines.
- [x] Marker files and the exposure check.
- [x] Scratch root built from `a1-busybox`, its SHA-256 checked.
- [x] nginx's `/etc/nginx/a1.conf` written into `a1-nginx`'s rootfs by the harness (one
      worker, `127.0.0.1:8081`, pid and error log in files).

### Task 4: fixture tests

- [x] `A1Test` methods: `exposure`, `busybox`, `python`, `nginx`, `redis`, `postgres`,
      `distroless`, `scratch`. Each records results and only fails on harness errors (a
      fixture failing is a result), except the gate assertions for BusyBox, Python, nginx,
      distroless and scratch, which fail the test so the request shows them at once.

### Task 5: CI, then the device request

- [x] Push; CI must pass (`:proot-engine:testDebugUnitTest`, `:proot-engine:assembleDebugAndroidTest`).
- [x] Write the device request: build `./gradlew :proot-engine:assembleDebugAndroidTest`,
      install `proot-engine/build/outputs/apk/androidTest/debug/proot-engine-debug-androidTest.apk`,
      check the target SDK, run
      `adb shell am instrument -w -r -e class id.or.oo.pr.engine.a1.A1Test id.or.oo.pr.engine.test/androidx.test.runner.AndroidJUnitRunner`
      (or one method at a time), and collect `results.jsonl`. About 220 MB of downloads into
      the test APK's own data, which `adb uninstall id.or.oo.pr.engine.test` removes.
      The steps are scripted in `scripts/explore/a1.sh` (facts, badging, install, one
      instrument call per method in the order exposure, busybox, scratch, python,
      distroless, nginx, redis, postgres, then collect and processes).
- [x] Fill in Results below and the report's Progress row.

### Task 6: follow-up to request 007

- [x] `l2s` bind set after `none` (`DirectLaunch`), and extra binds a spec can add after its
      set (`LaunchSpec.extraBinds`, labelled `<set>+<binds>` in results). Red: run
      49096579328 (6 tests fail against stubs); green: run 49097013962. Mutation check: five
      mutants (#79, closed), run 49097669899: four fail a test of their own; the fifth
      (`.l2s` taken when it is a file) was masked, so a test with a plain `.l2s` file was
      added; alone against that mutant it fails (#80, run 49098287067).
- [x] The shell path takes the same `l2s` rows through `login --custom-bind` when the direct
      run passed with `l2s` or a larger set.
- [x] `privdrop` method and PostgreSQL's attempts with login's binds (Runs table).
- [x] Device request 008: rerun every method, collect results.
- [x] Fill in the 008 results.
- [x] `hardlinks` method: link targets, a non-isolated login, BusyBox installed again under
      the canonical spelling (`a1-busybox-canon`) with the exposure check and the shell/direct
      match on it.
- [x] Device request 009: `hardlinks`, then fill in its results.

## Not verifiable in this box

This box has no Java and no Android SDK, so the Kotlin is compiled and the JVM tests are
run only by CI, and the harness only on the phone through a request. The plan's facts about
pr-cli and proot come from the source at the trunk's commit; the fixture facts were checked
against the registries on 2026-12-12.

## Results

### Request 007 (2026-12-13)

Commit `2682da9`, same phone as A0 (Samsung, Android 17 SDK 37, arm64, GKI 6.6, 4 KiB pages),
over `adb`. Test APK `id.or.oo.pr.engine.test`: `targetSdkVersion:'35'`, INTERNET and
ACCESS_NETWORK_STATE, the three native executables extracted. Every result line carries
`u:r:untrusted_app…` and `Seccomp: 2`: the app context, not run-as. 50 result lines; all
eight methods ran, in 2 min 28 s, with no process left afterwards. Installs by digest:
BusyBox 3.2 s, Python 6.4 s, nginx 10.0 s, Redis 8.8 s, PostgreSQL 13.3 s, distroless
92.7 s (43 layers), 693 MB in the prefix. Durations are 100 ms steps: Android's
`Process.waitFor(timeout)` polls every 100 ms, so they are upper bounds.

| Fixture | Direct: smallest set, result | Shell (`login --isolated`) | Gate |
|---------|------------------------------|----------------------------|------|
| Python | `none`: `3.13.18 / C.UTF-8`, exit 0; exit 7 | same stdout, exit 0; exit 7 | **pass**: match |
| nginx | `none`: `GET /` 200 after 206 ms; SIGQUIT to the master, proot exits 0; no survivors | through the entrypoint: 200 after 204 ms; exit 0; no survivors | **pass**: match |
| Scratch | `none`: `ok`, exit 0; exit 1 | no shell | **pass** |
| Distroless | `proc`: `3.11.2 /home/nonroot`, libc mapped 4 times, exit 0. Under `none` and `dev` Python started and printed the first line, then could not open `/proc/self/maps` (the check needs `/proc`, Python does not) | no shell | **pass** |
| BusyBox | every set: proot exits 1 before launch with only `fatal error: see 'libproot.so --help'` | exits 1 the same way | **fail**: both paths, cause below |
| Exposure | every set fails as BusyBox does: no data | — | not measured |
| Redis, entrypoint | every set: `setpriv: setresgid failed: Operation not permitted`, exit 127 | same | probe |
| Redis, direct | `none`, `dev`: exit 1, `Failed to test the kernel for a bug…` (Redis reads `/proc`); `proc`: `PONG` after 209 ms, SIGTERM, exit 0, no survivors | — | probe: runs with `proc` |
| PostgreSQL | `none`, `dev`: `gosu`: `stat /proc/self/exe: no such file or directory`; `proc` and up: initdb starts, then `could not open file "/dev/fd/63" for reading`; the same with `--sysvipc`, which is never reached | — | probe |

**BusyBox: hard links under isolation.** (Corrected by 008, below: the bind is not the cause;
the path spelling is.) The BusyBox image's programs are hard links (every
applet links to one binary). pr-cli installs a hard link in the link2symlink layout: the
name is a symlink to `<rootfs>/.l2s/.l2s.<name>NNNN`, an **absolute host path**, spelled with
the prefix it was given (`/data/user/0/<pkg>/…`, the app's `filesDir`). proot reads an
absolute symlink target as a guest path (`docs/important-notes.md`, "L2S links and the two
app-data paths"), and login reaches those paths only because it binds the app directory
under both spellings. With `--isolated` and on the direct path nothing binds it. Reading proot's source, its
start-up lookup of the program most likely ends in `detranslate_path`, which fails without a
message (`-EPERM`) for a host path outside its canonical root (`/data/data/<pkg>/…`, where
`/data/user/0` leads). That is why stderr holds only "fatal error". Evidence: the same
BusyBox binary copied into the scratch root as a regular file runs with `none`; Python,
whose programs are not hard links, runs on both paths; A0's BusyBox pass used a
non-isolated login. The `/bin/sh` the shell path starts is a hard link too, so `login
--isolated` fails for this image in the app as it stands on `main`.

**Redis: privilege drop in the app context.** Under run-as (006) `setpriv` got past
`setresgid` and failed at the capability call; in the app it fails at `setresgid` itself.
Cause not known yet (NEEDS RESEARCH): fake root emulates `setresgid` (`fake_id0` turns the
call into a no-op on entry and answers it on exit, allowing any value while the fake
effective UID is 0), so the EPERM comes from some path that differs between run-as and the
app context. Redis started as root with its own argv
runs and stops cleanly once `/proc` is bound.

**PostgreSQL.** `gosu` needs `/proc`; with it, initdb stops reading its password file from
the entrypoint's `<(…)` (`/dev/fd/63`). A0's login got past that point to `shmget`, so the
binding `/proc/self/fd:/dev/fd` behaves differently here: either the app context or the
missing whole-`/dev` bind. `--sysvipc` is not reached. `gosu`'s privilege drop may meet the
same EPERM as Redis's `setpriv`.

**What A1 settles so far.**
- Launch without a shell works: a static binary in a root holding only itself, and a
  dynamically linked glibc program (distroless) with no binds at all.
- Direct launch matches login's shell path for Python and nginx, with **no binds**: no
  `/dev`, `/proc`, `/tmp` or `/sys`. Readiness and stop by signal work the same way.
- Binds are a per-workload fact: Redis, distroless's check and PostgreSQL's `gosu` need
  `/proc`; none of the fixtures needed `dev`, `tmp` or `sys` before failing for another
  reason.
- Images with hard-linked programs need the container's own `.l2s` store reachable at its
  host path, or links stored another way. This also breaks `login --isolated` today.
- Redis's privilege drop (`setpriv`) fails in the app context; PostgreSQL's (`gosu`) is not
  reached yet.

**Not answered yet:** exposure (markers, descriptors, `/proc/1/root`, the guest's own env
keys) and BusyBox's shell/direct match, both blocked by the hard-link failure.

### Request 008 (2026-12-13)

Commit `6f9ea3b`, same phone, app context in every line. Fixtures reused (every install
`skipped`); 67 result lines; all nine methods in 21 s; no process left. Python, nginx,
scratch and distroless repeat 007's results.

| Probe | Result |
|-------|--------|
| BusyBox, exposure with `l2s` | **Still fail** on every set, `l2s` included, with the same bare "fatal error". The bind is not the cause (below) |
| Privilege drop, Python | Under `none` and `proc`: `setgroups([])`, `setresgid(999,999,999)` and `setresuid(999,999,999)` all succeed; `getres*id` then reads 999. Fake root answers every call |
| Privilege drop, `setpriv` | `--clear-groups id`: exit 0, but `id` still lists the host's supplementary groups (`aid_inet` and the app's): fake root accepts `setgroups` and `getgroups` reports the real ones. `--reuid=999 id`: uid 999, exit 0. `--regid=999` alone is refused by setpriv itself (needs a groups option). `--reuid=999 --regid=999 --clear-groups`: `setresgid failed: Operation not permitted`, as in Redis's entrypoint |
| PostgreSQL, login's binds | initdb now reads `/dev/fd/63`, `gosu` drops to `postgres`, and the bootstrap reaches `shmget(…, 56, 03600)`: without `--sysvipc` ENOSYS (as in A0), with `--sysvipc` **ENOSPC** ("No space left on device"): proot now handles the call but refuses the segment |

**Redis's EPERM explained.** util-linux `setpriv` sets `PR_SET_KEEPCAPS`, then the user IDs,
then the group IDs, relying on the capabilities it kept. Fake root has no capability model:
`fake_id0` allows `setresgid` only while the fake effective UID is 0 (its `HAS_CAP(SETUID)`
is commented out), and by then it is 999. Python's order (groups, then GID, then UID) and
`gosu`'s pass for the same reason. Under run-as (006) setpriv stopped earlier, at
`PR_SET_KEEPCAPS` ("keep process capabilities failed"); in the app that call succeeds. An
engine that runs entrypoints unchanged needs fake root to track kept capabilities, or a
setpriv-style drop fails; that is a proot change (NEEDS RESEARCH for M2).

**`/dev/fd`.** The difference between the `proc` set, where initdb cannot open
`/dev/fd/63`, and login's binds, where it can, is the whole `/dev` bind; the
`/proc/self/fd:/dev/fd` row is in both. Which part of `/dev` makes it work is not isolated.

**BusyBox: the cause is the path spelling, not the bind.** In proot's source: when a path
resolves to a link2symlink name, the link2symlink hook replaces the resolved host path with
the link's raw target (`readlink` twice). pr-cli wrote those targets with the prefix it was
given, `/data/user/0/<pkg>/…`. proot's root and every binding's host path are canonical
(`realpath`), `/data/data/<pkg>/…`. At start-up proot turns the program's host path back
into a guest path (`detranslate_path`), finds it under neither, and fails with `-EPERM` and
no message. A bind cannot help, because bindings are matched by their canonical host path.
This also explains why A0 passed: under run-as pr-cli used the default prefix, spelled
`/data/data/…`. The `hardlinks` method checks this by installing the same image with the
canonical spelling. If confirmed, the app on `main` is affected for any login whose first
program is a hard link, not only `--isolated` ones; issue #78 is updated accordingly.

### Request 009 (2026-12-13)

Commit `36cc964`, same phone, app context. `hardlinks` passed (1 test, 5 s); 14 result lines;
no process left.

| Run | Result |
|-----|--------|
| Link targets | `a1-busybox` (installed with the app's spelling): `bin/busybox` → `/data/user/0/<pkg>/files/usr/…/a1-busybox/rootfs/.l2s/.l2s.[0001` → `….[0001.0400`. `a1-busybox-canon` (same image, prefix spelled `/data/data/<pkg>/…`): the same chain under `/data/data/…` |
| Non-isolated `pr-cli login` of `a1-busybox` | exit 1, bare "fatal error": **not only `--isolated`** |
| `a1-busybox-canon`, direct | `none`: `ok`, exit 0; `false`, exit 1. No bind needed, not even `l2s` |
| `a1-busybox-canon`, `login --isolated` | `ok`, exit 0; exit 1: **matches direct** |
| Exposure on `a1-busybox-canon` | runs under all six sets (below) |

**The spelling explanation holds.** The same image with link targets spelled like proot's
canonical root runs on both paths with no binds; with the app's spelling it fails on every
path, isolated or not. Issue #78 is updated: on `main`, any login whose first program is a
hard link fails in the app, because the app passes `APP_PREFIX` as `/data/user/0/…` (fixed
on `main` by PR #81; see § #78 fixed on `main`). The
`l2s` bind set turned out unnecessary; it stays in the harness as a recorded attempt.

**Exposure**, BusyBox direct under each set (markers in the test APK's files, cache and
prefix directories, read by their canonical host paths):
- **No marker is readable under any set.** `cat` gets ENOENT for all three.
- `/` holds only the image's own directories. With `l2s` and the larger sets, `/data` also
  appears, holding only the empty directories proot creates to reach the bound store
  (`/data/data`, `/data/user`): the `l2s` bind reveals the store's path, nothing else.
- Descriptors (with `/proc`): 0 → `/dev/null`, 1 and 2 → the harness's output file, shown
  by its **host path** (`/data/data/<pkg>/files/a1/run-N.out`), plus `ls`'s own directory
  descriptor. Nothing else is inherited.
- `/proc/self/status` shows the **real UID** (10267, the app's) and `Seccomp: 2`: fake root
  does not rewrite it. `/proc/1/root` is not there (ENOENT). `/proc/self/cwd` reads `/`.
- Guest env keys, under every set: `PATH`, `PROOT_L2S_DIR`, `PROOT_LOADER`,
  `PROOT_NO_SECCOMP`, `PROOT_TMP_DIR`, plus `PWD` and `SHLVL` from the shell. **proot's own
  variables reach the guest** (§10.1); `PROOT_L2S_DIR` and `PROOT_TMP_DIR` carry host paths.

## A1 outcome

Acceptance, as the plan set it:
- **Direct matches shell** for BusyBox (installed with the canonical spelling), Python and
  nginx: same stdout, exit codes and readiness, each with **no binds**.
- **No-shell launch** passes: scratch (static, alone in its root) with no binds; distroless
  (dynamic glibc) starts with no binds, its check needs `/proc`.
- **Exposure:** no marker readable under any set; descriptors 0–2 only; what `/proc` shows
  is recorded above.
- **Environment:** `PROOT_NO_SECCOMP`, `PROOT_LOADER`, `PROOT_TMP_DIR` and `PROOT_L2S_DIR`
  reach the guest.
- **Probes:** Redis runs started directly with `/proc`; its entrypoint fails at `setpriv`
  (fake root has no capability model). PostgreSQL needs `/proc` and the whole `/dev`, then
  stops at `shmget`: ENOSYS, or ENOSPC with `--sysvipc`.
- Every line carries the app context (`untrusted_app`, `Seccomp: 2`); the test APK targets
  SDK 35.

What M2's design takes from A1:
1. A direct launch (explicit argv, cwd, env) works, and needs no shell.
2. Binds are per workload, starting from none: `/proc` for programs that read it (Redis,
   `gosu`), the whole `/dev` for `/dev/fd` users; the rest stays unbound.
3. Link targets must use the path proot resolves the rootfs to. This was a `main` bug,
   #78, fixed there by PR #81 (§ #78 fixed on `main`): pr-cli canonicalises `APP_PREFIX`.
   M2's launcher must spell every path it hands proot the same way.
4. Strip or rename proot's variables before the guest sees them, and expect host paths in
   `/proc/self/fd` and the real UID in `/proc/self/status`.
5. Entrypoints that drop privileges the setpriv way need capability tracking in fake root,
   and PostgreSQL needs working SysV shared memory (`--sysvipc` gives ENOSPC): both proot
   work, NEEDS RESEARCH before M2 promises them.

## #78 fixed on `main` (requests 010–011)

PR #81 (`d9a8554`, `be46cf3`, `1493b8b` on `main`, 2026-12-13) makes pr-cli's `get_prefix()`
canonicalise `APP_PREFIX`, so the rootfs, `PROOT_L2S_DIR` and every L2S link it writes use
the spelling proot resolves to.

- **Request 010** checked through `adb shell run-as` and saw no change: in that context
  `/data/data` and `/data/user/0` are two real directories, and canonicalising keeps each
  as it is. It did confirm the rule: a login whose first program is a hard link works when
  the rootfs spelling at login matches the links' spelling (ordinary logins bind both
  spellings; isolated ones do not).
- **Request 011** checked in the app, where `/data/user/0` resolves to `/data/data`:
  BusyBox installed from the app gets `/data/data/…` targets and its terminal opens; a
  container installed before the fix (`/data/user/0` targets) still fails with the bare
  "fatal error". The app's Test: 91/91 on Alpine and on Ubuntu 26.04, as before.
- Containers installed before the fix are not repaired; reinstalling one rewrites its links.

The trunk gets the fix when `main` is next merged into it. Until then the harness's
`canonical` mode stands in for it.
