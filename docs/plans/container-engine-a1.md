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
- [ ] Write the device request: build `./gradlew :proot-engine:assembleDebugAndroidTest`,
      install `proot-engine/build/outputs/apk/androidTest/debug/proot-engine-debug-androidTest.apk`,
      check the target SDK, run
      `adb shell am instrument -w -r -e class id.or.oo.pr.engine.a1.A1Test id.or.oo.pr.engine.test/androidx.test.runner.AndroidJUnitRunner`
      (or one method at a time), and collect `results.jsonl`. About 220 MB of downloads into
      the test APK's own data, which `adb uninstall id.or.oo.pr.engine.test` removes.
      The steps are scripted in `scripts/explore/a1.sh` (facts, badging, install, one
      instrument call per method in the order exposure, busybox, scratch, python,
      distroless, nginx, redis, postgres, then collect and processes).
- [ ] Fill in Results below and the report's Progress row.

## Not verifiable in this box

This box has no Java and no Android SDK, so the Kotlin is compiled and the JVM tests are
run only by CI, and the harness only on the phone through a request. The plan's facts about
pr-cli and proot come from the source at the trunk's commit; the fixture facts were checked
against the registries on 2026-12-12.

## Results

(filled in after the device request)
