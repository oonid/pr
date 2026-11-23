# Per-container /tmp and the Test runner: Implementation Plan

> Execute this plan task by task, with a review after each. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** each container has its own `/tmp`, kept inside the container until it is removed; proot's own temporary files and its SIGSYS log are no longer at a guest's `/tmp` (a non-isolated session can still reach them by full path, as it can every app file; an `--isolated` session cannot); Test leaves the user's settings alone, cannot be redirected by a planted file, cannot deadlock on output, and runs with the same clean environment as a login; login rewrites `resolv.conf` without following a planted symlink.

**Architecture:** pr-cli only (`src/pr-cli/src/shared.rs` `build_proot_args`, `cmd_test.rs`, `login.rs`) plus one change in the guest test binary (`src/proot-integration-test/src/git.rs`). The app, hr and rs are unchanged: they keep passing the app's cache directory as `PROOT_TMP_DIR`, which becomes proot's private temporary directory.

**Tech Stack:** Rust (pr-cli, the guest test binary); host `cargo test`; one pr-cli build and one APK for the phone check.

**Spec:** `docs/audit-2026-11-16.md` (local): R25, R24, R45, R29, and the remaining part of P13; details in `docs/audit-2026-11-16-details/findings-commands.md` (L4, L5, L13, L6) and `findings-proot.md` (X4).

## Findings this plan relies on

- `build_proot_args` (`shared.rs:440-560`) binds `PROOT_TMP_DIR` (the app's cache directory; `<prefix>/tmp` when unset) at the guest's `/tmp` unconditionally, also with `--isolated`, and binds `<rootfs>/tmp` at `/dev/shm`. So every container of an app shares one `/tmp`, Android may delete it under storage pressure or on "Clear cache", and proot's own temporary files (glue directories, the f2fs workaround) and its SIGSYS log `sigsys-log.txt` live in the same directory the guests see.
- `PrCliCommand` and `ProotLauncher` (session-core, proot-engine) set `PROOT_TMP_DIR` and `TMPDIR` to `cacheDir` for pr-cli; `build_proot_child_env` gives the guest `TMPDIR=/tmp`. Nothing in pr, hr or rs puts files in `cacheDir` for a guest to read, or reads guest `/tmp` from the host (checked: hr uses no `/tmp`; rs's `/tmp/rs_build_status`, `/tmp/out` and `/tmp/www` are used only inside the guest).
- Test (`cmd_test.rs`): `deploy_binary` writes the guest binary to `<cacheDir>/pit` with `File::create` (follows a symlink a guest left at `/tmp/pit`), runs it as `/tmp/pit`, and leaves it there; `rootfs_alias` makes `<cacheDir>/pit-rootfs-<distro>` for the isolated readlink pass; `run_proot_streaming` reads stdout to the end before stderr (a pipe deadlock when proot writes more than a pipe buffer to stderr first); `proot_command` and `run_proot_streaming` pass pr-cli's whole environment to proot and the guest, unlike login, which starts from a clean environment.
- The guest git suite runs `git config --global user.name test` with `HOME=/root` and restores nothing (`src/proot-integration-test/src/git.rs:14-23, 51-62`).
- `write_resolv_conf` (`shared.rs:62-68`) writes `<rootfs>/etc/resolv.conf.pr-cli.<pid>` with `fs::write` (follows a symlink at that name, truncating or creating its target) before renaming it over `resolv.conf`; install already uses `write_rootfs_file`, which removes the temporary name and creates it exclusively.

## Global Constraints

- AGENTS.md: no comments; commits `fix|test|docs|chore: …`, subject and body ≤ 72 columns, no trailers; no device identifiers.
- Red first: every behaviour change has a host test that fails before it.
- `/tmp` in a container persists with the container (removed with it; included in its backup); `/dev/shm` stays `<rootfs>/tmp` as today.
- Builds: host `cargo test`/clippy freely; the test binary, `scripts/build-pr-cli.sh` and the APK only in the last task, after asking.

## Review Focus

1. Sessions keep working in every mode (terminal, command sessions for hr, `--isolated`, Test), with `/tmp` writable and sticky (mode 1777) in the container.
2. Existing containers whose `<rootfs>/tmp` is missing, not a directory, or a symlink: `/tmp` is created or refused safely (Task 2 of #66 already refuses a symlinked `tmp` for `/dev/shm`).
3. proot still finds a writable temporary directory (`PROOT_TMP_DIR`) for its own files.
4. Test results are unchanged on Alpine and Ubuntu, including the isolated readlink pass, and nothing of Test is left in the container afterwards except what a suite installs.

---

### Task 1: Each container's /tmp is its own

**Files:**
- Modify: `src/pr-cli/src/shared.rs` (`build_proot_args`)
- Test: `src/pr-cli/src/shared.rs` tests

**Interfaces:**
- No `--bind=<PROOT_TMP_DIR>:/tmp` any more: the guest's `/tmp` is the rootfs's own `tmp`, created with mode 1777 when missing (the existing code already does this for `/dev/shm`), refused with a warning when it is a symlink or not a directory (then the session gets no writable `/tmp`; say so in the warning).
- `PROOT_TMP_DIR` and `TMPDIR` for proot itself stay as they are (the app's cache directory), so proot's temporary files and `sigsys-log.txt` are no longer at a guest's `/tmp`. A non-isolated session can still reach them by full path, as it can every app file; an `--isolated` session cannot.

- [ ] **Step 1: Write the failing tests:** `proot_args_do_not_bind_the_app_cache_at_tmp` (no argument mentions `PROOT_TMP_DIR`'s path with `:/tmp`), `the_rootfs_tmp_is_created_sticky_when_missing`, `a_symlinked_rootfs_tmp_is_not_used` (already covered for `/dev/shm`; extend to `/tmp`).
- [ ] **Step 2–4:** red, implement, green (`cargo test`, clippy with and without `--tests`, fmt).
- [ ] **Step 5: Commit** `fix: give each container its own /tmp`.

---

### Task 2: The Test runner

**Files:**
- Modify: `src/pr-cli/src/cmd_test.rs`; `src/proot-integration-test/src/git.rs`
- Test: `src/pr-cli/src/cmd_test.rs` tests

**Interfaces:**
- `deploy_binary(rootfs) -> Result<String, String>`: writes the guest test binary into the container at `/tmp/pit-<pid>` (resolved inside the rootfs; created with `create_new` so an existing file or symlink at that name is never followed; mode 0755), returns the guest path; `command_test` passes that path to every suite and removes the file at the end, also after a failure.
- The isolated readlink pass keeps its rootfs alias in pr-cli's own temporary directory (`PROOT_TMP_DIR`), which guests no longer see; the alias is removed at the end.
- `proot_command` and `run_proot_streaming` build the process environment the way login does (start from a clean environment, then the runtime and child variables).
- `run_proot_streaming` reads stdout and stderr concurrently (a second thread for stderr, or both merged into one pipe) so neither can fill and block.
- Guest git suite: runs every `git config --global` with `HOME` set to a temporary directory under `/tmp` (so the user's `~/.gitconfig` and `~/.config/git/config` are never touched), removed afterwards.

- [ ] **Step 1: Write the failing tests:** `deploy_binary_never_writes_through_a_symlink` (a symlink planted at the chosen name → error, target untouched); `deploy_binary_writes_inside_the_container_and_test_removes_it`; `test_processes_start_from_a_clean_environment` (a marker variable set in pr-cli's environment is not passed to proot's child); `streaming_reads_stderr_while_stdout_is_open` (a fake command writing 200 KiB to stderr before closing stdout finishes within a timeout). The git change is checked on the phone in Task 3 (`git config --global user.name` reads the user's value after Test).
- [ ] **Step 2–4:** red, implement, green.
- [ ] **Step 5: Commit** `fix: run Test inside the container without touching the user's settings`.

---

### Task 3: login writes resolv.conf safely; docs; binaries; phone check

**Files:**
- Modify: `src/pr-cli/src/login.rs` (`refresh_resolv_conf`), `src/pr-cli/src/shared.rs` (remove `write_resolv_conf` if unused); docs
- Test: `src/pr-cli/src/login.rs` tests

- [ ] **Step 1: Write the failing test** `refresh_resolv_conf_never_writes_through_its_temporary_name` (a symlink planted at `etc/resolv.conf.pr-cli.<own pid>` pointing outside; after the refresh the outside file is unchanged and `resolv.conf` has the new servers).
- [ ] **Step 2–4:** red; use `write_rootfs_file(rootfs, "etc/resolv.conf", …, Some(0o644))`; green.
- [ ] **Step 5: Commit** `fix: rewrite resolv.conf without following a planted name`.
- [ ] **Step 6:** Docs: `docs/important-notes.md`, `docs/android-apk-architecture.md`, `docs/integration-tests.md` and AGENTS.md (per-container `/tmp`; proot's temporary files and SIGSYS log private; Test deploys `/tmp/pit-<pid>` and cleans up; host test counts). Commit `docs: per-container /tmp and the Test runner`.
- [ ] **Step 7:** (Ask first.) Build the test binary, `scripts/build-pr-cli.sh`, commit `chore: update pr-cli …`; APK; install.
- [ ] **Step 8:** (Ask first.) Phone, through the app (foreground and keyboard checked before each input): set `git config --global user.name me` in `alpine`; Test on `alpine` and `ubtest` (all suites pass); `user.name` still reads `me`; `/tmp/pit-*` gone afterwards; in two containers `touch /tmp/a` in one and `ls /tmp/a` in the other → not found; the app's cache directory has no `sigsys-log.txt` visible from a guest (`ls /tmp`); hr is not touched in this PR.

## Not in this PR

- Clearing a container's `/tmp` at login or boot: kept as the user left it, like a disk-backed `/tmp`.
- Removing proot's leftover temporary directories in the app's cache after a crash: Android's cache handling covers it.
