# AGENTS.md

Guide for AI coding agents working on this project.

## Project Overview

**pr** — Android app that runs Linux distributions via proot (ptrace-based root).
- Android package: `id.or.oo.pr`
- proot version: `5.4.0-pr`, fake kernel: `6.17.0-pr`
- Languages: C (proot), Rust (pr-cli, test binary), Kotlin (Android app)

## Privacy Policy

**NEVER include personal device information in code, comments, commits, or docs.**

Specifically:
- **NO device model numbers** — mask partial: `SM-XXXXX` is OK, full model is not
- **NO marketing names** — mask partial: `Galaxy X` is OK, full product name is not
- **NO device serial numbers** — mask like `ABCD12XXXX` is OK, real serial is not
- **NO adb serials** in commands, scripts, or documentation — use bare `adb`

**OK to include:**
- Manufacturer: Samsung
- Architecture: aarch64, arm64-v8a
- OS version: Android 16 (SDK 36)
- SELinux context: untrusted_app, runas_app

When writing adb commands in docs/scripts, use bare `adb` without `-s <serial>`.

## Directory Structure

```
src/proot/                  # Patched proot C source (working copy, NOT vendor/)
src/pr-cli/                 # Rust CLI (replaces proot-distro.sh)
src/proot-integration-test/ # Guest-side test binary (runs inside proot, TAP output)
android/                    # Android APK (Kotlin + Compose + JNI)
scripts/                    # Host-side build script (build.sh)
vendor/                     # Git submodules — READ ONLY, never modify
docs/                       # Architecture and feature documentation
build/                      # Build artifacts (gitignored)
```

## Build Process

### 1. Build proot (C, NDK cross-compilation)

```bash
scripts/build.sh --arch=arm64
# Output: build/out/arm64/proot, build/out/arm64/loader
# Copy to android/proot-engine/src/main/jniLibs/arm64-v8a/libproot.so
# Copy to android/proot-engine/src/main/jniLibs/arm64-v8a/libproot-loader.so
```

### 2. Build the test binary and pr-cli (Rust, NDK cross-compilation)

```bash
scripts/build-pr-cli.sh
# Builds src/proot-integration-test, then src/pr-cli, which embeds it (include_bytes!),
# with --remap-path-prefix for $CARGO_HOME and the Rust sysroot so no build-machine path
# ends up in the binary; copies pr-cli to jniLibs/arm64-v8a/libpr-cli.so, checks the copy
# matches and fails if a build-machine path is left or a LOAD segment is aligned below 16 KiB. Output about 3.5 MB.
# Links with build/ndk/android-ndk-r27c (relative path in .cargo/config.toml): run step 1 first.
```

Cargo's `trim-paths` would do the same but is not stable in Rust 1.97. A plain
`cargo build` in `src/pr-cli/` or `src/proot-integration-test/` still works (run it from that
directory for `.cargo/config.toml`), but leaves `$CARGO_HOME` paths in the binary.

### 3. Build APK

```bash
cd android && ./gradlew assembleDebug
# Output: android/app/build/outputs/apk/debug/app-debug.apk
```

### 4. Install on device

```bash
adb install -r android/app/build/outputs/apk/debug/app-debug.apk
# User must force-close and reopen app after install
```

### Full rebuild sequence (after changing test binary)

```bash
# 1-3. Build the test binary and pr-cli, copy to jniLibs and check the copy
scripts/build-pr-cli.sh
# 4. Build APK
cd android && rm -rf proot-engine/build app/build && ./gradlew assembleDebug
# 5. Install
adb install -r android/app/build/outputs/apk/debug/app-debug.apk
```

**IMPORTANT:** The binaries live in `android/proot-engine/src/main/jniLibs`. Gradle copies them under `android/proot-engine/build` (merged and library jni) and `android/app/build` (merged and stripped native libs); remove both before building the APK after replacing a binary (`build-pr-cli.sh` already checks its copy).

## Testing

CI runs `cargo fmt --check`, `cargo clippy -- -D warnings` (pr-cli and the test binary, host and Android target) and `cargo test` (pr-cli), all with `--locked`, then `:app:testDebugUnitTest`, `:session-core:testDebugUnitTest`, `:proot-engine:testDebugUnitTest`, `:proot-engine:assembleDebugAndroidTest` and `:app:assembleRelease` (unsigned), on pushes to `main` and on pull requests, with NDK r27c and Rust 1.97.1. CI also rebuilds proot and pr-cli and compares the built binaries in `android/proot-engine/src/main/jniLibs` with the committed ones; it fails when they differ. A change to proot or pr-cli source must therefore be committed together with binaries rebuilt by `scripts/build.sh` and `scripts/build-pr-cli.sh` from the pinned inputs (`rust-toolchain.toml`, NDK r27c, `--locked`). Keep pr-cli and the test binary free of clippy warnings; raise the pinned Rust version on purpose, fixing any new lints in the same change.

### Android unit tests (JVM)

```bash
cd android && ./gradlew :session-core:testDebugUnitTest :app:testDebugUnitTest :proot-engine:testDebugUnitTest
# session-core, 350 tests: sessions, tasks, command sessions, terminal binds, Java constructors, End's /proc scan, PrCliCommand, ProcessRunner, bootstrap links, runtime records and reconciliation, the container supervisor and its exec, its launch plan, log and spawner
# app, 77 tests: DistroOperations, InstalledContainers, NotificationAccess, RemovePrompt, TerminalKeys, TerminalStart
# proot-engine, 9 tests: ProotLauncherTest (7), NetworkDnsTest (2)
```

### PTY contract tests (instrumented)

```bash
cd android && ./gradlew :proot-engine:connectedDebugAndroidTest
# proot-engine, 23 instrumented tests (9 JVM tests run in CI)
```

- `PtyNativeContractTest.closingASessionSendsNothingToTheProgram` is skipped where `stty raw` is denied (for example the API 30 emulator). AGP's report lists that assumption skip as a failure ("AssumptionViolatedException: stty raw is denied here"); read it as a skip.
- This runs on every connected device; set `ANDROID_SERIAL` to pick one.
- On an x86_64 host, run the tests on an x86_64 emulator image with `-PprTestAbis=x86_64`. It builds the PTY library for x86_64 too; without the property the AAR and APK stay arm64-only, so never pass `-PprTestAbis` to a release or AAR build (the app's own arm64 filter keeps x86_64 out of the APK, but the AAR would carry it). arm64 system images do not run on x86_64 hosts. Android 11 (API 30) is the oldest release checked.
- The emulator needs an x86_64 system image (the `aosp_atd` image for API 30 is enough) and KVM on the host. Create it with `avdmanager` and boot it with `emulator -no-window`.
- Processes started with `adb run-as` have no app seccomp filter, so behaviour that depends on the filter (SIGSYS handlers, `close_range` before Android 13) must be checked from inside the app or an instrumented test. Under `run-as`, the spelling of `PROOT_TMP_DIR` (`/data/data/<pkg>/cache` or `/data/user/0/<pkg>/cache`) no longer matters for hard links in `/tmp`: each container's `/tmp` is in its rootfs, on the same mount as `.l2s`.
- Over wireless debugging (adb serial `host:port`), Gradle reports "There were failing tests" and exits 1 even when every test passes (AGP 9.4.1 looks the device up by its raw serial). Read `proot-engine/build/reports/androidTests/connected/debug/index.html`.

### Host-side (pr-cli unit/integration)

pr-cli embeds the guest test binary (`include_bytes!` in `cmd_test.rs`), so build it before `cargo test`:

```bash
(cd src/proot-integration-test && cargo build --target aarch64-linux-android --release)
(cd src/pr-cli && cargo test)
# 582 tests: 536 library unit + 18 binary (16 main.rs + 2 enosys_test) + 28 integration (14 plugin parsers, 9 inspect-install, 5 launch)
```

### On-device integration tests

Run from the app UI via Test in the ⋮ menu of an installed distro row, or:

```bash
adb shell run-as id.or.oo.pr files/usr/bin/pr-cli test alpine
adb shell run-as id.or.oo.pr files/usr/bin/pr-cli test debian
```

**Test suites:** distro (8), clone (5), readlink (9, run again isolated), gcc (7), rust (4), git (3), pipe (3), general (9), ssh (4), chroot (2), fakeroot (8), syscalls (6), hardlink (10), exit (7, run by pr-cli itself); 85 tests, 94 runs with the isolated readlink pass

**Results:** 55/55 pass on Alpine and Ubuntu 26.04 (Android 16, 2026-10), including rust (rustc compile + cargo build); 66/66 on Alpine and Ubuntu 26.04 (Android 17, 2026-11), counting the readlink-isolated pass. 68/68 on Alpine and Ubuntu 26.04 (Android 17, 2026-11-08) with the two gcc spawn tests; 69/69 with the fakeroot utimensat test; 73/73 with the exit suite. 81/81 on Alpine and Ubuntu 26.04 (Android 17, 2026-11-21), run from the app's Test, with the syscalls suite (6) and the two new gcc tests. 90/90 on Alpine and Ubuntu 26.04 (Android 17, 2026-11-22), run from the app's Test, with the hardlink suite (9). **91/91** on Alpine and Ubuntu 26.04 (Android 17, 2026-11-29), run from the app's Test, with each container's own `/tmp`; git `user.name` set before Test reads the same after it, and no `/tmp/pit-*` is left. **92/92** on Alpine 3.24 and Ubuntu 26.04.1 (Android 17, 2026-12-20), run from the app's Test, with the exit suite's fifth case: a SIGKILLed proot takes its tracees with it (`PTRACE_O_EXITKILL`). **94/94** on Alpine and Ubuntu 26.04.1 (Android 17, 2026-12-21), run from the app's Test, with the exit suite's run-lease cases: the guest does not inherit the lease, and a killed tracer releases it.

### Known test failures (Alpine-specific)

- **rust suite on Alpine**: Previously 1/4 pass — rustc compile and cargo build failed with "linker `cc` not found". **Root cause:** hardcoded package name in bind mounts (see `docs/proot-improvement.md` §29). The bind mount pointed at `/data/data/id.or.oo.pr` regardless of the actual app package, which broke `.l2s` symlink resolution. Fixed by deriving `app_dir` dynamically from `APP_PREFIX` in `shared.rs`.

## Code Conventions

### Working directory requirements

- `src/pr-cli/` — must be cwd for cargo build (`.cargo/config.toml`)
- `src/proot-integration-test/` — must be cwd for cargo build
- `android/` — must be cwd for gradlew

### Vendor directories are READ ONLY

All modifications go in `src/proot/` (working copy), never in `vendor/`.

### Native library disguise

All native binaries (proot, loader, pr-cli) are named `lib*.so` in jniLibs/ so Android extracts them to nativeLibraryDir where SELinux allows execve. They are standalone ELF executables, not shared libraries.

### Environment variable contract

pr-cli reads these (`env::var` in `src/pr-cli/src`):

- `APP_PREFIX` — app files directory (default `/data/data/id.or.oo.pr/files/usr`)
- `APP_DNS_SERVERS` — DNS servers for the guest's resolver
- `PROOT_DISTRO_KERNEL_RELEASE` — kernel release string passed to proot
- `PROOT_TMP_DIR` — proot's temporary directory, then `TMPDIR`
- `DISTRO_ARCH` — architecture override for installs
- `TERM`, `COLORTERM` — terminal type passed to the guest
- `ANDROID_ART_ROOT`, `ANDROID_DATA`, `ANDROID_I18N_ROOT`, `ANDROID_ROOT`, `ANDROID_RUNTIME_ROOT`, `ANDROID_TZDATA_ROOT`, `BOOTCLASSPATH`, `DEX2OATBOOTCLASSPATH`, `EXTERNAL_STORAGE` — copied into the guest when set

pr-cli sets `PROOT_NO_SECCOMP=1` and `PROOT_LOADER` (`libproot-loader.so` in the native library directory) for the proot it starts; it does not read them.

### Shell commands inside proot

The test binary is bionic (Android). It cannot directly exec dynamic distro (musl/glibc) binaries inside proot — gets ENOSYS. **ALL commands that exec distro binaries must go through `/bin/sh -c`:**

```rust
// BROKEN — ENOSYS:
Command::new("apk").args(["update"]).output()

// CORRECT:
Command::new("/bin/sh").args(["-c", "apk update 2>&1"]).output()
```

### Proot caveats

**`touch` on older proot builds:** before the utimensat ENOENT fix, `touch /new/file` exited 0 without creating the file. Current builds create it; scripts that must also run on older builds can keep `echo > /path/to/file`. See `docs/important-notes.md` § pr-cli Caveats.

**Commands after `pr-cli login <distro> --`:** one argument runs as a shell command (`/bin/sh -l -c "<arg>"`), so `-- "apk update && apk add rust"` works and is what hr and rs pass. Two or more arguments are a program and its arguments: each is single-quoted, so `-- touch "a b"` makes one file and `$`, `;` or quotes inside an argument stay literal. The guest gets a clean environment: the login variables and `/etc/environment`, plus proot's own `PROOT_*` settings, nothing else from the app. See `docs/important-notes.md` § pr-cli Caveats.

**OCI container path vs legacy plugin path:** OCI installs land in `var/lib/pr/containers/<alias>/rootfs/`. Legacy plugin installs land in `var/lib/pr/installed-rootfs/<distro>/`. See `docs/android-apk-architecture.md` § OCI Container Paths.

### Commit style

Format: `feat|fix|chore|docs|test: <description>`
Examples: `fix: fake root and kernel-release for Debian`

Commit message policy:
- Do not add `Co-authored-by` trailers.
- Keep subject/body informative, with wrapped body lines (target <= 72 cols).
- Avoid migration-marketing phrasing; describe technical changes directly.

### Mutation testing policy

This applies to behaviour changes in code, not to docs, CI or chore commits.

- Write the test first and see it fail (red) before the code that makes it pass.
- Then run a mutation check on the changed code: `cargo-mutants` scoped to the changed pr-cli files; for Kotlin, a manual mutation check (change an operator or condition and see a test fail), since pitest is not configured.
- Every surviving mutant is either killed by a new test or noted in the PR with the reason it stays.
- C code in proot and Android-only Rust are checked by red-first tests and device runs, not by mutation tools.

### Code style

- No comments unless explicitly requested
- Follow existing patterns in each file
- Use `cfg(target_os = "android")` to gate Android-specific code for host testability

## Critical Constraints

1. **targetSdk is 35** — Play Store minimum. Works via PROOT_LOADER mechanism (the loader binary in nativeLibraryDir).
2. **W^X / SELinux** — Only nativeLibraryDir allows execve. Files in app data cannot be exec'd. The PROOT_LOADER mechanism works around this.
3. **Zygote seccomp** traps syscalls with SIGSYS. The handlers stay for syscalls the filter blocks and proot can answer correctly; a handler that would rewrite a call it cannot carry over answers ENOSYS instead. See `docs/important-notes.md` for the list.
4. **No host shell or host tools** — `PrBootstrap` prepares `files/usr` with Kotlin file APIs, and pr-cli does its file work in Rust. The APK ships no busybox; don't add a `/system/bin/sh` script or a host-tool call.
5. **ARM64 x0 clobber bug** — register x0 may be clobbered by kernel before proot reads it at SIGSYS time. Handlers read their arguments from the ORIGINAL registers (`SYSARG_1` in chdir, fchdir and getcwd; the flags in renameat2 and faccessat2); the `rseq`/`default:` case reads the syscall number from CURRENT.
6. **TLS alignment** — proot needs 64-byte PT_TLS alignment for Bionic. `scripts/build.sh` compiles proot with `-fno-emulated-tls`, so the 64-byte-aligned `__thread` variable in `tls-align.c` makes the linker emit a TLS segment aligned to 64. The script checks it and stops if it is lower; nothing is patched.
7. **Fake root required** — `--change-id=0:0` (proot `-0`) must always be passed. dpkg and other tools check `getuid() == 0`.
8. **Kernel release format** — `--kernel-release` takes ONLY the release string (e.g. `6.17.0-pr`), NOT the full `uname` output. The libc6 preinst script parses this with shell arithmetic.
9. **Per-container `/tmp`** — a guest's `/tmp` is `<rootfs>/tmp` (persists with the container, removed with it). proot's temporary files and the SIGSYS log stay in `PROOT_TMP_DIR`, the app's cache; they no longer appear at a guest's `/tmp`, but a non-isolated session can still reach them by full path, as it can every app file, and an `--isolated` session cannot. Test deploys `/tmp/pit-<pid>-<hex>` and removes it; a Test killed mid-run can leave it, and the next Test on that container removes it.

## Superpowers Workflow

Use the Superpowers workflow and skills (`subagent-driven-development`, `brainstorming`, `writing-plans`, `executing-plans`, etc.) for managing tasks, implementing changes, and verifying logic.

Save their documents in the neutral docs layout, not the skills' default `docs/superpowers/` folders: design specs in `docs/design/<topic>.md`, implementation plans in `docs/plans/<topic>.md`.

## Key References

- `docs/README.md` — Index of all documentation: current docs, design specs and historical records
- `docs/important-notes.md` — Critical constraints, seccomp handlers, pr-cli caveats, read first
- `docs/proot-improvement.md` — Our proot fork vs vendor/proot and vendor/termux-proot; §29 covers bind mount bug
- `docs/rust-toolchain-support.md` — vfork/CLONE_VM fix, link2symlink readlink fix
- `docs/integration-tests.md` — Integration test suite (85 tests, 94 runs with the isolated readlink pass)
- `docs/targetsdk35-compatibility.md` — targetSdk 35 compatibility (PROOT_LOADER mechanism)
