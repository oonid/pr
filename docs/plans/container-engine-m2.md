# Plan: M2, structured foreground launch

Design: [`docs/design/container-engine-m2.md`](../design/container-engine-m2.md) (decisions D1–D5
confirmed 2026-12-13). One branch per step from `explore/container-engine`, each with a PR back.

| Step | Branch | Status |
|------|--------|--------|
| 1. Keep the image config at install (§3) | `m2/config` | Done: PR #85 |
| 2. Launch plan, validation, resolver, `launch --plan` (§4–§6, §8, §9) | `m2/plan` | Done: PR #86 |
| 3. proot `--guest-env-fd`; launch starts proot (§7) | `m2/guest-env` | Done: PR #87 (device check in step 4) |
| 4. Device acceptance test and request (§11) | `m2/device` | Done: PR #88, requests 012–014 |

## Step 1: config kept at install

An OCI install writes the verified config bytes to `containers/<alias>/config.json` and records
`provenance.config_digest`. Containers installed before have neither.

## Step 2: the launch plan

`pr-cli launch <alias> --plan` prints `{"schema":1,"plan":{…}}` and exits 0, or prints one line
`pr-cli: launch: <CODE>: <message>` on stderr (and, with `--json`, the error object on stdout)
and exits 125, 126 or 127. Without `--plan` it validates the same way and then starts proot
(step 3). The command is hidden from `--help`.

| Code | Exit | When |
|------|------|------|
| `INVALID_ALIAS` | 125 | not a name pr-cli accepts |
| `INSTALL_INSPECTION_FAILED` | 125 | the install state cannot be read |
| `CONTAINER_NOT_FOUND` | 125 | not installed |
| `CONTAINER_NOT_READY` | 125 | being installed, or the install was interrupted |
| `NOT_AN_OCI_CONTAINER` | 125 | a distribution (plugin) install; use `login` |
| `IMAGE_CONFIG_UNAVAILABLE` | 125 | no `config.json` and no explicit command, or it cannot be read |
| `CONFIG_INVALID` | 125 | malformed config, a wrong type, an image `Env` entry without `=`, a NUL or more than 128 KiB in the arguments, `config.json` over 1 MiB |
| `NO_COMMAND` | 125 | empty argv or empty argv[0] |
| `ENV_INVALID` | 125 | `--env` without `=`, an empty key or one with `=` or NUL, a NUL value, more than 128 KiB |
| `ENV_RESERVED` | 125 | `PROOT_*`, `LD_*` except `LD_LIBRARY_PATH`, `APP_PREFIX`, `APP_DNS_SERVERS`; setting or unsetting `PWD` |
| `USER_UNSUPPORTED` | 125 | `User` other than root (`0`, `root`, both parts of `uid:gid`) without `--user root` |
| `CWD_NOT_FOUND` | 125 | the working directory is missing or not a directory |
| `EXECUTABLE_NOT_FOUND` | 127 | the program is not in the rootfs or the guest `PATH` |
| `PATH_LOOP` | 127 | more than 40 symbolic links on the way |
| `LINK_SPELLING` | 127 | the program or interpreter is a hard link stored under another spelling of the app directory (#78); reinstall |
| `NOT_EXECUTABLE` | 126 | not a regular file, no execute bit, neither ELF nor `#!`, a malformed ELF |
| `WRONG_ARCHITECTURE` | 126 | an ELF that is not 64-bit little-endian for this device's machine |
| `INTERPRETER_NOT_FOUND` | 127 | the ELF `PT_INTERP` or `#!` interpreter is not in the rootfs |
| `PROOT_START_FAILED` | 125 | (step 3) the shm bind's `<rootfs>/tmp` cannot be made, the guest environment cannot be passed, or proot cannot be executed |

The resolver (`guest_path.rs`) walks guest paths inside the rootfs: absolute link targets restart
at the rootfs, `..` stops there, a host path outside it is read as a guest path. A symlink to
`<rootfs>/.l2s/<file>` is the hard-link store and resolves to that file under the link's own guest
path; a target in the same container's store under another spelling is `LINK_SPELLING`.

Testing: 48 new unit tests (resolver 21, plan 24, CLI 3), red first; a hand mutation check of 24
mutants, all killed after tests were tightened in five places and one dead check removed (two not
run: removing the link limit hangs the loop test; an empty-`WorkingDir` filter is equivalent). A host run of
`launch --plan` against a throwaway prefix gave the expected plan, `INTERPRETER_NOT_FOUND` before
the loader was added, and `CONTAINER_NOT_FOUND`.

## Step 3: guest-only environment, and launch starts proot

**proot.** A new option, `--guest-env-fd=<fd>` (`src/proot/src/cli/proot.c`): proot reads
NUL-terminated `NAME=VALUE` entries from the descriptor while it parses options (at most 256 KiB;
the last entry must end with NUL), closes it, and the first program starts with `execve` and
exactly those entries (`launch_process` in `tracee/event.c`) instead of inheriting proot's own
environment. proot itself still reads its `PROOT_*` settings from its environment. Without the
option nothing changes, so `login` is unaffected. The loader only skips the environment block on
the stack, so it does not depend on it.

**pr-cli.** Without `--plan`, launch now:

1. creates `<rootfs>/tmp` (mode 1777) when the `shm` kind is asked for;
2. refreshes a pr-cli-managed `/etc/resolv.conf`, as `login` does (`--plan` changes nothing);
3. writes the plan's env to a pipe (enlarged with `F_SETPIPE_SZ` when the env is bigger than the
   pipe; it never blocks), keeps only the read end open across exec;
4. exec's `libproot.so --guest-env-fd=<n> <proot_args>` with a cleared environment plus
   `PROOT_NO_SECCOMP`, `PROOT_LOADER`, `PROOT_TMP_DIR`, `TMPDIR` and, when `<rootfs>/.l2s` is a
   directory, `PROOT_L2S_DIR`. The caller's own variables never reach proot or the guest.

**Testing.** The C change has no host test: it compiles cleanly with `-Wall -Wextra` against the
pinned talloc header, and its red run is A1's device result (`PROOT_*` in the guest with the
current `libproot.so`); step 4 is the green run. pr-cli: 4 host integration tests
(`tests/launch_tests.rs`) run a copy of `pr-cli` beside a stand-in `libproot.so` script that
records its arguments, environment and the descriptor's bytes; they failed first with
`LAUNCH_NOT_AVAILABLE` (one passed before and after: a failure found before start runs nothing).
Two more tests came after the code (a 100 KiB environment through the pipe; `resolv.conf`
refreshed on start, untouched by `--plan`). A hand mutation check of 10 mutants over the start
path: all killed (dropping the pipe-size check hangs the large-environment test).

## Step 4: device acceptance

`M2Test` (`android/proot-engine/src/androidTest/.../m2/`) reuses `A1Harness` and A1's pinned
fixtures, with its own work directory (`files/m2`), and runs `libpr-cli.so launch` from the test
APK's process. `scripts/explore/m2.sh` is `a1.sh` with M2's class, methods and work directory.
Each method fails on its gate:

| Method | Runs | Passes when |
|--------|------|-------------|
| `busybox` | `printf %s ok`, `false`, the image's default command (`sh`, stdin `/dev/null`) | `ok`/0, 1, 0; the plan's argv is `["sh"]`; nothing left running |
| `environment` | `env` with `--env M2_SET=yes --env M2_EMPTY=`, directly and under `sh -c` | the guest's environment is exactly the plan's `env`; no `PROOT_*`, `APP_*`, `ANDROID_*` or `TMPDIR` in either |
| `failures` | missing cwd, missing program (path and PATH), file without exec bit, ELF with a missing interpreter, x86-64 ELF, a link spelled `/data/user/0` or `/data/data` (the other one), `LD_PRELOAD` and `PROOT_LOADER` in `--env`, `User 1000` (config edited in a second BusyBox), absent alias, `--json` | each its code and exit (125/126/127), stdout empty, no proot started; `--user root` runs the `User 1000` copy |
| `exposure` | A1's marker script under no binds, each kind alone, and all of `dev proc shm sys` | exit 0 and no marker read |
| `python` | A1's Python check, `SystemExit(7)`, a nested `sh` from `subprocess`, the default command; `LD_LIBRARY_PATH` at an empty copy of the image's `libpython3.*.so.1.0`, then at a missing directory | A1's stdout, 7, `nested`, 0; the empty `libpython` breaks the start (musl's loader sees the variable), the missing directory does not |
| `nginx` | the image's entrypoint (`/docker-entrypoint.sh nginx …`) with `--bind dev-basic` (the entrypoint writes to `/dev/null`), listening on 127.0.0.1:8082 | `GET /` 200 within 10 s, SIGQUIT to the master ends it with exit 0, no survivors; the plan's `stop_signal` is `SIGQUIT` |
| `distroless` | A1's distroless check with `--bind proc`, as the image says (`User 65532`), then with `--user root`, then with `LD_LIBRARY_PATH` at an empty `libc.so.6` | `USER_UNSUPPORTED`/125 first; then argv `/usr/bin/python3.11 -c …`, cwd `/home/nonroot`, A1's stdout, exit 0; the empty `libc.so.6` breaks the start (glibc's loader sees the variable) |

The regression half of §11 is the app's Test on Alpine and Ubuntu with an app built from this
branch (new `libproot.so`), against the 91/91 baseline.

### Request 012 (2026-12-14, commit `3be4841`)

Android 17, arm64, the test APK in the app context (`untrusted_app`, `Seccomp: 2`).

| Method | Result |
|--------|--------|
| `busybox`, `environment`, `exposure` | **fail**: every BusyBox program exits 127 `EXECUTABLE_NOT_FOUND` before proot starts (cause below); `environment` and `exposure` never reached the guest |
| `failures` | every typed failure as planned (`CWD_NOT_FOUND`, `EXECUTABLE_NOT_FOUND` ×2, `NOT_EXECUTABLE`, `INTERPRETER_NOT_FOUND`, `WRONG_ARCHITECTURE` 62 vs 183, `LINK_SPELLING`, `ENV_RESERVED` ×2, `USER_UNSUPPORTED`, `CONTAINER_NOT_FOUND`); the method fails at `--user root printf`, a BusyBox program |
| `python` | A1's stdout, 7, nested `sh`, the default command: pass. **fail**: `LD_LIBRARY_PATH` at an empty `libc.so.6` still exits 0 |
| `nginx` | **pass**: through the entrypoint with `dev-basic`, 200, SIGQUIT, exit 0, no survivors |
| `distroless` | **pass**: `USER_UNSUPPORTED` as the image says; with `--user root` A1's stdout, exit 0 |

The app's Test with this commit's app (new `libproot.so`): **91/91 on Alpine and Ubuntu 26.04**,
no regression.

**BusyBox: the resolver did not know install's store layout.** pr-cli's install stores a hard
link in two levels: each name is a symlink to `<rootfs>/.l2s/.l2s.<name>0001`, which is itself a
symlink to the data file `.l2s.<name>0001.0002`. The resolver took the first store entry for the
data and required a regular file, so every hard-linked program was "not found", the first name
included. Its unit test had modelled a one-level store. Fixed in `guest_path::resolve`: store
entries are followed while each target is in this container's store (another spelling is
`LINK_SPELLING`, anything else `NOT_FOUND`), counted against the link limit. A new install test
extracts a tarball with a hard link and resolves both names to the data file; it fails with the
old resolver exactly as the device did. Python, nginx and distroless were unaffected: their
programs are not hard links.

**`LD_LIBRARY_PATH`: open at 012 (answered by 013 below).** The plan keeps it and the guest gets the plan's env (Python printed
`LANG` from the image's `Env`, which only the descriptor carries), and glibc fails with "file too
short" on an empty `libc.so.6` in it (checked on a host with glibc 2.36). So either the variable
does not reach the guest's loader or the loader ignores it (secure mode, `AT_SECURE`). The rerun
records a probe: the variable in `os.environ` and in `/proc/self/environ`, `AT_SECURE` from
`/proc/self/auxv`, and the mapped `libc`; `environment` also passes `LD_LIBRARY_PATH` to
BusyBox's `env`.

### Request 013 (2026-12-14, commit `d78ed49`)

The resolver fix works: `busybox`, `environment`, `failures`, `exposure`, `nginx` and
`distroless` pass (6/7). `environment`: the guest's `env`, directly and under `sh -c`, is exactly
the plan's env (`PATH`, `HOME`, the `--env` entries including `LD_LIBRARY_PATH=/m2-lib`, `PWD`),
with no `PROOT_*`, `APP_*`, `ANDROID_*` or `TMPDIR`: the guest-only environment works on the
device, red in A1 and green here. `exposure`: no marker read under any kind or all of them.

`python` failed only at its `LD_LIBRARY_PATH` check, and the check was wrong: the pinned Python
image is Alpine (musl), whose loader is its C library and never looks up `libc.so.6`. The probe
showed the variable delivered and honoured as far as the environment goes: in `os.environ` and
`/proc/self/environ`, `AT_SECURE` 0, no `libc.so*` mapped (musl's is `ld-musl-aarch64.so.1`).
The check now breaks a library each loader really loads: `libpython3.*.so.1.0` for Python (musl
searches `LD_LIBRARY_PATH` before the run path) and `libc.so.6` for distroless (glibc). The probe
is gone.

### Request 014 (2026-12-14, commit `3bd0f35`): M2 accepted

All seven methods pass on the device (Android 17, arm64, app context), with the binaries of
`d78ed49`. The new loader checks fail where they should: Python (musl) with `Error loading shared
library libpython3.13.so.1.0: Exec format error`, distroless (glibc) with `libc.so.6: file too
short`, both exit 127; with `LD_LIBRARY_PATH` at a missing directory Python exits 0.

§11 against the device:
1. BusyBox, Python, nginx, distroless through `launch`: A1's stdout, exit codes and nginx's
   readiness and SIGQUIT stop; the image's default command and overrides. nginx runs through its
   entrypoint with `dev-basic`; distroless needs `--user root` (its `User` is 65532).
2. A link under the other app-data spelling: `LINK_SPELLING`.
3. Every typed failure the device can produce, with its exit code, nothing started.
4. The guest's environment is exactly the plan's; no `PROOT_*`, `APP_*`, `ANDROID_*`, `TMPDIR`;
   `LD_LIBRARY_PATH` reaches both loaders.
5. No A1 marker readable with no binds, each kind, or all of them.
6. The app's Test, 91/91 on Alpine and Ubuntu 26.04, with the new `libproot.so` (012).

Found on the way: the resolver did not follow install's two-level hard-link store (012, fixed in
`d1801ad`). Open items stay as the design's §12.
