# proot Improvements: Our Fork vs vendor/proot and vendor/termux-proot

This document compares our proot (`src/proot/src/`) against the two vendor references:
- **vendor/proot** — upstream proot v5.4.0
- **vendor/termux-proot** — Termux's fork v5.1.0

Our fork is derived from **vendor/termux-proot** with extensive custom modifications for running
inside an Android app process that has the zygote's seccomp BPF filter active (Seccomp: 2).

## Why modifications were needed

Android's zygote installs a seccomp BPF filter on all forked app processes. This filter blocks
certain syscalls using two mechanisms:

1. **SECCOMP_RET_TRAP** — sends SIGSYS to the tracee. Proot catches this via ptrace and
   handles it in our SIGSYS handler (`tracee/seccomp.c`).
2. **SECCOMP_RET_ERRNO** — silently returns ENOSYS to the caller. No signal is generated,
   so proot's SIGSYS handler never fires.

Additionally, proot's own BPF seccomp filter conflicts with the zygote's filter, so we disable
proot's filter entirely and rely on ptrace-based syscall interception (`PTRACE_SYSCALL`) for
all syscall translation.

---

## 1. New Files (not in either vendor)

| File | Purpose |
|------|---------|
| `tracee/seccomp.c` | SIGSYS handler for Android zygote seccomp-blocked syscalls |
| `tracee/seccomp.h` | Seccomp handler declarations |
| `tracee/statx.c` | `statx()` syscall emulation on kernels that lack it |
| `tracee/statx.h` | statx structures and declarations |
| `path/f2fs-bug.c` | Workaround for F2FS filesystem lstat() stale data bug |
| `path/f2fs-bug.h` | F2FS bug declarations |
| `tls-align.c` | Forces 64-byte TLS alignment for Android/Bionic compatibility |
| `build.h` | Auto-generated build configuration |
| `loader/loader-info.c` | Auto-generated loader symbol addresses extracted via `readelf` |

Note: `tracee/seccomp.c/h`, `tracee/statx.c/h`, and `path/f2fs-bug.c/h` are inherited from
vendor/termux-proot with extensive modifications. The others are entirely new.

---

## 2. SIGSYS Handlers (`tracee/seccomp.c`)

vendor/proot has no `seccomp.c`. vendor/termux-proot has one with ~30 handlers for syscalls
like `setsockopt`, `socket`, `bind`, `connect`, `mount`, `chroot`, `clone`, `fork`, etc.

### Handlers we added beyond termux

| Handler | Syscall | Number (arm64) | Strategy |
|---------|---------|----------------|----------|
| `PR_chdir` | `chdir` | 49 | Translate path, update `tracee->fs->cwd` via talloc, return success |
| `PR_fchdir` | `fchdir` | 50 | Resolve dirfd to path, update cwd, return success |
| `PR_linkat` | `linkat` | 37 | Return `-EPERM` (§34); link2symlink handles hard links before this point |
| `PR_getcwd` | `getcwd` | 17 | Read `tracee->fs->cwd`, write to tracee buffer, return length |
| `PR_faccessat2` | `faccessat2` | 439 | Flags 0: downgrade to `faccessat` and restart; any flag: return `-ENOSYS` |
| `PR_faccessat` | `faccessat` | 48 | Return 0 (noop — zygote blocks even the base `faccessat` on some kernels) |
| `PR_renameat2` | `renameat2` | 276 | Flags 0: downgrade to `renameat` and restart; any flag: return `-ENOSYS` |
| `PR_process_madvise` | `process_madvise` | 440 | Return 0 (noop — advisory syscall) |
| `PR_fchmodat` | `fchmodat` | 53 | Return 0 (noop — seccomp blocks this on some kernels) |
| `PR_clone3` | `clone3` | 435 | Return `-ENOSYS`; the libc falls back to `clone` |
| `PR_setuid` | `setuid` | 146 | Return 0 (noop — fake_id0 handles UID semantics) |
| `PR_setgid` | `setgid` | 144 | Return 0 (noop — fake_id0 handles GID semantics) |
| `PR_setreuid` | `setreuid` | 145 | Return 0 (noop) |
| `PR_setregid` | `setregid` | 143 | Return 0 (noop) |
| `PR_setfsuid` | `setfsuid` | 151 | Return 0 (noop) |
| `PR_setfsgid` | `setfsgid` | 152 | Return 0 (noop) |

### Handler details

**chdir**: The zygote seccomp filter blocks `chdir`. Without this handler, `cd /tmp` fails.
The handler reads the path from SYSARG_1, translates it through proot's path translation,
updates the tracee's current working directory (`tracee->fs->cwd`) using talloc string
duplication, and sets the result to 0.

**fchdir**: Same as chdir but uses a directory file descriptor. Resolves the fd to a path
using `readlink("/proc/self/fd/N")`, translates, and updates cwd.

**getcwd**: The zygote blocks `getcwd`. The handler reads proot's tracked cwd from
`tracee->fs->cwd`, verifies the path still exists via `translate_path()`, writes the cwd
string to the tracee's output buffer, and returns the string length. Without this handler,
`apk` trigger scripts that call `getcwd()` fail with ENOSYS.

### aarch64 SYSARG_1/x0 clobber fix

On aarch64, `SYSARG_1` (x0) and `SYSARG_RESULT` (x0) share the same physical register.
At SIGSYS time, the kernel may have modified x0 before proot reads it. This caused handlers
to read clobbered values — e.g. `fchdir(3)` appeared as `fchdir(0)` (stdin).

**Fix**: All handlers that read `SYSARG_1` now use `ORIGINAL` register version (saved by
`save_current_regs(ORIGINAL_SECCOMP_REWRITE)` right after `fetch_regs()`) instead of
`CURRENT`. Affected handlers: `PR_chdir`, `PR_fchdir`, `PR_getcwd` (and `PR_linkat` until §34 made it return `-EPERM`). The `renameat2` and `faccessat2` handlers read their flags (`SYSARG_5`, `SYSARG_4`) from `ORIGINAL` too, and the `default:` case reads the syscall number from `CURRENT`. `SYSARG_2`-`SYSARG_6`
(x1-x5) are NOT affected since they don't overlap with the result register.

**linkat**: Alpine's `apk` uses `linkat` for atomic file replacement (create temp file,
hard-link to target, unlink temp). SELinux blocks hard links on `app_data_file`. The handler
first tried `renameat()` with a copy fallback; it now returns `-EPERM` (§34), since
link2symlink turns hard links into symlinks before the syscall reaches the kernel.

**faccessat2**: Modern musl uses `faccessat2` (with flags) for `access()`. The zygote blocks
it up to Android 15. When the flags are 0 the handler downgrades to `faccessat`; with any flag
set (`AT_SYMLINK_NOFOLLOW`, `AT_EACCESS`) it answers `-ENOSYS`, since `faccessat` cannot carry them
over (the first version dropped them silently). From Android 16 r3 the filter allows `faccessat2`;
the enter stage translates it with `AT_SYMLINK_NOFOLLOW` honoured.

**renameat2**: libcs call it only when flags are set (with 0 they use `renameat`). With flags 0 the
handler downgrades to `renameat`; with `RENAME_NOREPLACE` or `RENAME_EXCHANGE` it answers `-ENOSYS`
(dropping the flag made `mv -n` overwrite). The filter has allowed it since Android 8, so this handler is believed unreachable.

**process_madvise**: Advisory memory advice syscall. Safe to noop.

**setuid/setgid/setreuid/setregid/setfsuid/setfsgid**: The zygote blocks all UID/GID-changing
syscalls. fake_id0 extension handles the semantic translation, so these handlers just return 0.

**clone3**: Answers `-ENOSYS`. The filter allows `clone3` from Android 14 QPR2 (android-14.0.0_r29);
before that glibc 2.34 and later fall back to `clone` on `ENOSYS`. The earlier handler converted the
args struct to a `clone` call, stripping CLONE_VM and CLONE_VFORK; it was removed because that made
`posix_spawn` report success for a program that does not exist.

**clone**: No SIGSYS case any more: every filter allows `clone`, so the case was never reached.

**openat2**: No SIGSYS case. The enter stage answers `-ENOSYS` for `openat2` and for every arm64
syscall number above 440 except `epoll_pwait2` (441), `landlock_*` (444-446) and `mseal` (462)
(`refused_at_entry` in `syscall/enter.c`). The allowed set above 440 was taken from bionic tag android-16.0.0_r4 (the vendored bionic has no Android 17 tags), so a path-free syscall that a later filter allows gets ENOSYS until it is added. The filter allows `openat2` from Android 16 r3, where
without this its path would reach the kernel untranslated, and on earlier releases the old handler
passed the `open_how` pointer to `openat` as its flags. An aarch32 (32-bit) guest still passes
`openat2` untranslated; the app supports no 32-bit guests. Under `adb run-as` the process has no
filter (`Seccomp: 0`), so SIGSYS handlers cannot be exercised there.

### Critical infrastructure: `push_specific_regs(true)` in seccomp handler

In `restart_syscall_after_seccomp()`, our version calls `push_specific_regs(tracee, true)`
(passing `including_sysnum = true`), while termux passes `false`. This is essential for all
downgrade handlers (`PR_faccessat2→PR_faccessat` and `PR_renameat2→PR_renameat`, with flags 0) — without `true`, the `set_sysnum()` syscall number change would not take
effect when the kernel processes the registers.

### Enhanced default case

The `default:` case in the SIGSYS handler differentiates between syscalls:

- **`PR_openat` and `PR_fstatat64`**: Returns `-ENOENT` instead of `-ENOSYS`. This is critical
  because musl's ldso `path_open()` treats ENOENT as "try next path" but treats ENOSYS (and
  all other errors) as "abort search" (returns -2, inhibiting further path lookup). Without
  this, a single openat hitting seccomp on a non-existent library path (e.g.
  `/usr/lib/perl5/core_perl/CORE/libncursesw.so.6`) would prevent the ldso from finding the
  real library at `/usr/lib/libncursesw.so.6`, causing "Error loading shared library: Function
  not implemented".

- **`rseq` (293)**: Returns `-ENOSYS` without logging; glibc calls it at every process start.

- **All other unknown syscalls**: Returns `-ENOSYS` and logs to
  `$PROOT_TMP_DIR/sigsys-log.txt` (the host app's cache directory) for diagnostics, once per syscall
  number per proot process, opened with `O_NOFOLLOW`. proot
  appends to it and trims it at start once it is over 256 KiB, so parallel sessions keep
  each other's lines and every app using the library logs to its own directory.

---

## 3. Event Loop (`tracee/event.c`)

### Architecture change

| Aspect | vendor/proot | vendor/termux-proot | Our version |
|--------|-------------|--------------------|----|
| Seccomp install | Installs BPF via `enable_syscall_filtering()` | Disabled | **Disabled** (replaced with `(void) tracee;`) |
| Kernel version detection | Two functions: `<4.8` and `>=4.8` | Single function | Single function, no version check |
| Default restart | `PTRACE_CONT` when seccomp handles exit | Mixed | **Always `PTRACE_SYSCALL`** |
| SIGSYS handling | None | None | Full handling in event loop |

### Key changes

1. **Proot's BPF filter disabled**: The `enable_syscall_filtering()` call is replaced with
   a no-op. Proot's own seccomp filter conflicts with the zygote's filter.

2. **Always `PTRACE_SYSCALL`**: Proot intercepts every syscall enter and exit via ptrace.
   This is slower than using seccomp acceleration but ensures reliability on Android where
   the zygote's filter is already present.

3. **SIGSYS handler in event loop**: New case in the `switch(signal)` block:
   - Checks `siginfo.si_code == SYS_SECCOMP`
   - Delegates to `handle_seccomp_event()` from `tracee/seccomp.c`
   - Handles `skip_next_seccomp_signal` for void syscalls where seccomp would fire
     on the replaced -1 syscall number

4. **`seccomp_after_ptrace_enter` detection**: Runtime detection of whether the zygote's
   SIGSYS arrives before or after proot's ptrace syscall-enter notification. This varies
   by kernel version. Controlled by `PROOT_ASSUME_NEW_SECCOMP` env var and auto-detected
   on first `PTRACE_EVENT_SECCOMP`.

5. **Signal suppression during chains**: When proot is executing a chain of syscalls,
   signals are suppressed and queued in `tracee->chain.suppressed_signal` for redelivery
   after the chain completes.

6. **SYSCALL_AVOIDER skip condition simplified**: The guard `seccomp_after_ptrace_enter` was
   removed from the `SYSCALL_AVOIDER` check. In termux, SIGSYS from the avoider was only
   skipped when `seccomp_after_ptrace_enter` was true. Our version always skips it — the
   avoider is proot's own voided syscall, and the SIGSYS is always a false positive from
   the zygote filter firing on the modified -1 syscall number.

---

## 4. Syscall Translation (`syscall/syscall.c`)

### Key changes

1. **`set_sysarg_data()` made public**: Changed from `static` to `extern` so the SIGSYS
   handler can use it.

2. **Syscall number change workaround**: On ARM64, `PTRACE_SETREGSET(NT_ARM_SYSTEM_CALL)`
   sometimes fails to change the syscall number. When this happens, proot makes the
   original syscall fail with invalid args (all 6 args set to -1), then re-launches the
   translated syscall via the chain mechanism.

3. **`push_specific_regs()`**: Replaces `push_regs()`. Takes a boolean `including_sysnum`
   parameter. When false, skips the `PTRACE_SETREGSET` call that changes the syscall number,
   allowing register changes without changing the syscall number.

4. **Chain workaround state machine**: `sysnum_workaround_state` tracks three states:
   `INACTIVE`, `PROCESS_FAULTY_CALL`, `PROCESS_REPLACED_CALL`. This handles the sequence
   where the original syscall fails, then the chained replacement runs.

5. **`restart_current_syscall_as_chained()`**: Queues the current (modified) syscall as a
   chained syscall at the front of the queue when `push_regs` fails to change the syscall
   number.

---

## 5. Syscall Exit Handling (`syscall/exit.c`)

### New handlers

| Handler | Purpose |
|---------|---------|
| `PR_void` result preservation | After SIGSYS handler rewrites syscall to PR_void, preserves the modified SYSARG_RESULT back to the exit |
| Empty path `readlinkat` | When `readlinkat` gets empty path (""), resolves via `readlink_proc_pid_fd()` |
| `PR_execveat` exit | Delegates to `translate_execve_exit()` |
| `PR_utime` ENOSYS fix | Retries with `utimensat` via `fix_and_restart_enosys_syscall()` |
| `PR_statfs`/`PR_statfs64` tmpfs faking | Writes `TMPFS_MAGIC` (0x01021994) for `/dev/shm` path |
| `PR_statx` handling | Delegates to `handle_statx_syscall()` from `tracee/statx.c` |
| `PR_ioctl` FICLONE fix | Changes EACCES to EOPNOTSUPP for FICLONE ioctl (from termux) |
| `PR_readlink`/`PR_readlinkat` `.l2s.` hiding | After `detranslate_path()`, applies `substitute_binding()` to replace detranslated path with host-side binding path for absolute paths, then returns EINVAL if the result's basename starts with `L2S_PREFIX` (`.l2s.`, so it holds whether L2S files live in `PROOT_L2S_DIR` or beside the original) — makes link2symlink's fake symlinks invisible to `readlink()`, preserving original hard-link semantics |
| Truncated `readlink` result | When the kernel's result fills the caller's buffer, re-reads the whole target from the host before `detranslate_path()` and the `.l2s.` check, then truncates; a truncated host path could otherwise detranslate to a short guest path the caller takes as complete |
| Aliased rootfs in symlink targets | `detranslate_path()`: an absolute symlink target outside the root gets its parent resolved with `realpath()`, and is mapped back if that lands in the root. On Android the app directory has two paths (`/data/user/0/<package>`, `/data/data/<package>`); proot canonicalizes the rootfs to one while link2symlink chains (pr-cli's and proot's own, from `PROOT_L2S_DIR`) store the other, so with `--isolated` they did not resolve |

### From termux
- Negative result debug logging (first 50 calls)
- `PR_renameat2` handling (we removed this since seccomp handler downgrades it)

---

## 6. Syscall Tables

### `syscall/sysnums-arm64.h` — 16 new entries

The arm64 syscall table had a gap from ~245 to 434. We filled in entries so proot can
recognize these syscalls when intercepted via ptrace or SIGSYS:

```
[277] = PR_seccomp
[278] = PR_getrandom
[279] = PR_memfd_create
[280] = PR_bpf
[281] = PR_execveat
[282] = PR_userfaultfd
[283] = PR_membarrier
[284] = PR_mlock2
[285] = PR_copy_file_range
[286] = PR_preadv2
[287] = PR_pwritev2
[288] = PR_pkey_mprotect
[289] = PR_pkey_alloc
[290] = PR_pkey_free
[437] = PR_openat2
[440] = PR_process_madvise
```

### `syscall/sysnums-x86_64.h` — 17 new entries

Same set plus `PR_kexec_file_load` (320) for x86_64.

### `syscall/sysnums.list` — 25 new names

Added syscall names for all new entries plus `statx` and `openat2`. Moved `statx` to alphabetical
position (was at end in vendor/proot). Removed `utimensat_time64`.

---

## 7. Memory Operations (`tracee/mem.c`, `tracee/mem.h`)

### POKEDATA workaround

On some ARM64 Android kernels, `ptrace(PTRACE_POKEDATA)` silently fails (returns -1 with
errno unchanged). This is a known kernel bug. Our workaround:

1. Auto-detects if the workaround is needed at runtime
2. Falls back to executing a small assembly stub (`str x1, [x2]`) in the tracee's address
   space when `PTRACE_POKEDATA` fails
3. Saves/restores tracee registers, blocks signals, sets PC to the stub, runs with
   `PTRACE_CONT`, waits for SIGILL (expected from the stub's trap instruction)
4. Only enabled on ARM64 (`HAS_POKEDATA_WORKAROUND` from `arch.h`)

### Other changes

- `write_data()` takes non-const `Tracee *` (required because workaround modifies tracee state)
- Explicit `errno` clearing before `PTRACE_PEEKDATA` loops to prevent false errors
- `mem_prepare_after_execve()`: Sets stub address from loader's instruction pointer
- `mem_prepare_before_first_execve()`: Sets stub address from inline assembly function
- Removed `STACK_ALIGNMENT` from `alloc_mem()`

---

## 8. Assembly Loader (`loader/assembly.S`)

vendor/termux-proot adds a standalone `pokedata_workaround` function for aarch64. Our
version **removed** this standalone function. Instead, the workaround is embedded inline
in `tracee/mem.c` using GCC inline `__asm()`, integrated directly into memory operations.

---

## 9. TLS Alignment (`tls-align.c`) — NEW

```c
__attribute__((aligned(64))) __thread char _tls_align_dummy[64] __attribute__((used));
```

Gives the executable's TLS segment 64-byte alignment, which Bionic requires on arm64:
it places the segment after a 64-byte block at the thread pointer and refuses an
under-aligned segment. This works only with `-fno-emulated-tls`, which `scripts/build.sh`
passes; with emulated TLS (clang's default below API 29) the variable is not in a TLS
segment at all. `scripts/build.sh` checks the alignment after linking.

---

## 10. Architecture Definitions (`arch.h`)

| Aspect | vendor/proot | Our version |
|--------|-------------|-------------|
| `SYSCALL_AVOIDER` | `-1` for all arches | `-2` default; `222` (tuxcall) on ARM EABI; `-1` on ARM64 |
| `LOADER_ADDRESS` (ARM) | `0x10000000` | `0x20000000` |
| `STACK_ALIGNMENT` | `16` | Removed |
| ARM64 dual-ABI | No | Yes: `SYSNUMS_HEADER2 = "syscall/sysnums-arm.h"` |
| `HAS_POKEDATA_WORKAROUND` | No | Yes on ARM64 |
| `HAS_LOADER_32BIT` | No | Yes on ARM64 |
| statx UID/GID offsets | In arch.h | Moved to `tracee/statx.c` |

---

## 11. Register Operations (`tracee/reg.c`, `tracee/reg.h`)

### New functionality

- **ARM32-on-ARM64 register layout** (`reg_offset_armeabi[]`): Maps register indices to
  correct offsets in ARM EABI register structure when running 32-bit ARM on aarch64.
- **`push_specific_regs()`**: Takes `bool including_sysnum` parameter. When false, skips
  `PTRACE_SETREGSET(NT_ARM_SYSTEM_CALL)` — used by the syscall number workaround.
- **NEW register version `ORIGINAL_SECCOMP_REWRITE`**: Saves register state after the
  seccomp handler modifies them, allowing later restoration.
- **`restore_original_regs_after_seccomp_event` flag**: When set, `push_specific_regs()`
  restores from `ORIGINAL_SECCOMP_REWRITE` instead of `ORIGINAL`.
- **32-bit value truncation**: `poke_reg()` on ARM64 with 32-bit tracee writes only
  lower 32 bits.

---

## 12. Tracee Structure (`tracee/tracee.h`)

New fields:

| Field | Purpose |
|-------|---------|
| `ORIGINAL_SECCOMP_REWRITE` | Register version for seccomp-modified state |
| `last_restart_how` | Remembers previous restart method |
| `restore_original_regs_after_seccomp_event` | Flag for seccomp register handling |
| `skip_next_seccomp_signal` | Silently drop next seccomp SIGSYS |
| `seccomp_already_handled_enter` | Skip next SIGTRAP\|0x80 |
| `chain.sysnum_workaround_state` | State machine for syscall number workaround |
| `chain.suppressed_signal` | Queued signal for redelivery after chain |
| `pokedata_workaround_stub_addr/cancelled/relaunched` | For POKEDATA workaround |
| `is_aarch32` | Tracks 32-bit ARM execution on aarch64 |
| `host_exe` | Host-side executable path |
| `host_exe_before_l2s` | Host path saved before link2symlink's `translated_path()` modifies it — used for correct `/proc/self/exe` computation |
| `skip_proot_loader` | Bypass proot loader for host binaries |

---

## 13. Compatibility (`compat.h`)

Added `SYS_SECCOMP` definition (value 1) when not already defined. This is the `si_code`
value in `siginfo_t` for seccomp-generated signals. Some Android NDK versions don't
define this constant.

---

## 14. Syscall Enter Handling (`syscall/enter.c`)

### New handlers

| Handler | Purpose |
|---------|---------|
| `PR_execveat` | Converts to `PR_execve` when AT_FDCWD, else ENOSYS |
| `PR_statx` | Separate handler with AT_SYMLINK_NOFOLLOW flag handling |
| `PR_memfd_create` | Blocks specific names: `"JITCode:*"` (Qt JIT), `"opcache_lock"` (PHP 8.3), `"lib/apk/exec/*"` (apk-tools v3) |
| `PR_clone`/`PR_clone3` | No ptrace-path handler since 2026-11 and no SIGSYS case for `clone`; the `clone3` SIGSYS case answers `-ENOSYS`. `CLONE_VM` and `CLONE_VFORK` pass through, as in upstream and Termux proot. The T8.1 handler stripped them when `CLONE_THREAD` was not set, which made glibc's `posix_spawn` (and Rust's `Command`) report success for a program that does not exist; the vfork hang it worked around no longer reproduces (vfork + exec, posix_spawn, `cargo build` and the full suite pass with the flags kept). |

### Android ioctl translation

Under `#ifdef __ANDROID__`, remaps terminal ioctls:
- `TCSETS+TCSAFLUSH` → `TCSETS+TCSANOW` (Termux patches TCSAFLUSH)
- `TCGETS2/TCSETS2/TCSETSW2/TCSETSF2` → `TCGETS/TCSETS/TCSETSW/TCSETSF` (termios2 → termios)

---

## 15. Syscall Chaining (`syscall/chain.c`)

- **`restart_current_syscall_as_chained()`**: Queues current (modified) syscall as a chained
  syscall at the front of the queue. Used when ptrace can't change the syscall number.
- **Chain always uses `PTRACE_SYSCALL`**: Ensures syscall exit is always intercepted.
- **`register_chained_syscall_internal()`**: Refactored with `bool at_front` parameter for
  inserting at list head.

---

## 16. Path Canonicalization (`path/canon.c`)

- **F2FS bug workaround**: Calls `should_skip_file_access_due_to_f2fs_bug()` before `lstat()`
- **`/linkerconfig` special case**: Returns hardcoded `S_IFDIR` (Android path that can't be
  stat'd but is accessible)
- **Error code fix**: Non-final non-directory components return `-ENOENT` instead of `-errno`
- **Removed initial root binding check**: No longer calls `substitute_binding_stat()` for
  the initial "/" component (was too aggressive)

---

## 17. Execve Handling (`execve/enter.c`, `execve/exit.c`)

### enter.c changes
- **`PROOT_UNBUNDLE_LOADER`**: Loader binary loaded from filesystem instead of embedded via
  `ld -b binary`
- **Loader permissions**: Tightened from `u+r,g+r,o+r,u+x,g+x,o+x` to `u+r,u+x`
- **`host_exe` tracking**: New field set to host path before detranslation
- **`host_exe_before_l2s` for exe**: Uses the host path saved before link2symlink resolution for `/proc/self/exe` computation, preventing `.l2s.` path leaks
- **Android library paths**: Adds `/system/lib` and `/system/lib64` to LD_LIBRARY_PATH
- **Recursive interpreter fix**: Gracefully handles ELF with nested interpreter

### exit.c changes
- **Stack alignment**: Uses `sizeof_word(tracee)` or 16 bytes on ARM64
- **`skip_proot_loader` support**: Returns early without transferring load script
- **Thumb mode fix**: Clears `PSR_T_BIT` on ARM EABI when leaving thumb mode
- **ARM64 `is_aarch32` detection**: Sets after execve based on ELF class

---

## 18. Seccomp BPF Configuration (`syscall/seccomp.c`)

Changes to proot's BPF syscall filter list (though the filter itself is disabled at runtime):

| Syscall | vendor/proot | Our version | Reason |
|---------|-------------|-------------|--------|
| `PR_execveat` | Not present | `FILTER_SYSEXIT` | execveat support |
| `PR_faccessat2` | `0` (no sysexit) | `FILTER_SYSEXIT` | Needs exit translation |
| `PR_ioctl` | Not present | `FILTER_SYSEXIT` (Android-only) | FICLONE fix |
| `PR_memfd_create` | Not present | `0` (Android-only) | Name blocking |
| `PR_statfs`/`PR_statfs64` | `0` | `FILTER_SYSEXIT` | tmpfs faking |
| `PR_statx` | `0` | `FILTER_SYSEXIT` | statx emulation |
| `PR_utime` | `0` | `FILTER_SYSEXIT` | ENOSYS retry |
| `PR_renameat2` | Present | Removed | Handled by seccomp handler |
| `PR_utimensat_time64` | Present | Removed | Not needed |

---

## 19. Resource Limits (`syscall/rlimit.c`)

- Changed `struct rlimit` to `struct rlimit64` for Y2038 safety
- Changed `prlimit()` to `prlimit64()`

---

## 20. Ptrace Emulation (`ptrace/ptrace.c`)

- **Removed `PTRACE_O_TRACESECCOMP` rejection**: vendor/proot returned `-EINVAL` when a
  ptracee requested seccomp tracing. Our version allows it — needed for debuggers like
  gdb running inside proot.
- **`stringify_ptrace()` signature fix**: Handles both glibc (`enum __ptrace_request`) and
  other libc (`int`)

---

## 21. Wait/Ptrace Events (`ptrace/wait.c`)

- **SIGSYS support**: New case sets `handled_by_proot_first = true` and suppression flag
- **SIGSYS suppression logic**: When suppressed, either restarts tracee immediately (new
  seccomp order) or synthesizes syscall-exit event for the ptracer (old seccomp order)
- **Chain integration**: After `update_wait_status()`, calls `chain_next_syscall()` on
  success instead of returning early

---

## 22. New Extensions

| Extension | Flag | Purpose |
|-----------|------|---------|
| `ashmem_memfd` | `--ashmem-memfd` | Emulates `memfd_create()` using Android ashmem |
| `hidden_files` | `-H` | Hides `.proot.*` files from guest |
| `fix_symlink_size` | `-L` | Corrects `lstat()` st_size for symlinks |
| `mountinfo` | Auto | Manages `/proc/mountinfo` content inside proot |
| `port_switch` | `-p` | Maps protected ports to higher ports |
| `sysvipc` | `--sysvipc` | System V IPC emulation (shmget, semget, msgget) |

### Expanded fake_id0

Split from a monolithic file into 17+ separate files (access.c, chmod.c, chown.c, etc.).
Adds socket faking, sendmsg faking, getsockopt faking, chroot support, statx support, and
SIGSYS handling for blocked ID-changing syscalls. Has `#ifdef USERLAND` sections for
running without root (Android).

### Modified link2symlink

- `USERLAND` mode with different prefix (`.proot.l2s.` vs `.l2s.`)
- `PROOT_L2S_DIR` support for custom storage directory
- `handle_linkat_from_proc_fd()` for Android's "deleted" file pattern
- F2FS bug integration
- 32-on-64 stat size fix
- `translated_path()` skip list includes `PR_readlink`/`PR_readlinkat` — prevents link2symlink from resolving its fake symlink chain for readlink syscalls, which would cause the kernel to `readlink()` a regular file instead of the actual symlink

Store layout and rules, as they work now (`link2symlink.c`; pr-cli's install-time code in `oci.rs`
(`move_into_l2s`, `add_l2s_name`, `rename_noreplace`) follows the same rule):

- Layout: `<rootfs>/.l2s` holds, per hard-linked file, an intermediate symlink
  `.l2s.<basename>NNNN` that points to the data file `.l2s.<basename>NNNN.CCCC`. Every name of
  the file is a symlink to the intermediate; `CCCC` is the link count that `stat` reports.
- Limits: groups `0001` to `9999` per basename, link count `0002` to `9999`. Past either limit
  `link()` fails with `EMLINK` and the source stays a regular file.
- Claiming a group: proot creates the intermediate as a symlink with `symlink()`, which is
  exclusive, then moves the data in with a no-replace `renameat2`. A taken intermediate or a
  stale data name (data without an intermediate) is skipped and the next group is tried; an
  existing file is never overwritten.
- Adding a name: the data file is renamed to the next count (no-replace), then the intermediate
  is re-pointed atomically: a `.new` symlink is created beside it and renamed over it.
- Rollback: if the destination symlink cannot be made (including a destination that already
  exists, `EEXIST`), the count is lowered again or, for a first link, the data moves back to the
  source name and the intermediate is removed.
- Lowering counts: only at the exit stage of a rename or unlink, after it succeeded and the name
  is gone or now a different file (compared by device and inode). The name is remembered at
  syscall entry in per-tracee state. `RENAME_EXCHANGE` is excluded. A failed
  `RENAME_NOREPLACE` or a rename of a name onto itself keeps the count; the last name removed
  deletes the intermediate and the data.
- Hard-linking a symlink that is not a store entry copies the symlink (same target); nothing
  enters the store.
- Errors are returned as the real errno. `EXDEV` and others used to be reported as `EPERM`.

Known limits:

- A user symlink whose target ends like a store name (`.l2s.<x>`) is treated as a store entry.
- Renaming and unlinking one name at the same time in two sessions can lower its count twice.
- A crash between steps can leave a `.new` temporary (removed at the next re-point of that
  intermediate) or a count one too high (the data is kept, never lost).
- Stores whose counts are already wrong from older builds are not repaired.

---

## 23. CLI (`cli/proot.h`, `cli/cli.c`)

- Version: `"5.4.0-pr"` (custom suffix)
- Removed: CARE tool, Python extension, `--mixed-mode`, `-n`/`--netcoop`
- Added: `--shm-helper` mode for SysV IPC, `PROOT_VERBOSE` env variable
- Auto-initialize mountinfo unless `PROOT_NO_MOUNTINFO` is set
- termux-exec error hint: Detects `libtermux-exec.so` in `LD_PRELOAD` and suggests unsetting

---

## 24. Build System (`GNUmakefile`)

- Removed CARE, Python, pkg-config dependencies
- `CC`, `STRIP`, `OBJCOPY` use `?=` (overridable from environment)
- `PROOT_UNBUNDLE_LOADER` option for external loader binary
- New object files: `tracee/seccomp.o`, `tracee/statx.o`, `path/f2fs-bug.o`, all new
  extensions, `tls-align.o`
- Loader naming changed from `.elf` to `.exe`
- Loader LDFLAGS added `--rosegment`
- New `loader-info.c` generation rule that extracts loader symbol addresses via `readelf`

---

## 25. Other File Changes

| File | Change |
|------|--------|
| `path/proc.c` | Disabled assertion that fails on some devices (termux #1679) |
| `path/temp.c` | Simplified readdir cleanup; `PROOT_TMP_DIR` fallback change |
| `path/path.c` | Removed `ALREADY_OPENED_FD` notification; saves host path to `tracee->host_exe_before_l2s` before `TRANSLATED_PATH` event |
| `loader/loader.c` | Removed GCC version check for `__builtin_unreachable()` |
| `loader/assembly-arm.h` | `bx` instead of `mov pc`; Thumb mode SYSCALL macro |
| `tracee/abi.h` | ARM64 ABI detection for 32-on-64 mode |
| `extension/kompat/kompat.c` | Relaxed statx flags check; removed renameat2 downgrade |
| `extension/extension.h` | New events: `SIGSYS_OCC`, `LINK2SYMLINK_RENAME`, `LINK2SYMLINK_UNLINK`, `STATX_SYSCALL` |

---

## 26. Architectural Summary

### Seccomp strategy inversion
- **vendor/proot**: Installs seccomp BPF for syscall tracing acceleration
- **Our version**: Disables proot's BPF, relies entirely on ptrace + reactive SIGSYS handling

### Always PTRACE_SYSCALL
Our version intercepts every syscall enter/exit via ptrace. This is slower but reliable
on Android where the zygote's filter is already present and conflicts with proot's.

### SIGSYS-as-syscall-path
Android's seccomp SIGSYS is treated as an alternative syscall entry point. Proot handles
the syscall translation in the SIGSYS handler the same way it would in normal ptrace
syscall-enter.

### POKEDATA workaround
For broken ARM64 kernels where `ptrace(PTRACE_POKEDATA)` silently fails, executes a `str`
instruction directly in the tracee's address space.

### Syscall number change workaround
When `PTRACE_SETREGSET(NT_ARM_SYSTEM_CALL)` fails (can't change syscall number), proot
makes the original syscall fail with invalid args and re-launches the translated syscall
via the chain mechanism.

### 32-bit ARM on ARM64
Full support for running 32-bit ARM binaries inside proot on aarch64, including correct
register layout mapping and dual-ABI syscall number tables.

---

## 27. Solved: openat/fstatat64 SIGSYS → ENOENT

### Problem

`vim --version` failed with "Error loading shared library libncursesw.so.6: Function not
implemented" when run from the app process (zygote seccomp active).

### Root cause

The zygote's seccomp filter occasionally blocks `openat` and `fstatat64` via SECCOMP_RET_TRAP
(SIGSYS). This happens when the openat path points to certain non-existent directories (e.g.
`/usr/lib/perl5/core_perl/CORE/`). Proot's SIGSYS handler had a `default:` case that returned
`-ENOSYS` for all unknown syscalls.

In musl's ldso (`dynlink.c`), `path_open()` calls `open()` for each search path. If `open()`
returns an error NOT in `{ENOENT, ENOTDIR, EACCES, ENAMETOOLONG}`, the function returns -2
which inhibits ALL further path search. ENOSYS is not in that safe list, so the entire library
search was aborted — even though the library existed at a later search path.

### Fix

Changed the SIGSYS `default:` handler to return `-ENOENT` for `PR_openat` and `PR_fstatat64`
instead of `-ENOSYS`. ENOENT IS in musl's safe list, so the ldso continues searching other
paths and successfully finds the library.

### Discovery method

A syscall tracer was temporarily added to `translate_syscall()` in `syscall/syscall.c` that
logs every syscall enter/exit with register values to `/data/data/id.or.oo.pr/cache/syscall-trace.txt`.
Combined with enhanced SIGSYS logging (register args + path via `read_string()`), this revealed
that `openat` for `/usr/lib/perl5/core_perl/CORE/libncursesw.so.6` was the failing call.

**Note**: The tracer must call `trace_log_syscall()` AFTER `fetch_regs()`, not before. On
aarch64, `SYSARG_1` and `SYSARG_RESULT` both map to `regs[0]` (x0). Before `fetch_regs()`,
the cached register values are stale from the previous syscall stage, producing misleading
data (e.g. AT_FDCWD=-100 shown as the "result" when it was actually the stale enter-stage arg).

---

## 28. Solved: lchown/utimensat ENOENT during dpkg unpack

### Problem

`apt-get install` on Debian failed during dpkg's unpack phase with:

```
error setting ownership of /usr/bin/perlthanks.dpkg-new: No such file or directory
error setting timestamp of /usr/bin/perlthanks.dpkg-new: No such file or directory
```

These are `.dpkg-new` files created by dpkg while unpacking a package archive. dpkg
uses `lchown()` to set file ownership and `utimensat()` to set timestamps on each
unpacked file. Both failed with ENOENT.

### Root cause — link2symlink interaction with Android SELinux

dpkg creates `.dpkg-new` files, then renames them over the real path once unpacked.
With `--link2symlink` enabled (required on Android — SELinux blocks real `link()`
outright), every `link()` call that dpkg makes goes through L2S and produces an L2S
symlink chain.

`translated_path()` in `link2symlink.c` has a `TRANSLATED_PATH` event handler that
dereferences L2S symlink chains: when a syscall touches a path that is an L2S symlink,
proot resolves the chain to give the kernel the actual `.l2s/` content file path.

For `lchown` and `utimensat`, this dereference causes the kernel to see a `.l2s/`
content path deep inside the app data directory. Android SELinux (`untrusted_app`
domain) returns ENOENT for `lchown`/`utimensat` on such paths — it is masquerading
EPERM as ENOENT to prevent information leakage.

dpkg treats EPERM as ignorable (can continue) but aborts on ENOENT, so the install
fails.

### Fix — three coordinated changes

**1. `link2symlink.c` — skip L2S dereferencing for chown/utimes syscalls**

Added `lchown`, `chown`, `fchown`, `fchownat`, `utimes`, `utimensat`, `futimesat`,
`utime` to the `translated_path()` exclusion list. When these syscalls touch an L2S
symlink, proot now passes the symlink path itself to the kernel rather than resolving
the chain. The kernel operates on the L2S symlink node (not the content file), avoiding
the deep-app-data path that Android SELinux blocks.

**2. `chown.c` (non-USERLAND) — cancel the chown syscall entirely**

Even with the L2S skip, Android SELinux still blocks `lchown` on the app data dir
with ENOENT. The fix replaces the `lchown` syscall with `getuid` in the ENTER phase
(`set_sysnum(tracee, PR_getuid)`), so the kernel executes `getuid` instead. The kernel
never attempts the ownership change at all.

```c
/* On Android the kernel (SELinux untrusted_app domain) returns ENOENT
 * (a masqueraded EPERM) for chown/lchown on files inside the app data
 * dir.  Fix: replace the syscall with getuid, which fake_id0 will
 * intercept in the EXIT phase and fake to return config->ruid (0). */
set_sysnum(tracee, PR_getuid);
```

**3. `fake_id0.c` — force getuid/void result to 0 in both USERLAND and non-USERLAND**

`getuid` returns the Android app UID (e.g. 10234) as the lchown return value. Callers
(dpkg, tar) see a non-zero result and report "Cannot change ownership". The fix: in
`handle_perm_err_exit_end`, force the result to 0 whenever the current syscall number
is `PR_getuid` or `PR_void` and the result is non-zero. Previously this block was
guarded by `#ifdef USERLAND`, so non-USERLAND builds did not zero it.

For `utimensat`/`utimes`/`futimesat`/`utime`, a separate EXIT handler in the
non-USERLAND code path turns EPERM, EACCES and ENOENT into 0 when `euid == 0`
(`utime_error_hidden()`), except ENOENT for an absolute path that does not exist on
the host (`utime_target_missing()`). `touch(1)` and Python's `Path.touch()` call
`utimensat` first and create the file only after that ENOENT; zeroing it made them
report success without creating anything. An L2S-converted symlink always exists on
the host, so the dpkg/tar case still gets 0. Other errors (EBADF, EINVAL, EROFS,
ENOTDIR...) pass through; until 2026-11 every error became 0, so `utimensat` with bad
flags or a closed fd reported success (fakeroot test 7).

### Files changed

| File | Change |
|------|--------|
| `extension/link2symlink/link2symlink.c` | Added chown+utimes variants to `translated_path()` exclusion list |
| `extension/fake_id0/chown.c` | non-USERLAND: replace lchown with `PR_getuid` via `set_sysnum` |
| `extension/fake_id0/fake_id0.c` | Removed `#ifdef USERLAND` guard from PR_getuid/PR_void result-zeroing; added non-USERLAND EXIT handler for utimes variants |

---

## 29. Solved: Hardcoded Package Name in Bind Mounts (`src/pr-cli/src/shared.rs`)

Discovered while building `rs.oo.or.id` (a fork of the `pr` engine with a different package name).

### Problem

`build_proot_args()` in `shared.rs` hardcoded `/data/data/id.or.oo.pr/cache` and
`/data/data/id.or.oo.pr` as the bind mount paths passed to proot's `--bind`. Any app
with a different Android package name (e.g. `id.or.oo.rs`) got `Permission denied`
warnings and the bind mounts silently failed.

### Impact on link2symlink

Alpine's `apk add` creates hard links via proot's `link2symlink` mechanism. The `.l2s/`
directory that stores the symlink targets is placed inside the app data directory. Without
the correct bind mount (pointing at the actual app's data dir), proot cannot resolve `.l2s`
symlinks — so binaries installed by `apk add gcc` appear installed (`ls -l /usr/bin/gcc`
shows them) but become invisible to the guest shell:

```
/bin/sh: gcc: not found
```

This was the **root cause of the "linker `cc` not found"** error when running `rustc` on
Alpine (previously misattributed to a missing `cc` symlink and documented as a known
Alpine-specific test failure).

### Fix

Derive `app_dir` dynamically from `APP_PREFIX` instead of hardcoding the package name:

```rust
let app_dir = Path::new(&prefix).parent().unwrap().parent().unwrap();
args.push(format!("--bind={}/cache", app_dir.display()));
args.push(format!("--bind={}", app_dir.display()));
```

`APP_PREFIX` is always `<app_data_dir>/files/usr`, so `.parent().parent()` gives
`<app_data_dir>` regardless of package name.

### Files changed

| File | Change |
|------|--------|
| `src/pr-cli/src/shared.rs` | `build_proot_args()`: derive `app_dir` from `APP_PREFIX` via `.parent().parent()` |

---

## 30. Solved: kernel auxv views expose the loader (Ubuntu 26.04 coreutils)

### Problem

Ubuntu 26.04 ships uutils coreutils 0.8 (`rust-coreutils`) as `/usr/bin/*`. Every
command failed with `coreutils: unknown program 'libproot-loader'`, which also broke
`dpkg --configure` (maintainer scripts call `mkdir`, `chmod`, `env`, ...).

The multicall binary picks the utility from `AT_EXECFN` unless its basename equals
argv[0]'s (`validation::binary_path`). It reads auxv with rustix, which uses
`prctl(PR_GET_AUXV)` and falls back to `/proc/self/auxv`. Both return the kernel's
saved copy, where `AT_EXECFN` is the path the kernel executed: proot's loader.

The loader rewrites auxv only on the initial stack (`AT_PHDR`, `AT_PHNUM`, `AT_ENTRY`,
`AT_BASE`, `AT_EXECFN`), and fake_id0 rewrites the ids there too. `getauxval()` reads
that copy, so most programs never noticed the kernel's views disagreeing on every
patched value, plus `AT_SYSINFO_EHDR`.

### Fix

`execve/exit.c` records the initial-stack auxv address in `LoadInfo.auxv_address`
before the load script moves the stack pointer. The new built-in `auxv` extension
serves that copy from both kernel views:

- `open`/`openat` of the caller's own `/proc/<pid>/auxv` (its pid, or its thread-group
  leader's for `/proc/self` from a thread) is redirected to a temp file holding its stack
  auxv. Other processes keep the kernel's view: looking up another tracee with
  `get_tracee()` would free that tracee's per-syscall memory.
- On `prctl(PR_GET_AUXV)` exit, the buffer is overwritten with the stack auxv,
  zero-padded; the result (the kernel's copy size) is kept.

### Files changed

| File | Change |
|------|--------|
| `execve/execve.h` | `LoadInfo.auxv_address` |
| `execve/exit.c` | Record it at execve exit |
| `extension/auxv/auxv.c` | New extension: `/proc/<pid>/auxv` and `PR_GET_AUXV` |
| `extension/extension.h`, `cli/cli.c`, `GNUmakefile` | Declare, always enable, build it |

The integration test "auxv views match the stack" compares every record of both
views with `getauxval()`.

---

## 31. Solved: SO_PEERCRED for peers in another PRoot session

### Problem

fake_id0's `getsockopt(SO_PEERCRED)` exit handler replaced the peer's uid/gid with fake ids only
when the peer pid was a tracee of the same PRoot. A server started from one `pr-cli login`
session (or by the host side) and a client in another session saw each other with the real
app uid while their own `getuid()` reported 0. Programs that authenticate a Unix-socket peer by
comparing the two rejected each other: an agent's discovery (Hermes, in our tests) reported
`unsafe_control_peer` for a gateway started from another terminal session.

### Fix

`extension/fake_id0/getsockopt.c`: when the peer is not our tracee, a uid/gid equal to PRoot's
real uid/gid is reported as this tracee's fake euid/egid, the same rule that makes files owned by
the real user appear owned by root. Peers running as any other uid are reported unchanged.

Verified in the Alpine arm64 VM: a server outside PRoot and a client inside it now agree
(`peer_uid=0`, was 1000); integration suite 39/39.

---

## 32. Solved: fake-root chroot aborted PRoot

### Problem

`chroot` into an existing directory under `--change-id=0:0` killed the whole session:

```
./path/path.c:551: ... compare_paths2(...): assertion "length1 > 0" failed
proot warning: signal 6 received from process ...
```

`handle_chroot_exit_end()` (`extension/fake_id0/chroot.c`) runs after the kernel
returns `EPERM`. On that ptrace path it read the guest path into `path`, not
`path_guest`, then compared the uninitialized `path_guest` against every binding.
The SIGSYS path (where seccomp blocks `chroot`, as on Android) fills `path_guest`
earlier and was not affected. The same function also ignored a failing `realpath()`
and went on to `stat()` an uninitialized buffer. On the SIGSYS path the kernel never
sees the call, so a missing target reached `realpath()` and the result was decided by
stack contents. Upstream termux-proot has both.

### Fix

Read the guest path into `path_guest`, return `read_path()`'s status, and return
`-errno` when `realpath()` fails.

### Files changed

| File | Change |
|------|--------|
| `extension/fake_id0/chroot.c` | Guest path buffer, `read_path()` status, `realpath()` check |
| `src/proot-integration-test/src/chroot.rs`, `main.rs` | New `chroot` suite |
| `src/pr-cli/src/cmd_test.rs` | `pr-cli test` runs the `chroot` suite |

---

## 33. Build warnings

`scripts/build.sh --arch=arm64` reported 27 compiler warnings. Most were noise, a few were bugs:

- `extension/fake_id0/helper_functions.c`: an unbraced `else` made `emulated_gid` always
  the effective gid in the permission check, also when `uses_real` asked for the real one
  (USERLAND builds only).
- `extension/port_switch/port_switch.c` (`-p`, never passed by pr-cli): `sizeof` of a
  pointer instead of the struct it points to, and a repeated condition that left a direct
  IPv6 `sendto` (not via `socketcall`) unrewritten. It now writes back only the port, so it
  never writes past a sockaddr shorter than the struct or past the socketcall argument block.
- `extension/fake_id0/chroot.c`: the ignored `realpath()` result (section 32).
- `src/proot/lib/talloc/replace.h` (our stub config for the vendored talloc) lacked the
  defines a configured build has, so talloc fell back to `va_copy` as plain assignment and
  compiled without its constructor, which randomizes the chunk magic from `AT_RANDOM`. It
  now defines `HAVE_VA_COPY`, `HAVE_CONSTRUCTOR_ATTRIBUTE`, `HAVE_SYS_AUXV_H` and
  `HAVE_GETAUXVAL`.
- `scripts/build.sh` reused `build/sysroot/<arch>/usr/lib/libtalloc.a` whenever it existed,
  so a `replace.h` change only applied after deleting it by hand. It now rebuilds the
  library when `replace.h`, `talloc.c` or `talloc.h` is newer.

The rest were unused variables, sign comparisons and an always-true `else if`. Eight
warnings are left as upstream has them:

| Warning | Where | Why it stays |
|---------|-------|--------------|
| `talloc_autofree_context` deprecated (x4) | `execve/enter.c`, `path/glue.c`, `path/temp.c` | The context is freed at exit, and its destructors remove PRoot's temp files and directories (`path/temp.c`); a replacement would reimplement the same `atexit` cleanup |
| `mktemp` deprecated (x2) | `syscall/socket.c`, `extension/sysvipc/sysvipc_shm.c` | Both need a name to `bind()` a Unix socket to, not an open file; `bind()` fails with `EADDRINUSE` if the name appears first, so the race is at worst a failed bind |
| inline asm clobbers SP/PC (x2) | `loader/loader.c` | The asm sets SP and branches to the entry point without returning, so the clobbers have no effect |

Not fixed here: when link2symlink is off, the seccomp `PR_linkat` fallback
(`tracee/seccomp.c`) emulated `linkat` with a rename, so the source name disappeared and
`AT_SYMLINK_FOLLOW` was ignored. Fixed in section 34.

### Follow-ups, not urgent

- **Loader clobbers:** dropping `"sp"` from `BRANCH` in `loader/assembly-arm64.h`, and
  `"sp"`, `"pc"` in `loader/assembly-arm.h`, removes both inline-asm warnings. The asm never
  returns (`__builtin_unreachable()` follows), and with NDK r27c both loaders and `proot`
  came out byte-identical. proot-me and termux-proot still have the clobbers.
- **CI toolchain:** CI installs NDK r27c (27.2.12479018) with `sdkmanager`, links it as
  `build/ndk/android-ndk-r27c` (where both `.cargo/config.toml` files point, by relative path),
  and builds proot and the Rust binaries with it, the same NDK `scripts/build.sh` defaults to and the
  committed binaries are built with. Until 2026-11 CI used the runner's newest NDK
  (`$ANDROID_NDK_LATEST_HOME`, 30.x).

---

## 34. fake_id0 owner rule, chown errors, blocked linkat

### Owner of the real user's files

fake_id0 shows files owned by the real (app) uid/gid as owned by the caller's fake ids. The
rule was copied in five places (`stat.c` twice, statx, the USERLAND fstat path in
`fake_id0.c`, and the `SO_PEERCRED` peer case in `getsockopt.c`), and a copy drifting is how
the statx gid bug happened. `fake_owner_uid()` / `fake_owner_gid()` in
`extension/fake_id0/config.h` now hold it.

The files mapped to the saved ids (`suid`/`sgid`) while `SO_PEERCRED` used the effective
ones. Both now use `euid`/`egid`: the kernel gives new files the effective (fs) ids, and
programs check ownership with `st_uid == geteuid()` (git `safe.directory`, ssh
`StrictModes`). The two only differ while a process has dropped its effective ids, as
`seteuid(1000)` with saved uid 0 does.

### chown errors

On Android the non-USERLAND chown handler replaces every chown with `getuid`, because SELinux
returns a masqueraded `ENOENT` for chown in the app data dir and dpkg aborts on it (commit
27a1fd1). That also made chown of a missing path, through a dangling symlink, or of a closed
fd succeed. The handler now checks the target first (`fstatat` on the translated path,
honouring `lchown` and `AT_SYMLINK_NOFOLLOW`; `/proc/<pid>/fd/<n>` for `fchown` and
`AT_EMPTY_PATH`). Only an existing target is faked; otherwise the real syscall runs and
returns the real error.

### Blocked linkat

When a seccomp filter traps `linkat` (link2symlink off), the SIGSYS handler in
`tracee/seccomp.c` emulated it with `renameat`, or a copy and `unlink` on `EXDEV`/`EACCES`:
the source name disappeared, `AT_SYMLINK_FOLLOW` was ignored and short writes were dropped. It
now fails with `EPERM`, what a filesystem without hard links returns and what `cp`, git and
dpkg handle. With link2symlink on (pr-cli always), proot rewrites `linkat` at syscall entry,
before the kernel's seccomp check (Linux 4.8+), so this path is not reached.

### Files changed

| File | Change |
|------|--------|
| `extension/fake_id0/config.h` | `fake_owner_uid()`, `fake_owner_gid()` |
| `extension/fake_id0/stat.c`, `fake_id0.c`, `getsockopt.c` | Use them; effective ids |
| `extension/fake_id0/chown.c` | Fake only an existing target |
| `tracee/seccomp.c` | Blocked `linkat` fails with `EPERM` |
| `src/proot-integration-test/src/fakeroot.rs` | New `fakeroot` suite |

---

## 35. The app's cache group maps to the fake group

Android gives every app a cache group (`multiuser_get_cache_gid`: app id - 10000 + 20000,
`u0_a515_cache` = 20515 for uid 10515), and the app's cache dir is setgid to it. pr-cli bound
that dir at `/tmp` (until 2026-11, when each container got its own `<rootfs>/tmp`), so every
file created there carried gid 20515, which the owner rule did not map: `ls -l /tmp` showed
`root 20515` in a fake-root session.

At initialization fake_id0 computes the cache gid from the real uid and keeps it in
`Config.app_cache_gid` only if PRoot's process is in that group (an app process is; `run-as`,
the VM and desktop Linux are not, and get `(gid_t) -1`). `fake_owner_gid()` maps it like the
real gid, so stat, statx and the USERLAND fstat path show the fake group. (`SO_PEERCRED` uses the
same helper, but a peer's primary gid is never the cache gid.)

## 36. Exit status when the program is killed by a signal

`event_loop()` returns `last_exit_status`, set only when a tracee exits normally
(`WIFEXITED`). When the program proot started was killed by a signal, the status stayed at
whatever process had last exited normally, or -1 (exit 255) if none had: a gateway killed with
SIGKILL, or by Android's low-memory killer, ended its session with "exit 0". Upstream proot and
Termux's do the same.

The tracee that carries `killall_on_exit` (the one proot started, with `--kill-on-exit`, which
pr-cli always passes; the flag is not inherited by children) now sets
`last_exit_status = 128 + WTERMSIG` when a signal ends it, as a shell reports it. The other
tracees, which `kill_all_tracees()` then SIGKILLs, do not change it, so a clean exit with
processes left behind stays 0. The `exit` suite (integration-tests.md) covers the four cases.

## 37. A separate environment for the started program (`--guest-env-fd`)

Upstream proot, Termux's and ours started the first program with `execvp`, so it inherited
proot's own environment: the `PROOT_*` settings (`PROOT_LOADER`, `PROOT_TMP_DIR`,
`PROOT_L2S_DIR`, `PROOT_NO_SECCOMP`) reached the guest, and a caller had to mix guest variables
into proot's environment (container engine A1, `docs/plans/container-engine-a1.md`).

`--guest-env-fd=<fd>` (`cli/proot.c`) reads NUL-terminated `NAME=VALUE` entries from the
descriptor while options are parsed, at most 256 KiB, the last one ending with NUL, and closes
it. `launch_process()` (`tracee/event.c`) then starts the program with
`execve(tracee->exe, argv, tracee->guest_env)`. proot keeps its own environment and reads its
settings from it, as before; the loader only steps over the environment block on the stack.
Without the option the program still inherits proot's environment, so `pr-cli login` is
unchanged. `pr-cli launch` uses it (`docs/plans/container-engine-m2.md`, step 3).

## 38. Tracees die with the tracer (`PTRACE_O_EXITKILL`)

Upstream proot, Termux's and ours set `TRACESYSGOOD`, `TRACEFORK`, `TRACEVFORK`,
`TRACEVFORKDONE`, `TRACEEXEC`, `TRACECLONE` and `TRACEEXIT` (and `TRACESECCOMP` where it works),
never `EXITKILL`. `--kill-on-exit` ends the remaining tracees only when proot gets to run its own
exit path. When proot itself was killed (SIGKILL from the app's End escalation, a crash, the
low-memory killer choosing it), the kernel detached its tracees and they kept running, untraced,
reparented to init: no path translation, no fake root, no SIGSYS handling, and no longer the
app's descendants. The container engine's C1 probe saw nginx keep serving that way after its
proot was SIGKILLed (`docs/plans/container-engine-c1.md`, request 015).

`default_ptrace_options` (`tracee/event.c`) now includes `PTRACE_O_EXITKILL` (Linux 3.8; defined
in `compat.h` for older headers), so the kernel SIGKILLs every tracee when proot dies. The options
are copied to every auto-attached child, so the whole tree is covered. A guest's own `ptrace`
is emulated (`ptrace/ptrace.c` keeps its options in `as_ptracee.options`) and never reaches the
kernel, so a guest cannot clear the option. proot's orderly exit is unchanged: it still waits
for, or with `--kill-on-exit` kills, the remaining tracees itself. The `exit` suite's fifth case
covers it.

## 39. A descriptor kept in proot only (`--lease-fd`)

pr-cli holds a container's directory lock (`flock`, shared) for as long as a session or a
container runs, so `remove`, `reset`, `rename` and `restore` refuse a container in use
(`docs/design/container-engine-m3b.md`). `login` and `launch` exec proot, so the lock has to
cross that exec without reaching the guest: a descriptor without close-on-exec stays open in
proot, but also in the first tracee and everything it starts.

`--lease-fd=<fd>` (`cli/proot.c`) checks that the descriptor is open and sets `FD_CLOEXEC` on
it while options are parsed. `launch_process()` (`tracee/event.c`) starts the first tracee with
fork and execve, so the descriptor closes in the tracee at that execve and stays open in proot,
which never execs again. The option may be repeated. Nothing else reads the descriptor; a lock
held through it is released when proot exits, and `PTRACE_O_EXITKILL` (§38) ends the tracees at
the same moment. The `exit` suite's sixth and seventh cases cover it.
