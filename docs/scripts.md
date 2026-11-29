# Build & Test Scripts

All scripts live in `scripts/` and should be run from the project root.

## `scripts/build.sh` — Build proot for Android

Cross-compiles proot using the Android NDK. Downloads NDK r27c automatically if not found: `curl -fL` into a `.partial` file, a SHA-256 check against the pinned `NDK_SHA256` (whose zip matches the SHA-1 in Google's SDK repository manifest), then extraction into a temporary directory that is moved into place only when complete.

```
scripts/build.sh [OPTIONS]

Options:
  --arch=ARCH      Target: arm64 or all (same as arm64) (default: arm64); arm is rejected, 32-bit proot is not built
  --ndk-path=PATH  Path to existing NDK (skips download); must be an NDK directory
  --skip-talloc    Use the built libtalloc; stops if its stamp is missing or not current
  --skip-ndk       Do not download the NDK or copy the sysroot; stops if the cached NDK or
                   a current sysroot is missing
  --clean          Clean build output
  -v, --verbose    Verbose output
  -h, --help       Show help

Environment:
  NDK_PATH         Path to Android NDK (--ndk-path overrides it)
  PROOT_NDK_DIR    Directory for NDK download (default: build/ndk/)

Output: build/out/<arch>/proot and build/out/<arch>/loader
```

Copy them to `android/proot-engine/src/main/jniLibs/<abi>/libproot.so` and `libproot-loader.so`
by hand; the script does not.

### Quick start

```bash
scripts/build.sh --arch=arm64
```

`--skip-ndk` and `--skip-talloc` are for rebuilds after a full build; on a fresh clone they stop because the NDK and libtalloc are missing.

### Build pipeline

1. Set up the sysroot from the NDK (API 28). `build/sysroot/<arch>/.toolchain` records the NDK path and clang version; a different NDK or clang recreates the sysroot
2. Build libtalloc as a static library (from `vendor/samba/`). `libtalloc.a.id` records the toolchain and flags, so a new compiler or flag rebuilds it, not only a newer source file
3. Build proot with NDK clang (statically linked), with `-ffile-prefix-map` so no build-machine path ends up in the binaries and `-fno-emulated-tls` so the linker aligns the TLS segment to 64, then strip proot and the loader
4. Check TLS alignment (Android Bionic requires 64-byte); a lower value stops the build, nothing is patched
5. Verify binary (ELF, static, correct arch)

## `scripts/build-pr-cli.sh` — Build pr-cli for Android

Builds the guest test binary (`src/proot-integration-test`) and then pr-cli (`src/pr-cli`), which
embeds it, for `aarch64-linux-android` in release mode. It passes
`--remap-path-prefix` for `$CARGO_HOME` (to `/cargo`) and the Rust sysroot (to `/rust`) through
`cargo --config`, which adds to the rustflags in `.cargo/config.toml` instead of replacing them, so
panic locations name `/cargo/registry/...` rather than the build machine's home directory. A third remap maps the Rust sysroot's `lib/rustlib/src/rust` to `/rustc/<commit-hash>`: with the `rust-src` component installed, rustc points standard-library locations at that local copy, while a toolchain without it (as in CI) keeps `/rustc/<commit-hash>/library`. With all three, a local build and CI's are byte-identical. It copies
pr-cli to `android/proot-engine/src/main/jniLibs/arm64-v8a/libpr-cli.so`, checks the copy matches,
and fails if `$CARGO_HOME`, the Rust sysroot or the project path is still in the binary. Before copying, it fails if any `LOAD` segment of the test binary or of pr-cli is aligned below `0x4000` (`readelf -W -l`), which Android 16 KiB-page devices need. It also fails up front when `strings` or `readelf` is missing. CI uses it.

Both crates link with the NDK r27c that `build.sh` downloads and checks into `build/ndk/android-ndk-r27c`: their `.cargo/config.toml` names it by a path relative to the crate, so run `build.sh` once first. CI links that directory to the r27c it installs with `sdkmanager`.

## On-device tests

The on-device integration suite runs inside a container through `pr-cli test <distro>`, from the app (Test in a container's menu) or over adb; see [integration-tests.md](integration-tests.md).
