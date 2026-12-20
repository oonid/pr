# Design Spec: M2, structured foreground launch

**Date:** 2026-12-13
**Branch:** `design/m2`, from `explore/container-engine` at `231180a` (contains `main` up to `1493b8b`)
**Inputs:** [exploration report](../container-engine-exploration.md) §8.3, §8.4, §9.3, §10.1, §10.2,
§10.4 and §13; [A1 plan and outcome](../plans/container-engine-a1.md); [M0 results](../plans/container-engine-m0.md).

## 1. Goal

Start an installed OCI container's program **directly**: from its image config (`Entrypoint`,
`Cmd`, `Env`, `WorkingDir`, `User`) plus caller overrides, with no shell, minimal binds, a guest
environment that holds only guest values, and a typed error for every case the launch cannot
honour. Foreground only: the caller's process becomes the tracer and the guest's exit status is
the caller's.

This is the roadmap's M2 (§13): "validate config, basic minimal binds, guest env separation and
direct argv/cwd execution; support only proven features and typed failures". Its evidence gate is
the A experiments: the launch and exposure checks A1 ran through a test harness, repeated through
the real command.

### In scope

1. The rest of M1 that a default launch needs: keep the image config at install (§3).
2. `pr-cli launch`: build a launch plan, validate it, start proot (§4–§9).
3. A proot option that gives the first tracee its own environment (§7).
4. Device acceptance: the A1 fixtures again, through `pr-cli launch` (§11).

### Out of scope (later milestones)

| Item | Where |
|------|-------|
| Supervision, background start, stop signal and grace, exec into a running main, recovery | M3 |
| Embedding with hr or rs, an app UI for launch | M4 |
| Application-profile materialization: install without the distribution preparation (no `/etc` rewrite), images without `/etc` (scratch) | after M2; §12 |
| Capability tracking in fake root (setpriv-style privilege drops) | research, §12 |
| Working SysV shared memory (PostgreSQL) | research, §12 |
| Ports, volumes, named users | M7, or earlier when a workload needs them |

`login` and the distribution profile do not change. A container can still be logged into after
M2; launch is a second way to start it.

## 2. What A1 settled

- A direct launch with explicit argv, cwd and env behaves like `login --isolated` for BusyBox,
  Python and nginx, each with **no binds**. Scratch (static) and distroless (dynamic glibc) start
  with no shell.
- Binds are per workload: `/proc` for programs that read it (Redis, `gosu`, distroless's check),
  the whole `/dev` for `/dev/fd` users (PostgreSQL), nothing else needed.
- The `l2s` bind is unnecessary once link targets use the path proot resolves the rootfs to;
  `main` now writes them that way (#78, PR #81).
- proot's own variables (`PROOT_NO_SECCOMP`, `PROOT_LOADER`, `PROOT_TMP_DIR`, `PROOT_L2S_DIR`)
  reach the guest today, because the first tracee inherits the tracer's environment
  (`launch_process` in `src/proot/src/tracee/event.c` calls `execvp` with `environ`).
- A failing start often gives only `fatal error: see 'proot --help'`. M2 should catch the known
  causes before proot starts.

## 3. Keeping the image config (rest of M1)

Today `install.rs` parses only `os`, `architecture` and `variant` from the config blob, after
checking its digest. M2 needs the launch defaults.

**Proposal.** Write the verified config bytes, unchanged, to `containers/<alias>/config.json`
during an OCI install, before `manifest.json` (the install record), and record its digest as
`provenance.config_digest`; the file's size is its own, and launch needs no media type.
Launch parses the file each time; no parsed copy is stored.

- The bytes are the ones whose digest was checked, so the defaults are as verified as the
  layers. Keeping raw bytes avoids settling a defaults schema before more pilot data (§13's
  M1 note): only the provenance block grows, by one optional field, so schema version 1 stays
  compatible and old readers ignore it.
- `inspect-install --json` reports `config_digest` when present.
- Containers installed before this change have no `config.json`. Launch then needs an explicit
  command (`--entrypoint` or args) and says so (`IMAGE_CONFIG_UNAVAILABLE`, §6). Reinstalling
  adds the file. No migration fetches it again.
- Bound: the 1 MiB cap the installer already applies to config blobs.

Parsed fields, all optional, from `config` in the OCI image config:
`Entrypoint`, `Cmd`, `Env`, `WorkingDir`, `User`, plus `StopSignal` and `ExposedPorts`, which
M2 only reports in the plan (M3 and M7 use them). Unknown fields are ignored.

## 4. `pr-cli launch`

```text
pr-cli launch <alias>
    [--entrypoint <path>]          replaces Entrypoint (and drops Cmd unless args follow)
    [--env KEY=VALUE]...           per-run override; KEY= sets empty
    [--unset-env KEY]...           removes a key after the image Env
    [--cwd <guest path>]           replaces WorkingDir
    [--bind <kind>]...             named bind kinds, §8
    [--sysvipc]                    proot's SysV IPC emulation, one tracer tree
    [--user root]                  run as fake root when the image names another user, §9
    [--plan]                       print the validated plan as JSON and exit 0; start nothing
    [-- <args>...]                 replace Cmd
```

`launch` is the internal primitive §9.3 names; `start`, `run` and managed `exec` stay reserved
for the supervised engine (M3). It is documented in `docs/` but hidden from `--help` until M3
decides the public names.

Like `login`, launch replaces pr-cli with proot (`exec`), so the caller's child is the tracer and
its exit status is the guest's. Errors found **before** proot starts exit with:

| Exit | Meaning |
|------|---------|
| 125 | launch error: container, config, env, cwd, user or bind |
| 126 | the program or its interpreter exists but cannot be executed |
| 127 | the program or its interpreter is not found |

These follow the convention `docker run` and POSIX shells use. A guest can also exit with 125–127,
so callers that must tell them apart use `--plan` first, or read the error line: every pre-start
failure prints one line `pr-cli: launch: <CODE>: <message>` on stderr, and with `--json` a JSON
object `{"schema":1,"error":{"code":…,"message":…}}` like `inspect-install`.

## 5. The launch plan

```rust
struct LaunchPlan {
    alias: String,
    rootfs: PathBuf,            // canonical, from get_oci_container_rootfs_dir
    argv: Vec<String>,          // argv[0] is an absolute guest path after resolution
    cwd: String,                // absolute guest path, checked to exist
    env: Vec<(String, String)>, // guest only, ordered, unique keys
    binds: Vec<BindKind>,
    sysvipc: bool,
    user: GuestUser,            // FakeRoot only in M2
    stop_signal: Option<String>,// reported, not applied in M2
    exposed_ports: Vec<String>, // reported, not applied in M2
}
```

Built in this order, each step a pure function with its own tests:

1. **Container.** `inspect-install`'s state must be `ready`; `busy`, `interrupted` and `absent`
   map to `CONTAINER_NOT_READY` / `CONTAINER_NOT_FOUND`. Legacy plugin installs are rejected
   (`NOT_AN_OCI_CONTAINER`): they have no image config.
2. **Config.** Parse `config.json` (§3). A malformed file or a wrong type is `CONFIG_INVALID`.
3. **argv.** `Entrypoint + Cmd`; args after `--` replace `Cmd`; `--entrypoint` replaces
   `Entrypoint` and, without args, drops `Cmd` (as `docker run --entrypoint` does). Empty
   result: `NO_COMMAND`. Values are literal; nothing is passed through a shell unless the image
   or caller names a shell as the program.
4. **env.** Precedence, low to high, by key, last wins (§10.1): guest defaults (below) < image
   `Env` < `--env`; then `--unset-env` removes. Each entry splits at the first `=`; keys must
   be nonempty with no `=` or NUL; values have no NUL; total size is bounded (128 KiB, below
   Linux's per-string and total limits). A key starting `PROOT_`, `LD_` outside the allowed
   list below, or one of the app's own (`APP_PREFIX`,
   `APP_DNS_SERVERS`) is `ENV_RESERVED`. Guest defaults: `PATH` =
   `/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin` when the image sets none,
   `HOME` from the user's passwd entry in the rootfs, else `/`, `TERM` only when stdin is a
   terminal. `PWD` is set from the validated cwd and cannot be overridden.
   `LD_LIBRARY_PATH` is allowed (A1's dynamic fixtures are the test); `LD_PRELOAD` and
   `LD_AUDIT` are rejected until §7's checks cover them.
5. **cwd.** `--cwd`, else `WorkingDir`, else `/`. Resolved inside the rootfs (§6); a missing or
   non-directory cwd is `CWD_NOT_FOUND`. This replaces proot's silent fallback to `/`.
6. **Program.** Resolve argv[0] (§6): absolute paths inside the rootfs; a bare name through the
   effective guest `PATH` (absolute entries only), or from the cwd for a relative path with a
   `/`. proot gets the resolved absolute guest path in place of argv[0], so its `which`, which
   searches the **host** `PATH`, is never used. proot has no separate argv[0], so the program
   sees that path as argv[0]; the plan keeps `argv` as composed.
7. **User.** §9.
8. **Binds.** §8.

`--plan` prints the plan (with `env` keys and values; the caller supplied or the image declared
them) and the bind rows and proot argv it would use.

## 6. Resolving paths inside the rootfs

A small resolver in pr-cli walks a guest path component by component from the rootfs, following
symlinks the way the guest would: an absolute target restarts at the rootfs, `..` stops at the
rootfs, a loop or more than 40 links is `PATH_LOOP`. It never opens or follows anything outside
the rootfs.

One exception: an **L2S link** is a symlink whose target is a host path under
`<rootfs>/.l2s/`. The resolver treats it as the file it points to. If the target names this
container's `.l2s` under another spelling of the app directory (`/data/user/0/…` against a
canonical `/data/data/…` rootfs, or the reverse), the launch fails with `LINK_SPELLING` and says
to reinstall the container, instead of proot's bare fatal error (#78, containers installed
before PR #81).

For the program it then checks:

- a regular file with an execute bit, else `NOT_EXECUTABLE` (exit 126);
- an ELF: its `PT_INTERP`, if any, resolved the same way, else `INTERPRETER_NOT_FOUND` (127); an
  ELF for another machine is `WRONG_ARCHITECTURE` (126);
- a `#!` script: its interpreter resolved the same way (one level; proot handles the rest).

These checks are advisory: they catch the causes A1 met before proot starts. proot still does
the real resolution, so a file that changes between the check and the start is proot's to
report.

## 7. Separating the guest environment (proot change)

Today the first tracee inherits proot's environment, so pr-cli has to give proot the guest's
variables mixed with its own, and the guest sees `PROOT_*`.

**Proposal.** A new proot option, `--guest-env-fd=<n>`: proot reads NUL-separated `KEY=VALUE`
entries from file descriptor `n` (bounded, closed after reading) while it parses options, before
it starts the tracee; the child in `launch_process` then calls `execve` with that list instead
of `environ`. proot's own process keeps its environment and reads `PROOT_*` from it as now.
pr-cli writes the plan's env to a pipe and passes its read end. Without the option nothing
changes, so `login` keeps its current behaviour.

Why an FD and not a file or arguments: nothing is left on disk, no guest value appears in proot's
argv (`/proc/<pid>/cmdline` is readable by every process of the app), and there is no size limit
from argv.

Why this is enough: proot reads `PROOT_LOADER`, `PROOT_TMP_DIR`, `PROOT_L2S_DIR` and the others
in the tracer (`getenv` in the tracer process). The tracee's own `execve` is translated into an
`execve` of the static loader, which takes the program from proot through its stack, not from
the environment. **NEEDS TEST** on the device:

- the guest sees no `PROOT_*` and none of the app's variables, and sees the plan's env exactly;
- later execs inside the guest (a shell running a program, Python's `subprocess`) still work;
- `LD_LIBRARY_PATH` reaches a dynamic guest program and changes its library lookup, and the
  loader and proot are not affected by it;
- with the option absent, `login` behaves as before (the existing on-device Test run, 91/91).

If a later exec turns out to need a `PROOT_*` variable in the tracee, the fallback is the same
option with an allowlist kept by proot, recorded with the failing case.

**DECISION** (proposed): add `--guest-env-fd` to `src/proot`. Alternative: have the child remove
`PROOT_*` from `environ` before `execvp`. That is smaller but still mixes pr-cli's process
environment into the guest and lets the program lookup use the host `PATH`; it does not meet
§10.1.

The change is C in `src/proot`, so the branch commits the rebuilt `libproot.so` from CI's
artifact, as PR #81 did for `libpr-cli.so`.

## 8. Binds

Launch starts with **no binds**: proot's `--rootfs`, `--cwd`, `--change-id=0:0`,
`--kernel-release`, `--link2symlink`, `--kill-on-exit` and `-L`, then the program. No app data,
cache, prefix, `/system`, `/sdcard` or host `/tmp` is reachable by an ordinary path. Each
`--bind` adds a named kind, the ones A1 measured:

| Kind | proot binds | A1 evidence |
|------|-------------|-------------|
| `dev-basic` | `/dev/null`, `/dev/zero`, `/dev/urandom`, `/dev/urandom:/dev/random` | exposure runs |
| `dev` | `/dev` (whole) | PostgreSQL's `/dev/fd/63` |
| `proc` | `/proc`, `/proc/self/fd:/dev/fd` | Redis, `gosu`, distroless check |
| `shm` | `<rootfs>/tmp:/dev/shm` (created if missing) | PostgreSQL attempt |
| `sys` | `/sys` | exposure runs |

No free-form host path in M2: the kinds are the only sources, all fixed host paths or inside the
rootfs. A container's usual kinds are the caller's business until M3 stores per-container launch
settings. An interactive run (stdin a terminal) adds nothing: the PTY is the caller's FD, as in
A1.

## 9. User

M2 runs every program as proot's fake root (`--change-id=0:0`), as login does.

- `User` empty, `0`, `0:0`, `root` or `root:root`: fake root.
- Anything else: `USER_UNSUPPORTED` (125), naming the user, unless `--user root` is given; the
  plan then records that the image's user was replaced.

Running as a numeric non-root user through `--change-id=<uid>:<gid>` is possible in proot but
unmeasured: images that start as root and drop privileges fail today (A1, setpriv), and images
that start as a fixed user may expect files owned by it. **NEEDS TEST** before M2 promises it;
listed in §12.

## 10. Testing (repository policy)

- Rust, red first: unit tests for config parsing, argv and env precedence, env validation and
  reserved keys, cwd and program resolution (symlinks, `..`, loops, L2S links with both
  spellings, ELF interpreter, shebang, wrong machine), user mapping, bind rows, proot argv, exit
  codes and the JSON error. Rootfs fixtures are temp directories, as in `shared.rs`.
- `cargo-mutants` on the new files and on the config-keeping change in `install.rs`; survivors
  killed or listed in the PR. This box has no `cargo-mutants`; the run goes through CI or the
  laptop, as the PR says.
- Install: a test that an OCI install writes `config.json` byte-identical to the verified blob
  and records the descriptor, and that `inspect-install` reads records with and without it.
- proot: the C change is checked by device runs (§11), red first: the guest-env probe fails on
  the current `libproot.so` (it sees `PROOT_*`).
- CI as today: fmt, clippy (host and Android), tests, the jniLibs comparison.

## 11. Device acceptance (request after the code lands)

An instrumented test in `:proot-engine`'s `androidTest`, reusing the A1 harness (`A1Harness`,
fixtures pinned by digest), runs `pr-cli launch` from the app context instead of
`DirectLaunch.kt`:

1. BusyBox, Python, nginx, distroless: same stdout, exit code and readiness as A1's direct runs,
   with the same bind kinds; default command from the image config, then with overrides.
2. A program installed under the old spelling: `LINK_SPELLING`, not a bare fatal error.
3. Each typed failure that can happen on the device: missing cwd, missing program, missing
   interpreter, non-root `User`, reserved env.
4. Environment: the guest's `/proc/self/environ` holds exactly the plan's env; no `PROOT_*`.
5. Exposure: the A1 marker files stay unreadable with no binds and each kind.
6. Regression: the app's Test on Alpine and Ubuntu, 91/91, with the new `libproot.so`.

## 12. Open items after M2

- **Application-profile materialization** (§8.3): install without rewriting `/etc`, accept images
  without `/etc`, keep `resolv.conf` and `hosts` as the image has them, with a per-run resolver
  file where DNS is needed. Until then launch uses containers prepared as today, and refreshes
  `resolv.conf` the way `login` does.
- **Capability tracking in fake root**: `setpriv` sets `PR_SET_KEEPCAPS`, then the UID, then the
  GID, and fake_id0 refuses `setresgid` once the fake euid is not 0. NEEDS RESEARCH.
- **SysV shared memory**: `shmget` gives ENOSYS, ENOSPC with `--sysvipc`. NEEDS RESEARCH.
- **Numeric users** (§9) and **ports** (`ExposedPorts` is reported only).

## 13. Decisions to confirm

| # | Decision | Proposed | Alternative |
|---|----------|----------|-------------|
| D1 | Where the image defaults come from | Keep the verified config bytes at install; parse at launch (§3) | Parse into a defaults schema now |
| D2 | Guest environment | proot `--guest-env-fd` (§7) | Strip `PROOT_*` in proot's child |
| D3 | Program lookup | pr-cli resolves inside the rootfs with the guest `PATH` (§6) | Absolute argv[0] only |
| D4 | Non-root `User` | Typed failure, `--user root` to override (§9) | Try `--change-id=<uid>:<gid>` now |
| D5 | Name and visibility | `pr-cli launch`, hidden from `--help` until M3 | A public name now |

## 14. Order of work

One branch per step from `explore/container-engine`, each with its PR back into it:

1. `m2/config`: keep the config at install, `inspect-install` reports it (§3).
2. `m2/plan`: the plan, validation, resolver and `launch --plan` (§4–§6, §8, §9); nothing
   started yet.
3. `m2/guest-env`: proot `--guest-env-fd` and launch starting proot (§7), with rebuilt
   binaries.
4. `m2/device`: the instrumented acceptance test and the device request (§11); results recorded
   in a plan, `docs/plans/container-engine-m2.md`, and the Progress row.
