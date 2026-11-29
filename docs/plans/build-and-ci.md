# Build and CI: Implementation Plan

> Execute this plan task by task, with a review after each. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** CI fails when the committed binaries do not match the sources it builds; the guest test binary works on 16 KiB-page devices; the build scripts do what their options say; CI pins its inputs and checks the builds it skipped; `ProotLauncher.startSession(isolated = true)` is isolated; and the repository's docs and ignore rules stop misleading a contributor.

**Architecture:** build and CI files (`.github/workflows/ci.yml`, `rust-toolchain.toml`, `scripts/build.sh`, `scripts/build-pr-cli.sh`, `src/proot-integration-test/.cargo/config.toml`, Gradle files, `.gitmodules`, `.gitignore`), one `:proot-engine` change (`ProotLauncher.startSession`), docs (AGENTS.md, README.md, `docs/android-apk-architecture.md`). The rebuilt `libpr-cli.so` is committed; proot and its loader are unchanged.

**Tech Stack:** Bash, GitHub Actions, Cargo, Gradle (Kotlin DSL), Kotlin JVM tests; one pr-cli build, one APK and a phone Test run.

**Spec:** `docs/audit-2026-11-16.md` (local): B9, B10, B11, B12, B13, B14, B15, B16, B18, B19, B21, B22 and S6, S7; details in `docs/audit-2026-11-16-details/findings-build.md` and `findings-libraries.md` (S6, S7).

## Findings this plan relies on

- **B9.** CI builds proot, the loader and pr-cli and copies them over the committed `jniLibs` (`ci.yml` "Build Proot C Binaries", "Build Rust CLI", "Copy proot binaries"), then builds the APK, but never compares them with the committed bytes. A PR that changes C or Rust source without rebuilding, or rebuilds with another toolchain, passes; hr and rs then ship the stale committed binaries. Rust 1.97.1 is pinned only in the workflow; there is no `rust-toolchain.toml`.
- **B10.** `src/proot-integration-test/.cargo/config.toml` has `rustflags = []`; pr-cli's has `-Wl,-z,max-page-size=16384`. The embedded test binary is linked with 4 KiB segments; proot's loader maps segments with the system page size, so on a 16 KiB-page device every Test suite fails at start.
- **B11/B12.** `scripts/build.sh` defaults to `--arch=all` (`arm64` and `arm`); `arm` uses the triple `armv7a-linux-androideabi`, but the NDK sysroot directory is `arm-linux-androideabi`, so the default build aborts. Nothing ships a 32-bit proot. `--skip-ndk` without `--skip-talloc` reaches an unset `NDK`; `--skip-ndk --skip-talloc` bypasses the toolchain stamps; a wrong `--ndk-path` silently falls back to the cached NDK (`setup_ndk` ignores a path that is not a directory); the usage text says `NDK_PATH` overrides `--ndk-path`, but the code lets `--ndk-path` win.
- **B13.** A second `src/pr-cli/build-pr-cli.sh` builds without the path remap and overwrites the committed binary; in `scripts/build-pr-cli.sh` the leak check passes without looking when `strings` is missing (`strings … || true`).
- **B14/S7.** CI does not compile the instrumented tests, does not build `:app:assembleRelease` (R8, which crashed before #51), does not run clippy on pr-cli's Android-only code (`cfg(target_os = "android")`), and no cargo command uses `--locked`. (`:proot-engine:testDebugUnitTest` has run in CI since #64.)
- **B15.** Actions are pinned by tag and `dtolnay/rust-toolchain@master` by branch; no `permissions:` block; the Gradle wrapper has no `distributionSha256Sum`; the native modules (`android/proot-engine`, `android/termlib`) set no `ndkVersion`.
- **B19.** `fix_tls_alignment` patches the PT_TLS header's alignment in place when it is below 64; with the pinned toolchain it never runs, and if it did the code would still read its thread-locals at the old offsets.
- **S6.** `ProotLauncher.startSession(distroName, user, isolated)` never reads `isolated`; the arguments are always `login <distro> --user <user>`.
- **B16, B18, B21, B22.** AGENTS.md's 80 % coverage gate is measured nowhere (mutation testing is what is run per PR); three submodule URLs are SSH (`vendor/proot`, `vendor/termux-proot`, `vendor/samba`), so an anonymous recursive clone fails, and the README does not say which submodules the build needs; `.gitignore` ignores `*.so` and `out/`, so the shipped binaries and the loader sources are tracked only because they were force-added; AGENTS.md says to clean `app/build` (the binaries live in `:proot-engine`), mentions a bootstrap shell and an "unbundled loader", and names `APP_HOME`/`APP_PACKAGE` as inputs pr-cli reads; the README omits Rust 1.97.1 and the submodules.

## Global Constraints

- AGENTS.md: no comments in code; commits `fix|test|docs|chore: …`, subject and body ≤ 72 columns, no trailers; no device identifiers.
- Red first for behaviour in code (`startSession`); build-script and CI changes are checked by running them (locally where cheap, in the PR's CI run otherwise) and the result is recorded.
- The first CI run of this PR is part of the check: if the binary comparison fails, find why (`diffoscope` or `cmp -l` on the uploaded artifact against the committed file) and fix the build or the comparison's scope; never drop the comparison silently.
- Builds: `scripts/build-pr-cli.sh` once (the test binary changes), after asking; the APK and the phone Test after asking. proot is not rebuilt unless a task changes its output.

## Review Focus

1. The binary comparison catches a source change without a rebuild, and does not fail on a clean rebuild with the pinned toolchain (the PR's own CI run shows the second).
2. Every `LOAD` segment of `libpr-cli.so` and of the embedded test binary is aligned to 16 KiB, and the build fails if one is not.
3. `scripts/build.sh` with no options builds what CI builds; every documented option combination either works or stops with a message.
4. Pinning changes nothing the workflow does (same toolchain, same steps), and the workflow still has the permissions it needs to upload artifacts.
5. `startSession(isolated = false)` is unchanged for hr and rs.

---

### Task 1: The test binary for 16 KiB pages, and build-pr-cli.sh checks

**Files:** `src/proot-integration-test/.cargo/config.toml`, `scripts/build-pr-cli.sh`; delete `src/pr-cli/build-pr-cli.sh`.

**Interfaces:**
- The test crate links with `-C link-arg=-Wl,-z,max-page-size=16384`, like pr-cli.
- `build-pr-cli.sh` checks, after building, that every `LOAD` program header of the test binary and of `pr-cli` has `p_align >= 0x4000` (`readelf -W -l`), and fails naming the file otherwise; it fails when `strings` or `readelf` is missing instead of skipping the leak check.

- [ ] **Step 1:** Show the current state: `readelf -W -l` of `src/proot-integration-test/target/aarch64-linux-android/release/proot-integration-test` reports `0x1000` alignment (record it).
- [ ] **Step 2:** Make the changes; run `scripts/build-pr-cli.sh` with the config change reverted once to see the new check fail, then with it to see it pass. (Ask first: this is the build that produces the committed binary.)
- [ ] **Step 3: Commit** `fix: link the guest test binary for 16 KiB pages` (config, script, deleted script) and, separately, `chore: update pr-cli with the 16 KiB test binary` (the rebuilt `libpr-cli.so`; toolchain in the body).

---

### Task 2: build.sh does what its options say

**Files:** `scripts/build.sh`, docs that describe its options (README.md, `docs/proot-binary-build.md` if it lists them).

**Interfaces:**
- `ARCHS=("arm64")`; `--arch` accepts `arm64` only (anything else stops with a message saying 32-bit proot is not built); default `arm64`.
- `--skip-ndk` still resolves `NDK` (from `--ndk-path`, `NDK_PATH` or the cached NDK) and still checks the toolchain stamps; it only skips the download and the sysroot copy. `--skip-talloc` still requires the built talloc to carry the current toolchain stamp, else stops.
- A `--ndk-path` or `NDK_PATH` that is not an NDK directory stops with a message. `--ndk-path` wins over `NDK_PATH`; the usage text says so.
- `fix_tls_alignment` becomes a check: PT_TLS alignment below 64 stops the build with a message; nothing is patched.

- [ ] **Step 1:** Run (cheap, no compile): `scripts/build.sh --arch=arm` → stops with the new message; `scripts/build.sh --skip-ndk --ndk-path=/nonexistent` → stops; `bash -n scripts/build.sh`; `shellcheck` if installed.
- [ ] **Step 2:** Implement.
- [ ] **Step 3:** (Ask first; it compiles proot.) `scripts/build.sh --arch=arm64` and `scripts/build.sh --skip-ndk --skip-talloc` both succeed and produce a `proot` identical (`cmp`) to the committed `libproot.so`.
- [ ] **Step 4: Commit** `fix: make build.sh options do what they say`.

---

### Task 3: CI compares the binaries and checks what it skipped

**Files:** `.github/workflows/ci.yml`, `rust-toolchain.toml` (new), `android/gradle/wrapper/gradle-wrapper.properties`, `android/proot-engine/build.gradle.kts`, `android/termlib/build.gradle.kts`.

**Interfaces:**
- `rust-toolchain.toml`: channel `1.97.1`, targets `aarch64-linux-android`, components `rustfmt`, `clippy`, profile `minimal`.
- CI: `permissions: contents: read`; every action pinned by full commit SHA with the tag in a trailing `# vX` (YAML comment, allowed: AGENTS.md's rule is for code); the Rust step reads the toolchain file instead of `@master`.
- Every cargo command uses `--locked`; add `cargo clippy --target aarch64-linux-android --all-targets -- -D warnings` for pr-cli (Android-only code).
- After the build steps: `git diff --exit-code --stat -- android/proot-engine/src/main/jniLibs` (fails with the list of changed binaries).
- Gradle: add `:proot-engine:assembleDebugAndroidTest` and `:app:assembleRelease` (unsigned; the release signing behaviour is unchanged and documented).
- `distributionSha256Sum` for gradle-9.8.2-bin.zip (from services.gradle.org's published checksum); `ndkVersion = "27.2.12479018"` in both native modules.

- [ ] **Step 1:** Locally: `cargo build --locked`/`cargo test --locked` in both crates, `cargo clippy --target aarch64-linux-android --all-targets -- -D warnings` in pr-cli (fix any lint it finds, separately committed as `fix: …`), `./gradlew :proot-engine:assembleDebugAndroidTest :app:assembleRelease` (ask first: builds).
- [ ] **Step 2:** Implement; `actionlint` if installed.
- [ ] **Step 3: Commit** `chore: compare the binaries in CI and pin the build inputs`.
- [ ] **Step 4:** The PR's CI run is the check for the comparison and the pins (recorded in Task 6).

---

### Task 4: `startSession(isolated = true)` is isolated

**Files:** `android/proot-engine/src/main/java/id/or/oo/pr/engine/ProotLauncher.kt`; test `android/proot-engine/src/test/java/id/or/oo/pr/engine/ProotLauncherTest.kt`.

**Interfaces:** `internal fun loginArgs(prCli: String, distro: String, user: String, isolated: Boolean): Array<String>` → `[prCli, "login", distro, "--user", user]` plus `"--isolated"` when true (pr-cli's flag: `login --isolated`, `src/pr-cli/src/login.rs`); `startSession` uses it.

- [ ] **Step 1: Write the failing test** `isolatedSessionsPassTheIsolatedFlag` and `ordinarySessionsAreUnchanged`.
- [ ] **Step 2–4:** red (`:proot-engine:testDebugUnitTest`), implement, green.
- [ ] **Step 5: Commit** `fix: pass --isolated when a session asks for it`.

---

### Task 5: Repository hygiene and docs

**Files:** `.gitmodules`, `.gitignore`, AGENTS.md, README.md, `docs/android-apk-architecture.md`, `docs/README.md` if it indexes these.

- `.gitmodules`: `https://github.com/…` for `vendor/proot`, `vendor/termux-proot`, `vendor/samba` (`git submodule sync` documented); README build steps: `git submodule update --init vendor/samba vendor/termlib`, Rust 1.97.1 from `rust-toolchain.toml`, NDK r27c via `scripts/build.sh`.
- `.gitignore`: un-ignore the shipped binaries (`!android/proot-engine/src/main/jniLibs/**/*.so`) and the loader sources (check which tracked files `git ls-files -i -c --exclude-standard` lists today, and un-ignore exactly those patterns).
- AGENTS.md: replace "clean `app/build`" with the module that holds the binaries; drop the bootstrap shell and "unbundled loader" wording; list only the environment variables pr-cli reads (check `src/pr-cli/src` for `env::var`); replace the 80 % coverage paragraph with the procedure actually used (mutation testing per PR: `cargo-mutants` on the changed pr-cli code; for Kotlin, a mutation run on the changed classes) — keep the policy wording the user's: say the gate is mutation-based and ask in the PR description whether to keep a line-coverage number.
- `docs/android-apk-architecture.md`: its opening no longer describes asset extraction; state that 32-bit guests are not supported (B20).
- Commit `docs: build, submodules and contributor notes as they are`.

---

### Task 6: Binaries, APK, CI run and the phone check

- [ ] **Step 1:** (Ask first.) Push the branch so CI runs; record: the binary comparison passes on a clean rebuild (or, if it fails, the cause and the fix); the release and instrumented builds pass.
- [ ] **Step 2:** Prove the comparison catches a stale binary: on a throwaway branch (not merged), change one line of pr-cli source without rebuilding and push; CI must fail at the comparison. Delete that branch afterwards. (Ask first: an extra CI run.)
- [ ] **Step 3:** (Ask first.) APK; install; Test on `alpine` through the app → all suites pass (the 16 KiB-linked test binary on a 4 KiB-page phone).

## Not in this PR

- B17 (licence texts and notices in the APK/AAR): needs a decision on the wording.
- B20's code side (not embedding the 32-bit loader): a proot change; this PR only documents that 32-bit guests are unsupported.
- Android lint in CI, a dependency audit, Gradle dependency verification, replacing `xz2`/`lzma-sys`, and failing a release build without `prVersionCode` or signing properties.
