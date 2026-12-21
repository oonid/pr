# Proot Integration Test Suite

Automated regression testing for proot behavior inside Linux distros (Alpine,
Debian, etc.). A cross-compiled guest binary runs inside proot via `pr-cli test <distro>`,
exercising syscall interception, filesystem virtualization, and toolchain support.

Result: **55/55 pass** on Alpine and Ubuntu 26.04 (Android 16, 2026-10); **66/66** on Alpine and Ubuntu 26.04 (Android 17, 2026-11), counting the `readlink-isolated` pass; **68/68** on Alpine and Ubuntu 26.04 (Android 17, 2026-11-08) with the two gcc spawn tests; **69/69** on both with the fakeroot utimensat test (2026-11-08); **73/73** with the exit suite. **81/81** on Alpine and Ubuntu 26.04 (Android 17, 2026-11-21), run from the app's Test, with the syscalls suite (6) and the two new gcc tests. **90/90** on Alpine and Ubuntu 26.04 (Android 17, 2026-11-22), run from the app's Test, with the hardlink suite (9). **91/91** on Alpine and Ubuntu 26.04 (Android 17, 2026-11-29), run from the app's Test, with each container's own `/tmp`. That is 82 tests, 91 runs with the isolated readlink pass; **92/92** on Alpine 3.24 and Ubuntu 26.04.1 (Android 17, 2026-12-20), run from the app's Test, with the fifth exit case (a killed tracer takes its tracees with it). That is 83 tests, 92 runs; **94/94** on Alpine and Ubuntu 26.04.1 (Android 17, 2026-12-21), run from the app's Test, with exit cases 6 and 7 (the run lease). That is 85 tests, 94 runs.

---

## Architecture

- **Guest binary** (`src/proot-integration-test/`): cross-compiled for aarch64-linux-android,
  linked against bionic (Android). Runs inside proot, outputs TAP protocol to stdout,
  diagnostics to stderr. Auto-probes prerequisites and skips unavailable tests.
- **Host runner** (`pr-cli test <distro>` in `src/pr-cli/src/cmd_test.rs`): deploys the
  pre-compiled guest binary (embedded via `include_bytes!`) to the rootfs, invokes proot
  per-suite, captures merged stdout+stderr, parses TAP, presents results.
- **Multi-distro**: works with any installed distro (Alpine, Debian, etc.) — the guest
  binary is statically available in the APK and deployed to `/tmp/pit-<pid>-<hex>` inside the
  container.

### Three-stage pipeline

1. **Install tools** via proot+sh (`apk add` / `apt install`) — only if `rustc` not present
2. **Deploy test binary** from embedded bytes (`include_bytes!`) to `/tmp/pit-<pid>-<hex>` in the
   container (`<rootfs>/tmp`; `<hex>` is the time in nanoseconds), created exclusively, without
   following a symlink, mode 0755, and removed on every path that returns
3. **Run binary per-suite** inside proot, capture TAP output, parse and report results

---

## Project Structure

```
src/proot-integration-test/
  Cargo.toml              libc = "0.2" dependency
  .cargo/config.toml      NDK cross-compilation (aarch64-linux-android)
  src/main.rs             TAP runner: proot-integration-test [suite|all]
  src/distro.rs           Package manager detection + tool installation (8 tests)
  src/clone.rs            process spawning: fork+exec, pipes, nesting, threads (5 tests)
  src/readlink.rs         .l2s. hiding, readlink, realpath tests (9 tests)
  src/gcc.rs              GCC prefix resolution, C compilation, posix_spawn, vfork, system and popen (7 tests)
  src/rust.rs             rustc, cargo build with timing diagnostics (4 tests)
  src/git.rs              git init, git config, cargo new with vcs git (3 tests)
  src/pipe.rs             pipe/pipe2 syscall availability (3 tests)
  src/general.rs          file I/O, symlinks, pipes, signals, env, touch, auxv, execveat, statx (9 tests)
  src/ssh.rs              openssh-client: version, keygen, fingerprint, scp (4 tests)
  src/chroot.rs           fake-root chroot into a directory and a missing one (2 tests)
  src/fakeroot.rs         chown errors, owner of the real user's files, blocked linkat (8 tests)
  src/syscalls.rs         path syscalls proot cannot translate: ENOSYS, path-free ones still work (6 tests)
  src/hardlink.rs         link2symlink store limits: full basename, stale data name, 1000th group, existing name, link counts, symlink copy, exchange (10 tests)
```

The `exit` suite is not in the guest binary: a program inside proot cannot see proot's own exit status,
so pr-cli runs it itself (`run_exit_suite` in `src/pr-cli/src/cmd_test.rs`), starting proot as the
other suites do, with `--kill-on-exit`, and checking the status it exits with.

Test runs the processes from a clean environment, as login does, and reads stderr on its own thread.
The isolated readlink alias stays in `PROOT_TMP_DIR` (the app's cache). The git suite and the rust
suite's vcs test run under a temporary HOME, so the user's `~/.gitconfig` is not touched;
`CARGO_HOME` and `RUSTUP_HOME` stay at the real ones. A Test that is killed mid-run (cancelled in
the app, SIGKILL) can leave `/tmp/pit-<pid>-<hex>` in the container's `/tmp`; the next Test on that
container removes it, once the killed Test's pid is no longer alive. Each container's `/tmp` is
`<rootfs>/tmp`, so it persists with the container and is removed with it.

---

## Test Suites

| Suite | Tests | Probe | Verifies |
|-------|-------|-------|----------|
| distro | 8 | always | Package manager detection, tool installation, os-release |
| clone | 5 | always | Process spawning (fork+exec, piped output, nested spawns, threads, concurrent spawns) |
| readlink | 9 | `/bin/sh` exists | T8.2 Part B: .l2s. symlink hiding via readlink skip; fd links of hard-linked files; `/proc/self/exe` of a program run by a hard link; small readlink buffers; run again isolated as `readlink-isolated` |
| gcc | 7 | `/usr/bin/cc` or `/usr/bin/gcc` | T8.2 Part A: host_exe_before_l2s for /proc/self/exe; the distro libc's `posix_spawn`, `vfork`, `system()` and `popen()` (glibc on Ubuntu, musl on Alpine) |
| rust | 4 | `/usr/bin/rustc` exists | T8.3 si_syscall=-1 suppression, T8.4 SIGSYS handlers |
| git | 3 | `/usr/bin/git` exists | T8.3 si_syscall=-1, T8.4 setuid/setgid handlers |
| pipe | 3 | always | pipe2 availability (disproves blocked-by-seccomp theory) |
| general | 9 | always | Basic proot stability: file I/O, symlinks, pipes, signals, env; touch, auxv views, execveat, stat/statx owner |
| ssh | 4 | `/usr/bin/ssh` exists | openssh-client: version, ed25519 keygen, fingerprint, scp binary |
| chroot | 2 | always | fake_id0 chroot emulation (ptrace and SIGSYS paths) |
| fakeroot | 8 | `geteuid() == 0` | fake_id0 chown and utimensat errors and owner mapping; seccomp `linkat` fallback |
| syscalls | 6 | always | `openat2`, `fchmodat2` and `setxattrat` return ENOSYS (the first two also leave the file unchanged); `epoll_pwait2` above the syscall table still works; `renameat2` with `RENAME_NOREPLACE` never overwrites (EEXIST expected; ENOSYS accepted only as the safe answer); `faccessat2` with `AT_SYMLINK_NOFOLLOW` on a dangling symlink is 0 or ENOSYS, never ENOENT |
| hardlink | 10 | always | link2symlink store in `/.l2s`: a basename with 9999 groups gives `EMLINK` and keeps the source; a stale data name is never overwritten; the 1000th group gets its own data; a link onto an existing name gives `EEXIST` and leaves the source a regular file; a failed `RENAME_NOREPLACE` keeps the count, a rename over a hard link drops one name, and unlinking the last name removes the data; renaming a hard link onto itself keeps the count; hard-linking a symlink copies the symlink and adds nothing to the store; `RENAME_EXCHANGE` keeps the count |
| exit | 7 | always (run by pr-cli) | proot's exit status: a normal exit, a program killed by SIGKILL or SIGTERM, processes left behind; a SIGKILLed proot takes its tracees with it; the run lease stays in proot and is released with it |

### Suite Details

#### distro (8 tests)

1. **detect PM** — checks for apk (Alpine) or apt (Debian)
2. **update repos** — `apk update` or `apt-get update`
3. **install tools** — `apk add vim gcc rust cargo git openssh-client` (idempotent, skips if tools present)
4. **verify vim** — `vim --version | head -1` contains "VIM"
5. **verify gcc** — `cc --version | head -1` non-empty
6. **verify rustc** — `rustc --version` contains "rustc"
7. **verify cargo** — `cargo --version` contains "cargo"
8. **read os-release** — `/etc/os-release` contains NAME= and ID=

#### clone (5 tests)

1. **fork+exec baseline** — `echo ok` via `/bin/sh -c`
2. **stdout piped** — explicit `Stdio::piped()` capture
3. **nested spawn** — 3 levels of `sh -c 'sh -c "sh -c ..."'`
4. **CLONE_THREAD preserved** — `std::thread::spawn()` + exec (validates CLONE_THREAD guard)
5. **concurrent spawn stress** — 10 threads each spawning a process

#### readlink (9 tests)

1. **regular symlink resolves** — Rust `read_link()` on `/tmp` symlink
2. **realpath no .l2s.** — `realpath /usr/bin/cc` has no `.l2s.` path
3. **readlink EINVAL on .l2s.** — readlink on `.l2s.` symlink returns EINVAL
4. **/proc/self/exe no .l2s.** — `std::env::current_exe()` has no `.l2s.`
5. **lstat vs stat consistency** — both return valid results
6. **readlink small buffer** — compiles C program with `cc` that calls `readlink()` with 4-byte buffer
7. **readlink /proc/self/fd of a hard link** — the fd link of a file opened through a second
   hard link names the open file (same inode)
8. **/proc/self/exe of a program run by a hard link** — a copy of the test binary is hard-linked
   (link2symlink stores it as a `.l2s.` chain) and run by the link's name with `--print-exe`; its
   `/proc/self/exe` must be that name, as the kernel reports for a real hard link
9. **readlink of a hard link with a small buffer** — `readlink()` of a hard link made in the guest,
   with buffers of 8, 16, 80 and 120 bytes, returns EINVAL each time instead of part of a host path

`pr-cli test` runs this suite a second time as `readlink-isolated`: proot `--isolated`, with only
Android's system directories bound so the test binary can start, and the rootfs given through a
symlink in the cache directory (`pit-rootfs-<distro>`). proot canonicalizes the rootfs, while
link2symlink stores chains under the symlink's path (`PROOT_L2S_DIR`), so tests 7 to 9 only pass if
proot maps a symlink target that names the rootfs by another path back into the guest. On Android
the app directory has two such paths (`/data/user/0/<package>` and `/data/data/<package>`), and
which one proot sees depends on how it was started; the symlink makes the check independent of
that and of the device.

#### gcc (7 tests)

1. **cc -print-search-dirs** — install path has no `.l2s.`
2. **compile and run C program** — `printf("ok\n")` compiles and runs
3. **/proc/self/exe after exec** — no `.l2s.` in exe path after exec
4. **posix_spawn of a missing program is ENOENT** — a C program built with the distro's `cc`; glibc reports the exec error through memory the vfork child shares with the parent, so it needs `CLONE_VM` and `CLONE_VFORK` kept (with them stripped it returned 0)
5. **vfork and exec return to the parent** — `vfork` + `execvp("true")` and `vfork` + a failed `execv`, under `timeout 20`, so a vfork that never returns fails instead of hanging the suite
6. **system("true") returns 0** — the distro libc's `system` (glibc on Ubuntu, musl on Alpine)
7. **popen reads a child's output** — the distro libc's `popen("echo pit","r")` prints `got=pit` and `pclose` returns 0

#### rust (4 tests)

1. **rustc -vV** — version output (no subprocess needed)
2. **rustc compile .rs** — compile and run a Rust program
3. **cargo build --vcs none** — `cargo new --vcs none` + `cargo build`
4. **cargo build with git** — `cargo new` with default vcs (git) + `cargo build`

Each test uses `run_sh_timed()` which prints timing diagnostics to stderr:
`[rust] rustc compile start: rustc ...`, `[rust] rustc compile done in 0.5s exit=0`

#### git (3 tests)

1. **git init** — creates `.git/` with refs
2. **git config** — `git config --global user.name test`
3. **cargo new with vcs git** — `cargo new` with default git vcs

#### pipe (3 tests)

1. **pipe() baseline** — raw `libc::pipe()` syscall (used by GCC's cc driver)
2. **pipe2(O_CLOEXEC)** — used by rustc for subprocess stdout/stderr capture
3. **pipe2(O_NONBLOCK)** — non-blocking variant

#### general (9 tests)

1. **file I/O roundtrip** — create, write, read, rename, delete in `/tmp`
2. **symlink operations** — create, readlink, remove
3. **pipe between processes** — `echo foo | cat | wc -c` (3-process pipeline)
4. **signal propagation** — SIGINT trap/delivery
5. **environment inheritance** — `$HOME` through proot
6. **touch creates a missing file** — `utimensat()` on a missing file is ENOENT, and `touch`
   creates it
7. **auxv views match the stack** — every `/proc/self/auxv` and `PR_GET_AUXV` record equals
   `getauxval()` (EINVAL from `PR_GET_AUXV` before Linux 6.4 passes)
8. **execveat(AT_FDCWD) runs a program** — a forked child runs `/bin/true` through `execveat`
9. **stat and statx agree on owner** — uid and gid of a new file match between `stat()` and
   `statx()`

#### ssh (4 tests)

Probe: `/usr/bin/ssh` exists (`apk add` on Alpine, the apt second pass in `install_tools()`
on Debian and Ubuntu). Skipped on any distro where openssh-client is absent.

1. **ssh -V (OpenSSH version)** — `ssh -V 2>&1` contains "OpenSSH"
2. **ssh-keygen ed25519 key generation** — `ssh-keygen -t ed25519 -N '' -f /tmp/pit-ssh-ed25519` exits 0
3. **ssh-keygen SHA256 fingerprint** — `ssh-keygen -l -f <pub>` outputs a `SHA256:` line
4. **scp available** — `/usr/bin/scp` exists and `scp 2>&1 || true` prints a usage line containing "scp"

Note: no network is required. All tests are local (key generation + binary invocation only).

#### chroot (2 tests)

Each test calls `chroot()` in a forked child, so the runner keeps its root.

1. **chroot into a directory** — `chroot("/tmp/pit-chroot")` succeeds and the marker
   file inside it is visible at `/`
2. **chroot into a missing directory is ENOENT** — `chroot("/tmp/pit-chroot-missing")`
   fails with `ENOENT`

#### fakeroot (8 tests)

1. **chown of existing targets succeeds** — `chown` of a file and `lchown` of a dangling
   symlink return 0
2. **chown of a hard-linked file succeeds** — `chown` of both names and `lchown` of the
   second (a link2symlink symlink under pr-cli)
3. **chown of a missing target is ENOENT** — a missing path, and `chown` through a dangling
   symlink
4. **fchown of a closed fd is EBADF** — also `fchown(AT_FDCWD)`
5. **file owner follows the effective ids** — after `setegid(1000)` and `seteuid(1000)` in a
   forked child, `stat()` and `statx()` show a file in `/var/tmp` as 1000:1000
6. **a new file in /tmp has the fake owner and group** — the file must show
   `geteuid():getegid()`. `/tmp` is `<rootfs>/tmp` everywhere now, so the app's cache group no
   longer reaches it; the check stays as a guard
7. **utimensat reports errors fake root does not hide** — setting the times of an existing
   file succeeds; invalid flags are EINVAL, a closed fd is EBADF, and a relative path with a
   closed dirfd is EBADF (fake root turns only EPERM, EACCES and a masked ENOENT into success)
8. **blocked linkat keeps the source** — a forked child installs a seccomp filter that traps
   `linkat`; the link fails with `EPERM` or succeeds, and the source stays. Only exercises the
   fallback when proot runs without `--link2symlink` (the VM's no-l2s launcher)

---

#### syscalls (6 tests)

Raw `libc::syscall` calls from the bionic test binary, for the arm64 numbers proot has no translation
for. The test names are the ones in `src/syscalls.rs`.

1. **openat2 is ENOSYS and leaves the file intact** — 20 calls on a 4-byte file, each `ENOSYS`
2. **fchmodat2 is ENOSYS** — the mode is unchanged
3. **setxattrat is ENOSYS** — the enter-stage rule for numbers above 440
4. **a path-free syscall above the table still works** — `epoll_pwait2` (441) returns 0; passes without calling it below SDK 35
5. **renameat2 with RENAME_NOREPLACE never overwrites** — `EEXIST` is the expected result on every supported Android (the filter allows `renameat2`); `ENOSYS` is accepted only as the safe answer if a filter ever traps it; the target keeps its content
6. **faccessat2 with AT_SYMLINK_NOFOLLOW on a dangling symlink** — 0 or `ENOSYS`, never `ENOENT`

---

#### hardlink (10 tests)

The store is `/.l2s` (`PROOT_L2S_DIR`). Each test plants entries named `.l2s.<basename>NNNN` and
`.l2s.<basename>NNNN.CCCC` under `/.l2s`, links a file named `<basename>` from `/tmp/pit-hl-*`, and removes
everything afterwards.

1. **a full basename is EMLINK and keeps the source** — 9999 planted intermediates; `link()` fails with
   `EMLINK`, the source is still a regular file with its content and no second name exists
2. **a stale data name is never overwritten** — `.0002` data without an intermediate is skipped; the
   link succeeds, both names read the new content, the planted file keeps its own
3. **the 1000th group of a basename gets its own data** — groups 0001 to 0999 planted; the link
   succeeds and group 0999's data is untouched
4. **a link onto an existing name keeps the source a regular file** — `link()` onto an existing name
   fails with `EEXIST`; the source is still a regular file with its content, the existing name keeps
   its own, and nothing for the basename is left in `/.l2s`
5. **a failed NOREPLACE rename keeps the link count** — `renameat2(c, b, RENAME_NOREPLACE)` onto a hard
   link fails with `EEXIST`; after `unlink(a)` the name `b` still reads the data
6. **rename over a hard link drops one name** — `rename(c, b)` over a hard link of `a`; `a` still reads
   the data and has `st_nlink == 1`
7. **unlink of the last name removes the data** — after both names are unlinked nothing for the basename
   is left in `/.l2s`
8. **renaming a hard link onto itself keeps the link count** — `rename(b, b)` succeeds; after `unlink(a)`
   the name `b` still reads the data
9. **hard-linking a symlink makes a symlink with the same target** — `link()` of a symlink to `target-pit`
   succeeds; both names read `target-pit` and nothing for the target or basename is in `/.l2s`
10. **RENAME_EXCHANGE keeps the link count** — `renameat2(c, b, RENAME_EXCHANGE)` over a hard link of `a`
    succeeds (skipped on `EINVAL` or `ENOSYS`); `b` reads the other data, `c` the shared data, and after
    `unlink(a)` `c` still reads it

---

#### exit (7 tests, run by pr-cli)

pr-cli starts proot with `/bin/sh -c '<case>'` and checks proot's exit status:

1. **a normal exit keeps its code**: `exit 3` gives 3
2. **a program killed by SIGKILL exits 137**: `kill -9 $$` gives 128 + 9
3. **a program killed by SIGTERM exits 143**: `kill -TERM $$` gives 128 + 15
4. **processes left behind do not change a clean exit**: `sleep 30 & exit 0` gives 0, although
   `--kill-on-exit` SIGKILLs the `sleep`
5. **a killed tracer takes its tracees with it**: proot runs `sleep 30 & exec sleep 31`; pr-cli
   finds both by `TracerPid`, SIGKILLs proot, and expects both gone (or zombies) within 2 s. Before
   `PTRACE_O_EXITKILL` (proot-improvement §38) they kept running under init; pr-cli then kills them
. **the guest does not inherit the lease**: pr-cli locks a scratch directory in the proot cache
   (`pr-lease-<pid>`) shared and starts `sleep 30 & exec sleep 31` with `--lease-fd`; proot's
   `/proc/<pid>/fd` must hold the directory and no tracee's may. Without `--lease-fd`
   (proot-improvement §39) the guest inherits the descriptor.
7. **a killed tracer releases the lease**: in the same run, an exclusive lock on the directory fails
   while proot runs and succeeds within 2 s of SIGKILL to proot.

Before proot took a signal into its exit status (proot-improvement §36), cases 2 and 3 gave 255, or
the code of whatever process had last exited normally.

## CLI Usage

```
pr-cli test <distro>              # Run all suites
pr-cli test <distro> -s <suite>   # Run single suite
pr-cli test <distro> -v           # Verbose (shows rootfs path)
```

Available suites: distro, clone, readlink, readlink-isolated, gcc, rust, git, pipe, general, ssh, chroot, fakeroot, syscalls, hardlink

---

## Android UI

**Test** (BugReport icon) in the ⋮ menu of each installed container row (Play, then ⋮ → Test / Remove).
Runs `pr-cli test <distro>` via `DistroOperations.test` (`PrCliCommand`), output shown in the output sheet
with ANSI escape code stripping. Sets `PROOT_TMP_DIR` + `TMPDIR` to `app.cacheDir`, where proot's
temporary files and SIGSYS log stay: not at a guest's `/tmp`, though a non-isolated session can
still reach them by full path. Cancel stops the run; rotating the screen keeps it.

---

## Bugs Found During Evaluation

### Command::status() unreliable inside proot

`std::process::Command::status()` returns incorrect results when exec'ing distro
binaries (musl) from the bionic test binary inside proot. The workaround: use
`Command::output()` (which pipes stdout/stderr) or `Path::exists()` instead.

Affected code (all fixed):
- `distro.rs` `tool_exists()` — changed to `run_sh().is_ok()`
- `gcc.rs` `probe()` — changed to `Path::exists()`
- `rust.rs` `probe()` — changed to `Path::exists()`

### /tmp fallback not writable from run-as

`PROOT_TMP_DIR` / `TMPDIR` not set in `adb shell run-as` context. The fallback was
`/tmp` which isn't writable on Android. Fixed in `shared.rs` and `cmd_test.rs` to use
`{prefix}/tmp` as fallback. That is proot's temporary directory only; a guest's `/tmp` is `<rootfs>/tmp`.

### readlink error reporting

`test_readlink_small_buffer` compiled with `cc ... 2>&1` (stderr→stdout) but reported
`compile.stderr` (always empty). Fixed to `compile.stdout`.

---

## Build & Deploy

```bash
# 1. Build test binary
cd src/proot-integration-test && cargo build --target aarch64-linux-android --release

# 2. Build pr-cli (embeds test binary via include_bytes!)
cd src/pr-cli && cargo build --target aarch64-linux-android --release

# 3. Copy to jniLibs (always verify with md5sum)
cp -f src/pr-cli/target/aarch64-linux-android/release/pr-cli \
      android/proot-engine/src/main/jniLibs/arm64-v8a/libpr-cli.so
md5sum src/pr-cli/target/aarch64-linux-android/release/pr-cli \
       android/proot-engine/src/main/jniLibs/arm64-v8a/libpr-cli.so

# 4. Build & install APK
cd android && ./gradlew assembleDebug
adb install -r android/app/build/outputs/apk/debug/app-debug.apk
```

**IMPORTANT:** pr-cli must be rebuilt after any change to the test binary (embedded at
build time). Always verify the copy with `md5sum` — Gradle caches jniLibs.
