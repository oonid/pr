# CLI commands: rename, backup, copy, logging and registry: Implementation Plan

> Execute this plan task by task, with a review after each. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `rename` keeps a container's hard links working and only accepts a valid old name; `backup` never reports success for a corrupt archive; `copy` resolves container paths inside the container and never writes through a guest symlink; logins do not write the guest command line to logcat, and the app libraries (`ProotLauncher`, `PrCliCommand`) log neither a command's arguments nor its output; a hard-linked guest file is read as itself; tarballs with no top-level directory and registries with quoted challenge values or a brief outage install correctly.

**Architecture:** pr-cli (`src/pr-cli/src`: `commands_extra.rs`, `backup.rs`, `login.rs`, `oci.rs`, `install.rs`, `shared.rs`, `plugin.rs`), plus the log lines of two Kotlin library files (`android/proot-engine/.../ProotLauncher.kt`, `android/session-core/.../PrCliCommand.kt`) with JVM tests; their public APIs stay as they are. Host unit tests with temporary rootfs trees and `test_http`. One pr-cli build, one APK and a phone check on a scratch container. hr and rs pick the binary up in PR 11.

**Tech Stack:** Rust 1.97.1 (`rust-toolchain.toml`), host `cargo test --locked`/clippy/fmt; `scripts/build-pr-cli.sh`.

**Spec:** `docs/audit-2026-11-16.md` (local): R27, R26, R31, R30, R46, R40, R41; details in `docs/audit-2026-11-16-details/findings-commands.md` (L1, L2, L3, L7, L15) and `findings-install.md` (I2, I5, I11, I12).

## Findings this plan relies on

- **rename (L1/I2, L7).** `command_rename` (`commands_extra.rs:~393-523`) moves `installed-rootfs/<old>` to `<new>` with `fs::rename` and rewrites nothing, but link2symlink chains (written by pr-cli at install, `oci.rs` `move_into_l2s`, and by proot at runtime) are absolute host paths into the old rootfs, so every hard-linked name dangles after a rename (renaming back repairs it). Restore of an archive made under another prefix or package has the same gap. Only `new_alias` is validated: `./alpine` claims the wrong marker, and a path with `../` moves an OCI container into the legacy layout.
- **backup (L2).** `write_backup` (`backup.rs:~148-210`) uses tar's `append_path_with_name`, which writes the header from one `stat` and copies to EOF; a file that changes size during the copy misaligns every later header. backup takes no marker, does not refuse an output path inside the source, and skips vanished files silently. Restore then fails with a checksum error, or silently restores a truncated tree.
- **copy (L3).** `resolve_path` (`commands_extra.rs:~701-718`) canonicalizes `<rootfs>/<path>` with host semantics: absolute guest symlinks resolve against the host root (wrong or missing file), the destination takes the link target's name (an l2s file lands as `.l2s.<name>0001.0002`), and `copy_tree` enters and chmods through a destination that a guest made a symlink.
- **logging (L15, R46).** `login.rs:~8-20, 266` writes `exec: proot <all args and the command>` to logcat at INFO on every login; a caller that passes a secret inside the command leaks it to `adb logcat` and bug reports. R46 names the Kotlin side too: `ProotLauncher.startCustomSession` logs the whole argument list at INFO (`PTY custom session started: …`, reached by `CommandSessionFactory`), and `PrCliCommand` logs `Running: <full command>` and every output line at DEBUG (hr's `HermesCommand` goes through it). The fix logs only the pr-cli subcommand and the number of arguments after it (`pr-cli login: 7 arguments`) and drops the output lines; the exit code, `masterFd` and distro name lines stay.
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
- [ ] **Step 3:** (Ask first.) Phone, after Step 2's binary and APK are installed. `$PR` is `adb shell run-as id.or.oo.pr files/usr/bin/pr-cli`; `$L` is `files/usr/var/lib/pr/installed-rootfs`, relative to the app data dir that `run-as` starts in. The scratch container is a legacy `rmtest` from the Alpine minirootfs, because `rename` refuses OCI containers and `restore` cannot restore under a new name. Never name `alpine`, `ubtest` or `hermes` except in steps 1 and 23.
  1. Baseline: `$PR list` (note `alpine`, `ubtest`, `hermes`); `adb shell run-as id.or.oo.pr ls -la files/usr/var/lib/pr/installed-rootfs files/usr/var/lib/pr/containers` shows no `.rmtest*` entries.
  2. Filesystem: `adb shell run-as id.or.oo.pr cat /proc/mounts | grep ' /data '`; record f2fs or ext4.
  3. Legacy install (R40 flat tarball): read `https://dl-cdn.alpinelinux.org/alpine/latest-stable/releases/aarch64/latest-releases.yaml` on the host for the `alpine-minirootfs-*-aarch64.tar.gz` file and its sha256; `$PR install alpine --override-alias rmtest --override-tarball-url <url> --override-tarball-sha256 <sha>`; `$PR list` shows `rmtest` as legacy; `adb shell run-as id.or.oo.pr ls $L/rmtest` shows `bin etc lib …` at the top (not stripped).
  4. Files: `$PR login rmtest -- sh -c 'echo data > /root/f && ln /root/f /root/h && printf a > /root/s1 && head -c 100 /dev/urandom > /root/s100 && head -c 3000 /dev/urandom > /root/s3000 && truncate -s 1M /root/sparse && dd if=/dev/urandom of=/root/holey bs=4096 count=1 seek=256 2>/dev/null; mkdir -p /opt/real; ln -s /opt/real /merged'`.
  5. l2s chain: `adb shell run-as id.or.oo.pr ls -la $L/rmtest/root`; `f` and `h` are symlinks to absolute `/data/data/.../rmtest/...` paths; note the spelling.
  6. f2fs blocks and checksums: `adb shell run-as id.or.oo.pr stat -c '%b %s %n' $L/rmtest/root/s1 $L/rmtest/root/s100 $L/rmtest/root/s3000 $L/rmtest/root/sparse $L/rmtest/root/holey`, then `adb shell run-as id.or.oo.pr sync` and the same `stat` again (expect `%b` > 0 for `s1`, `s100`, `s3000` both times); keep the output of `adb shell run-as id.or.oo.pr sha256sum $L/rmtest/root/s1 $L/rmtest/root/s100 $L/rmtest/root/s3000 $L/rmtest/root/sparse $L/rmtest/root/holey $L/rmtest/root/h`.
  7. Rename (R27, R30): `$PR rename ./rmtest x` is refused as not installed and `rmtest` is still listed; `$PR rename rmtest rmtest2` prints Finished; `adb shell run-as id.or.oo.pr ls -la $L/rmtest2/root` shows the `f` and `h` targets with `rmtest2`; `$PR login rmtest2 -- cat /root/h` prints `data`.
  8. Output inside the container: `$PR backup rmtest2 --output $L/rmtest2/root/x.tar` and `$PR backup rmtest2 --output /data/user/0/id.or.oo.pr/files/usr/var/lib/pr/installed-rootfs/rmtest2/root/x.tar` both say "inside the container being backed up".
  9. Growing file (R26): shell A `$PR login rmtest2 -- sh -c 'while true; do head -c 65536 /dev/urandom >> /root/grow; done'`; shell B `$PR backup rmtest2 --output cache/g.tar` fails with `installed-rootfs/rmtest2/root/grow changed while it was being backed up; …`; `adb shell run-as id.or.oo.pr ls cache/g.tar` reports no such file; Ctrl-C shell A, then `$PR login rmtest2 -- rm /root/grow`.
  10. Remove during a backup: `$PR login rmtest2 -- sh -c 'head -c 314572800 /dev/urandom > /root/big'`; shell A `$PR backup rmtest2 --output cache/slow.tar.xz` (minutes); meanwhile shell B `$PR remove rmtest2` says "a backup of 'rmtest2' is running" with exit 1, `adb shell run-as id.or.oo.pr ls -a files/usr/var/lib/pr/installed-rootfs` shows no `.rmtest2.pr-cli-installing`, and the app does not show rmtest2 as Incomplete; let A finish or Ctrl-C it, then `adb shell run-as id.or.oo.pr rm -f cache/slow.tar.xz` and `$PR login rmtest2 -- rm /root/big`.
  11. Backup during an exclusive holder: shell A `adb shell run-as id.or.oo.pr sh -c 'exec 9<files/usr/var/lib/pr/installed-rootfs/rmtest2; flock -x 9; sleep 30'`; within 30 s shell B `$PR backup rmtest2 --output cache/b.tar` says "'rmtest2' is busy: an install, removal, rename or restore is running"; if toybox lacks `flock`, say so and skip (a real remove of a small container is too fast to race).
  12. Idle backup: `$PR backup rmtest2 --output cache/b.tar` prints Finished.
  13. Archive on the host: `adb exec-out run-as id.or.oo.pr cat cache/b.tar > <scratch>/b.tar`; `python3 -I -c "import tarfile,sys;[print(m.type,m.size,m.name) for m in tarfile.open(sys.argv[1]) if '/root/' in m.name]" <scratch>/b.tar` shows `b'0'` for `s1`, `s100`, `s3000` and `f`'s data, and `b'S'` for `sparse` and `holey`.
  14. Restore with relocation: `$PR remove rmtest2`; `adb shell run-as id.or.oo.pr env APP_PREFIX=/data/user/0/id.or.oo.pr/files/usr files/usr/bin/pr-cli restore cache/b.tar` prints "Restored 'rmtest2'"; `adb shell run-as id.or.oo.pr ls -la $L/rmtest2/root` shows links starting with `/data/user/0/`; `$PR login rmtest2 -- cat /root/h` prints `data`.
  15. Checksums: step 6's `sha256sum` line with `rmtest2` for `rmtest` gives the same hashes, `h` included; record `stat -c '%b %s'` for `sparse` and `holey` (dense is allowed, L9 is out of scope).
  16. Copy (R31): `$PR copy rmtest2:/bin/sh cache/` then `adb shell run-as id.or.oo.pr sh -c 'ls -l cache/sh; cmp cache/sh $L/rmtest2/bin/busybox && echo same'` shows a regular `sh` and `same`; `$PR copy rmtest2:/root/h cache/` gives `h` containing `data`, not `.l2s.*`; `adb shell run-as id.or.oo.pr sh -c 'echo new > cache/n'` then `$PR copy cache/n rmtest2:/merged/` gives `$L/rmtest2/opt/real/n` with `/merged` untouched; `$PR copy cache/n rmtest2:/root/h` then `$PR login rmtest2 -- cat /root/f` prints `new`; `$PR login rmtest2 -- ln -s /nonexistent /root/dangle` then `$PR copy cache/n rmtest2:/root/dangle` says "not writing through a dangling symlink"; only if the ~30 MB download is acceptable, `$PR install docker.io/library/debian:stable-slim --override-alias rmdeb` and `$PR copy cache/n rmdeb:/bin/` give `$L/../containers/rmdeb/rootfs/usr/bin/n` (otherwise `/merged` covers the same path).
  17. Logcat, pr-cli: `$PR login rmtest2 -- echo PR-SECRET-MARKER`; `adb logcat -d -s PR | grep -c PR-SECRET-MARKER` gives `0`; `adb logcat -d -s PR | grep 'login rmtest2: proot with'` gives one line.
  18. Logcat, app: run Test on alpine (step 22) first, then `adb logcat -d -s PR | grep -E 'Running|PTY custom session'`; expect only `pr-cli <subcommand>: <n> arguments` summaries, and any line holding a `login … --` command is a leak; paste the result into the PR text.
  19. OCI path, docker.io challenge and manifest: `$PR install docker.io/library/alpine:latest --override-alias rmoci` prints Finished with no raw URL query; `$PR backup rmoci --output cache/o.tar`, `$PR remove rmoci`, `$PR restore cache/o.tar`, `$PR login rmoci -- cat /etc/alpine-release`.
  20. EACCES retry: `adb shell run-as id.or.oo.pr chmod 000 $L/rmtest2`; `$PR remove rmtest2` prints Finished; `adb shell run-as id.or.oo.pr ls -a files/usr/var/lib/pr/installed-rootfs` shows no `rmtest2` and no marker.
  21. Cleanup: `$PR remove rmoci` (and `rmdeb` if made); `adb shell run-as id.or.oo.pr rm -f cache/b.tar cache/g.tar cache/o.tar cache/sh cache/h cache/n`; `adb shell run-as id.or.oo.pr ls -a files/usr/var/lib/pr/installed-rootfs files/usr/var/lib/pr/containers files/usr/var/lib/pr/.restore files/usr/etc/pr 2>&1` shows no `rmtest*`, `rmoci` or `rmdeb`, no `.restore` and no `rmtest*.override.sh`.
  22. Test on alpine in the app: check `topResumedActivity` before each tap; find the card whose alias is `alpine` and confirm its setup succeeded before tapping Test; expect a pass (it installs test tools into alpine only).
  23. Final `$PR list`: `alpine`, `ubtest` and `hermes` unchanged from step 1.

## Not in this PR

- Restore's staging and leftovers (L8), round-tripping setuid bits, mtimes and sparse files (L9), clear-cache during an install (L14), commands against live sessions (L16/R47), a shared `.partial` between two processes (I8), l2s bookkeeping gaps (I10), one entry writer for layers, tarballs and restore (I13/R42), the smaller items (R43) and Test's reporting (R44).
