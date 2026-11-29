# CLI commands: rename, backup, copy, logging and registry: Implementation Plan

> Execute this plan task by task, with a review after each. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `rename` keeps a container's hard links working and only accepts a valid old name; `backup` never reports success for a corrupt archive; `copy` resolves container paths inside the container and never writes through a guest symlink; logins do not write the guest command line to logcat; a hard-linked guest file is read as itself; tarballs with no top-level directory and registries with quoted challenge values or a brief outage install correctly.

**Architecture:** pr-cli only (`src/pr-cli/src`: `commands_extra.rs`, `backup.rs`, `login.rs`, `oci.rs`, `install.rs`, `shared.rs`, `plugin.rs`). Host unit tests with temporary rootfs trees and `test_http`. One pr-cli build, one APK and a phone check on a scratch container. hr and rs pick the binary up in PR 11.

**Tech Stack:** Rust 1.97.1 (`rust-toolchain.toml`), host `cargo test --locked`/clippy/fmt; `scripts/build-pr-cli.sh`.

**Spec:** `docs/audit-2026-11-16.md` (local): R27, R26, R31, R30, R46, R40, R41; details in `docs/audit-2026-11-16-details/findings-commands.md` (L1, L2, L3, L7, L15) and `findings-install.md` (I2, I5, I11, I12).

## Findings this plan relies on

- **rename (L1/I2, L7).** `command_rename` (`commands_extra.rs:~393-523`) moves `installed-rootfs/<old>` to `<new>` with `fs::rename` and rewrites nothing, but link2symlink chains (written by pr-cli at install, `oci.rs` `move_into_l2s`, and by proot at runtime) are absolute host paths into the old rootfs, so every hard-linked name dangles after a rename (renaming back repairs it). Restore of an archive made under another prefix or package has the same gap. Only `new_alias` is validated: `./alpine` claims the wrong marker, and a path with `../` moves an OCI container into the legacy layout.
- **backup (L2).** `write_backup` (`backup.rs:~148-210`) uses tar's `append_path_with_name`, which writes the header from one `stat` and copies to EOF; a file that changes size during the copy misaligns every later header. backup takes no marker, does not refuse an output path inside the source, and skips vanished files silently. Restore then fails with a checksum error, or silently restores a truncated tree.
- **copy (L3).** `resolve_path` (`commands_extra.rs:~701-718`) canonicalizes `<rootfs>/<path>` with host semantics: absolute guest symlinks resolve against the host root (wrong or missing file), the destination takes the link target's name (an l2s file lands as `.l2s.<name>0001.0002`), and `copy_tree` enters and chmods through a destination that a guest made a symlink.
- **logging (L15).** `login.rs:~8-20, 266` writes `exec: proot <all args and the command>` to logcat at INFO on every login; a caller that passes a secret inside the command leaks it to `adb logcat` and bug reports.
- **l2s reads (I5).** `resolve_in_root` (`oci.rs:~839-878`) re-roots an l2s link's absolute host target as a guest path, so `read_rootfs_file` returns `None` for a hard-linked `/etc/passwd` and install rewrites it from empty.
- **tarball strip (I11).** `extract_tarball` strips exactly one component (`install.rs:~1587`); `TARBALL_STRIP_OPT` from the plugin is never read.
- **registry (I12).** `parse_bearer_challenge` (`oci.rs:~358-381`) splits on every comma and matches the scheme case-sensitively; `fetch_manifest_json` (`install.rs:~348-405`) has no retry and no size cap (layers retry four times).

## Global Constraints

- AGENTS.md: no comments; commits `fix|test|docs|chore: …`, subject and body ≤ 72 columns, no trailers; no device identifiers; red first, then a mutation check on the changed functions (cargo-mutants scoped to the changed files) with survivors killed or noted.
- `cargo test --locked`, `cargo clippy --all-targets -- -D warnings`, `cargo clippy --target aarch64-linux-android --all-targets -- -D warnings`, `cargo fmt --check` freely; `scripts/build-pr-cli.sh`, the APK and the phone only in the last task, after asking.
- Nothing here changes the CLI's arguments or output format except the messages named below.

## Review Focus

1. A rename or restore never rewrites a link that does not point into the old container (other containers, guest-relative links, links into `/data` outside the old rootfs).
2. Both prefix spellings (`/data/data/<pkg>` and `/data/user/0/<pkg>`) are rewritten.
3. A backup of an idle container is byte-for-byte what it was before (same entries, same order), so existing backups and the restore tests are unaffected.
4. `copy` of a regular file, a directory tree, and a relative symlink still behaves as before.
5. Login still logs enough to debug a failed start (the container name and the proot exit), but no argument of the guest command.

---

### Task 1: rename keeps hard links and validates the old name

**Files:** `src/pr-cli/src/commands_extra.rs` (`command_rename`, restore's relocation if it lives there), `src/pr-cli/src/backup.rs` (restore); tests in the same files.

**Interfaces:**
- `command_rename` rejects an `old_alias` that fails `is_valid_container_name`, before any path is built.
- `fn rewrite_l2s_targets(rootfs: &Path, old_prefixes: &[PathBuf], new_root: &Path) -> io::Result<usize>`: walks `rootfs` with `symlink_metadata` (never following), and for each symlink whose target starts with one of `old_prefixes` (the old rootfs under both `/data/data/<pkg>` and `/data/user/0/<pkg>` spellings, from `shared::path_alias`), replaces it (create under a temporary name, `rename` over) with the same suffix under `new_root`; returns the count. Called after the move in `rename`, and in restore when the archive's recorded rootfs differs from the destination.

- [ ] **Step 1: Write the failing tests:** `rename_keeps_hard_links_working` (legacy rootfs with a chain from `link_inside_root(.., true)`; rename; `fs::metadata(new/usr/bin/x)` succeeds and the content is right), `rename_rewrites_both_prefix_spellings`, `rename_leaves_unrelated_links_alone` (a link to another container and a relative link are unchanged), `rename_refuses_a_path_as_the_old_name` (`./alpine` and `./../pr/containers/box` → error; the OCI container is still in place), `restore_rewrites_links_from_another_prefix`.
- [ ] **Step 2–4:** red, implement, green; mutation check on `rewrite_l2s_targets`.
- [ ] **Step 5: Commit** `fix: rename keeps hard links and checks the old name`.

---

### Task 2: backup never reports success for a corrupt archive

**Files:** `src/pr-cli/src/backup.rs` (`write_backup` and its entry writer), `src/pr-cli/src/commands_extra.rs` (`command_backup`).

**Interfaces:**
- Each regular file is appended with a header built from one `symlink_metadata` and exactly that many bytes (`file.take(size)`); if the file is shorter at read time, or still has bytes after `size`, the backup fails with `"<path> changed while it was being backed up; stop what is using the container and try again"`, and the partial output is removed.
- A file that vanishes between listing and reading is still skipped, but counted, and the summary line says how many were skipped.
- `command_backup` refuses an `--output` inside the container's rootfs, and holds the container's install marker for the duration (so a concurrent install, rename or remove is refused, and a second backup waits or is refused with the existing marker message).

- [ ] **Step 1: Write the failing tests:** `a_file_that_grows_during_backup_fails_the_backup` (a reader wrapper grows the file after the stat), `a_file_that_shrinks_during_backup_fails_the_backup`, `an_output_inside_the_rootfs_is_refused`, `backup_holds_the_marker`, `an_idle_backup_is_unchanged` (entries and order equal to the pre-change writer's on a fixture tree).
- [ ] **Step 2–4:** red, implement, green; mutation check.
- [ ] **Step 5: Commit** `fix: backup fails when a file changes while it is read`.

---

### Task 3: copy resolves container paths inside the container

**Files:** `src/pr-cli/src/commands_extra.rs` (`resolve_path`, `command_copy`, `copy_tree`).

**Interfaces:**
- The container side is resolved with `resolve_in_root` (following the last component for a source, not for a destination's parent walk), so absolute guest links resolve inside the rootfs and nothing can leave it.
- The destination name is the user's last path component, not the link target's.
- `copy_tree` checks an existing destination with `symlink_metadata`; a symlink there is refused with a message (never entered, never chmod-ed through).

- [ ] **Step 1: Write the failing tests:** `copy_follows_an_absolute_guest_link_inside_the_rootfs` (`bin/sh -> /bin/busybox`; copy `box:/bin/sh` to a directory → a file named `sh` with busybox's content), `copy_keeps_the_name_the_user_gave` (an l2s file copies out under its own name), `copy_never_writes_through_a_guest_symlink` (`root/out -> <tmp>/outside`; copy into `box:/root/out` → error, `outside` unchanged), `copy_tree_refuses_a_symlinked_destination_directory`.
- [ ] **Step 2–4:** red, implement, green; mutation check.
- [ ] **Step 5: Commit** `fix: copy resolves container paths inside the container`.

---

### Task 4: logins do not log the guest command; hard-linked guest files are read

**Files:** `src/pr-cli/src/login.rs`, `src/pr-cli/src/oci.rs` (`resolve_in_root`), `src/pr-cli/src/shared.rs` if `read_rootfs_file` needs it.

**Interfaces:**
- The logcat line becomes `login <container>: proot with <n> arguments` (no argument text); a test checks the formatted line for a command containing a marker secret.
- `resolve_in_root` maps an absolute symlink target under the rootfs itself (either spelling, `shared::path_alias`) back to the rootfs-relative path before continuing, so l2s names resolve to their store file.

- [ ] **Step 1: Write the failing tests:** `the_login_log_line_has_no_command_text`, `a_hard_linked_guest_file_is_read_through_its_store` (`link_inside_root(root, "etc/passwd-", "etc/passwd", true)` then `read_rootfs_file(root, "etc/passwd")` returns the content), `install_keeps_a_hard_linked_passwd` (the aid lines are appended, `root` is kept).
- [ ] **Step 2–4:** red, implement, green; mutation check.
- [ ] **Step 5: Commit** `fix: keep guest commands out of logcat and read hard-linked files`.

---

### Task 5: tarball strip and registry robustness

**Files:** `src/pr-cli/src/install.rs` (`extract_tarball`, `fetch_manifest_json`), `src/pr-cli/src/plugin.rs` (read `TARBALL_STRIP_OPT`), `src/pr-cli/src/oci.rs` (`parse_bearer_challenge`).

**Interfaces:**
- `TARBALL_STRIP_OPT` (an integer, default 1, as in proot-distro plugins) is parsed from the plugin and passed to `extract_tarball`; when the plugin does not set it and the archive has no single top-level directory, strip 0.
- `parse_bearer_challenge`: case-insensitive scheme; quoted-string aware parameters (commas and escaped quotes inside quotes).
- `fetch_manifest_json` uses the same retry policy as layers (four tries with back-off on connection errors, 429 and 5xx) and refuses a body over 4 MiB.

- [ ] **Step 1: Write the failing tests:** `a_tarball_without_a_top_directory_unpacks_in_place`, `the_plugin_strip_count_is_used`, `a_quoted_scope_with_a_comma_is_parsed`, `the_bearer_scheme_is_case_insensitive`, `a_manifest_fetch_retries_a_503`, `an_oversized_manifest_is_refused`.
- [ ] **Step 2–4:** red, implement, green; mutation check.
- [ ] **Step 5: Commit** `fix: tarball strip count and registry challenge and retries`.

---

### Task 6: Docs, binary and the phone check

- [ ] **Step 1:** Docs: `docs/important-notes.md` and `docs/android-apk-architecture.md` where rename, backup, copy and the login log line are described; AGENTS.md and README test counts. Commit `docs: rename, backup and copy as they are now`.
- [ ] **Step 2:** (Ask first.) `scripts/build-pr-cli.sh`; commit `chore: update pr-cli with the command fixes`; APK; install.
- [ ] **Step 3:** (Ask first.) Phone, through `adb shell run-as id.or.oo.pr files/usr/bin/pr-cli …` on a scratch container (`rmtest` from `docker.io/library/alpine:latest`, removed at the end; `alpine`, `ubtest` and `hermes` untouched):
  - in `rmtest`, make a hard link (`ln /etc/os-release /root/h`), `rename rmtest rmtest2`, then `login rmtest2 -- cat /root/h` prints the file;
  - `backup rmtest2 --output <app cache>/b.tar.gz` while a login session writes a growing file → the backup fails with the new message; idle backup succeeds; `restore` it as `rmtest3`; `/root/h` works there;
  - `copy rmtest2:/bin/sh <app cache>/` lands as `sh` with busybox's content;
  - `adb logcat -d -s PR` after a login with a command shows no command text;
  - Test on `alpine` through the app passes.

## Not in this PR

- Restore's staging and leftovers (L8), round-tripping setuid bits, mtimes and sparse files (L9), clear-cache during an install (L14), commands against live sessions (L16/R47), a shared `.partial` between two processes (I8), l2s bookkeeping gaps (I10), one entry writer for layers, tarballs and restore (I13/R42), the smaller items (R43) and Test's reporting (R44).
