# Container Engine Exploration for pr

This report explores the smallest useful evolution of `oonid/pr` for application-oriented OCI
workloads. It incorporates the follow-up review. Sections 2–7 and 11 retain the original
source inventory and comparisons. Sections 8–15 give the revised design and research sequence.

- **Source basis:** original pr inventory at `baf4672` (2026-11-29), with targeted checks of the
  working sources at `9af9c36` during the follow-up. Consumers were read at hr `549c413` and rs
  `049660f`. Appendix A records the external baselines. [Progress](#progress) records changes
  since, checked against `main` at `4ee2873` (2026-12-12).
- **Method:** source reading and public image metadata review. Device observations in the
  inventory come from existing project records. The follow-up experiments are proposals
  requiring separate agreement.

## How to read this report

| Classification | Meaning |
|----------------|---------|
| **CONFIRMED** | Existing evidence is sufficient for the stated scope |
| **NEEDS RESEARCH** | Additional source-level investigation is needed |
| **NEEDS TEST** | A device experiment is needed |
| **DECISION** | A product or architectural choice remains open |
| **DEFER** | Outside the initial scope |

The source inventory also uses **doc** for documented claims, **impl** for implemented code,
**test** for existing automated tests and **device** for recorded Android runs. Strategy labels
such as **REUSE**, **EXTEND**, **BORROW** and **EXPERIMENT** describe what could be done with that
evidence. `path:line` references in the source inventory refer to its original baseline.

## Progress

The exploration lives on `explore/container-engine`, its own trunk. `main` is only read
from: it is merged into the trunk at milestone boundaries, never the other way. Each
milestone is a short branch from the trunk with a pull request back into it, merged once its
evidence holds, before the next milestone starts. Each milestone pull request updates its row
below, its row in §13 and the review items it settles in §15. Whether and how the trunk reaches
`main` is decided after M4.

| Step | Status | Evidence |
|------|--------|----------|
| Report | Done, 2026-11-30 | This document, `118697f` |
| Trunk | Done, 2026-12-12 | `main` merged at `4ee2873`; CI runs on pull requests into `explore/**` |
| M0 — feasibility and decisions | Done 2026-12-12: A0 and follow-ups run (requests 005, 006), A1 decisions agreed | `docs/plans/container-engine-m0.md` § Results: Ubuntu, BusyBox, Alpine, Python, Node and nginx pass; Redis fails because login's default binds fill the guest's `/data`; PostgreSQL fails at `shmget` (ENOSYS, pr-cli does not pass `--sysvipc`); End and force stop leave no survivors; `--isolated` removes the `/data` walk, then Redis stops at `setpriv`'s capability call under fake root; port 80 binds but 1023 does not; Node's JIT works in the app |
| M1 — capture config at install | Partly done on `main` | Install inspection and image provenance, `fee584f` and `4ee2873`; see below |
| A1 — direct launch harness | Done 2026-12-13 (requests 007–009) | `docs/plans/container-engine-a1.md` § A1 outcome: direct launch (explicit argv, cwd, env) matches `login --isolated` for BusyBox (canonical prefix), Python and nginx with no binds; scratch and distroless run without a shell; no app marker readable; proot's `PROOT_*` variables reach the guest. Found: hard-linked programs fail with the app's `/data/user/0` prefix (#78, fixed on `main` by PR #81, checked in requests 010–011); setpriv-style privilege drops need capability tracking in fake root; PostgreSQL stops at `shmget` (ENOSYS, ENOSPC with `--sysvipc`) |
| M2 — structured foreground launch | Done 2026-12-14 (PRs #85–#88; requests 012–014) | `docs/design/container-engine-m2.md`, `docs/plans/container-engine-m2.md` § Request 014: `pr-cli launch` (hidden) starts an OCI container's program from its image config without a shell, with the guest-only environment (proot `--guest-env-fd`; no `PROOT_*` in the guest), typed failures and bind kinds; BusyBox, Python, nginx (entrypoint, SIGQUIT) and distroless pass on the device in the app context; the app's Test stays 91/91. Open after M2: §12 of the design |
| C1 — lifecycle observation probe | Done 2026-12-20 (requests 015 and 016): containers live as long as the app process; a killed tracer leaves its guests running untraced | `docs/plans/container-engine-c1.md` |
| M3a — supervised lifecycle | Done 2026-12-20 (PRs #90–#92, #94, #97; requests 026 and 027): proot `PTRACE_O_EXITKILL`, runtime records and reconcile, a supervisor in `:session-core` with stop policy, logs and the foreground service; on the device every §12 check of its design passed and Test stayed 92/92 | `docs/plans/container-engine-m3.md` |
| M3b — locks, exec and races | Done 2026-12-29 (PRs #98–#100, #102; requests 028, 051, 055): run leases held by the tracer, so a running container cannot be removed (a killed tracer's container is removable within 48 ms); `exec` beside a managed main, holding its own lease, ended before the main on stop and drained when the main ends; an app killed mid-exec leaves both interrupted; no start passes while an install's marker exists (343 of 343 refused); Test 94/94 | `docs/design/container-engine-m3b.md`, `docs/plans/container-engine-m3b.md` |
| M4 — embed with a consumer | In progress: design proposed 2027-01-01 (hr gateway over the supervisor, `launch --volume`, live output, experiment E) | `docs/design/container-engine-m4.md` |
| M5–M7 | Not started | §13 |

**Install inspection on `main`.** `pr-cli inspect-install <alias> --json` is read-only. It
reports `ready`, `busy`, `interrupted` or `absent` for an alias across the OCI and legacy
layouts, with JSON schema version 1, and returns `INVALID_ALIAS` or
`INSTALL_INSPECTION_FAILED` with a nonzero exit status on failure
(`src/pr-cli/src/inspect_install.rs`). For an OCI install it also returns the normalized
reference, the selected architecture and the recorded provenance. An OCI install now records
in `containers/<alias>/manifest.json` (`OciInstallProvenance`, `install_model.rs`):

- `manifest_digest`: the selected platform manifest, computed from the bytes received and
  checked against the pin when the reference is pinned;
- `index_digest`: the top-level index, when the reference resolved through one;
- `os` and `variant`: from the image config, falling back to the selected index entry;
- `config_digest`: the image config blob, whose bytes were checked against it (since M2's
  first step; absent in older records).

The config bytes themselves are kept unchanged beside the record, in
`containers/<alias>/config.json`, written before the record. `inspect-install --json` reports
`config_digest` inside `provenance`. Containers installed before have no `config.json`.

Records written before this change have no `provenance` field and read as unknown. The
record survives a tag move and `clear-cache` (`oci_provenance_survives_tag_change_and_cache_clear`).
This settles part of §8.2 (pr owns installed/partial/busy inspection and records the verified
digest and platform) and of the `inspect` gap in §5, for install state only.

**Still open for M1** against the §8.7 decision: the ordered layer descriptors and sizes, media
types, the requested platform, and the raw index and manifest bytes. The image defaults a launch
needs (`Entrypoint`, `Cmd`, `Env`, `WorkingDir`, `User`, `StopSignal`, `ExposedPorts`) are in
the kept `config.json`; M2's launch parses them there (`docs/design/container-engine-m2.md` §3).
The installer itself still parses only `os`, `architecture` and `variant`. Schema version 1 was settled before the M0
pilot data that §13 asked for; later fields must extend it compatibly or raise the version.

## 1. Executive summary

- **DECISION** — Start with embedded applications and a standalone service. Preserve interactive
  distribution install and login. The smallest useful addition is a reusable structured launch
  for a trusted, digest-identified OCI install, with a writable rootfs, explicit guest config and
  the existing Android session supervisor. The hr gateway is the first consumer candidate. rs
  can keep using its lightweight launcher. [Use cases and ownership](#8-use-cases-profiles-and-domain-model)
- **CONFIRMED** — Today's installer prepares a distribution and today's login uses a shell.
  PRoot already has a direct first-tracee path. **NEEDS TEST** — Validate minimal binds, a
  separated first-guest environment and shell-free ELF launch on a modern APK. Use stock
  devices to test identity, SysV IPC, ports and child-process recovery before promising
  compatibility. [Launch evidence and risks](#10-launch-security-networking-and-capabilities)
- **DECISION** — Keep persistent configuration in Rust and runtime observations in Kotlin,
  with shared lock protocols. A container owns a filesystem and configuration across runs.
  A terminal, main command and auxiliary command each have their own tracer. Recovery
  reports what was observed and can leave an exit outcome unknown. [Lifecycle and coordination](#9-ownership-concurrency-and-lifecycle)
- **DEFER** — Move a durable offline image store, a management UI and multi-service orchestration
  behind evidence from real workloads. Keep gVisor independent. Continue in `oonid/pr` and defer
  `oonid/cr`. Demonstrated reuse and a clear release boundary could justify extraction with
  one backend. [Roadmap and extraction](#13-revised-milestone-roadmap)

---

## 2. The brief's hypotheses: confirmed, changed, rejected

| # | Hypothesis (brief section) | Verdict | Evidence |
|---|----------------------------|---------|----------|
| 1 | pr has native OCI installation with registry, manifest, index and layer handling (§1) | **Confirmed** | impl+test+device. `src/pr-cli/src/install.rs:522-603`, `oci.rs:196-235`. Catalog images install from OCI references (`catalog.rs:7-52`); the app's Test passes 91/91 on Alpine and Ubuntu 26.04, Android 17, 2026-11-29 (docs/integration-tests.md) |
| 2 | pr has image digest verification and layer caching (§1, §6) | **Changed** | Verification: a pinned manifest, an index-selected manifest, the config (capped at 1 MiB) and every layer are checked, and cached blobs are hashed again before reuse (`install.rs:347-483, 695-723`; `oci.rs:503-575`). Caching: only compressed blobs in `var/lib/pr/dlcache/sha256_<hex>` (`oci.rs:274-290`, `shared.rs:349`). Every install fetches the manifest online (`install.rs:787`). Cleanup is `clear-cache`, which deletes every file in the cache (`commands_extra.rs:197-240`) |
| 3 | Writable rootfs materialization (§1) | **Confirmed, with a caveat** | Each container gets a full extraction. Hard links become link2symlink chains whose symlinks hold **absolute host paths** (docs/android-apk-architecture.md "Hard links in images"), so a rootfs cannot be moved or copied as plain files. `rename` refuses OCI containers for this reason (`commands_extra.rs:427-438`) |
| 4 | OCI path `containers/<alias>/rootfs/`, legacy path `installed-rootfs/<distro>/` (§5) | **Confirmed** | `shared.rs:258-295`; docs/android-apk-architecture.md "OCI Container Paths vs Legacy Plugin Paths". The legacy directory is named by alias, and is used only when a plugin file `etc/pr/<alias>.sh` exists |
| 5 | pr has session and process lifecycle management (§1) | **Confirmed, placed elsewhere** | In `android/session-core` (Kotlin). pr-cli knows nothing about running containers |
| 6 | Engine, stores, lifecycle and runtime concerns (§12 of the brief) | **Changed** | Keep persistent storage/launch planning in Rust and supervision within the Android app. Process termination must be observed independently of the app lifecycle (§9) |
| 7 | `trait Runtime { create, start, exec, stop, delete, state, capabilities }` (§12) | **Rejected for now** (DEFER) | There is one runtime. `create` and `delete` are storage operations; `start`, `stop` and `state` are supervision, which lives in Kotlin. Capabilities as data: yes (EXTEND) |
| 8 | `exec` might join a running environment (§8) | **Rejected for PRoot** | A new process cannot be attached to a running proot tracer, so `exec` is a second proot instance on the same rootfs. That instance has its own tracee set and fake-id state (and its own SysV IPC state if enabled). This is what hr already does (`HermesCommand.kt`) |
| 9 | OCI `process.user` → PRoot credential virtualization (§7) | **Changed** | pr always passes `--change-id=0:0` (`shared.rs:559`), and pr's fake_id0 build keeps no per-file ownership (docs/important-notes.md "Login user: home only, always fake root"). Only an emulated uid is possible (EXPERIMENT), never a real one |
| 10 | OCI mounts → bind mappings (§7) | **Confirmed, with limits** | Binds are path translation only: no read-only, no tmpfs, no mount options. The default login also binds the whole app data directory (`shared.rs:463-505`) |
| 11 | PRoot uses the app's network environment (§9 of the brief) | **Confirmed** | Host sockets and loopback are shared. hr checks whether the gateway endpoint already answers (hr design §7). Low-port binding and remapping need APK-context results (§10.3) |
| 12 | "Is full rootfs copying initially sufficient?" (§6) | **Confirmed as extraction, not copying** | Create each container by applying the cached layers again. Copying an existing rootfs would break its absolute `.l2s` links |
| 13 | Avoid a snapshotter unless necessary (§6) | **Confirmed** | Apps cannot mount (`mount`, `umount2` and `chroot` are in the app seccomp blocklist: `vendor/bionic/libc/SECCOMP_BLOCKLIST_APP.TXT`). `link()` is denied (docs/android-apk-architecture.md), and `/dev/fuse` is not open to apps on stock Android (general platform knowledge, not tested here). No cheap way to share files exists below a proot-level union filesystem |
| 14 | gVisor is a separate track (§11 of the brief) | **Confirmed** | Upstream `runsc` uses namespace and chroot setup that the studied APK context blocks. The fork skips that setup and its recorded Termux runs all fail. The guest permission error has a source-based explanation to verify (§6.11, §12 F) |
| 15 | PRoot-Distro now pulls OCI images and handles Dockerfiles (§10.1) | **Confirmed, and more** | It is now a Python rewrite with an image cache, `run`, `ps`/`kill`, `--detach`, Dockerfile `build` and `push`, and about 1,500 test functions. On Android it runs inside Termux, including Termux's Google Play build (targetSdk 37), which packages it with proot's loader in `nativeLibraryDir` (§6.1, §11.2) |
| 16 | Doki has a PRoot backend for Android (§10.3) | **Changed** | Runs under Termux. Its PRoot runner reports pause and stats support it does not provide (§6.4) |
| 17 | box offers Docker-like lifecycle management (§10.6) | **Changed** | A 1,108-line shell script with no OCI support, no tests and no port publishing. The first container of an image runs directly on the shared image directory |

---

## 3. Current architecture of pr (deliverable 1)

### 3.1 Components and processes

```text
App process (untrusted_app, targetSdk 35, zygote seccomp filter)
 ├─ :app            Compose UI: container list, terminal, DistroOperations (install/remove/test)
 ├─ :session-core   SessionManager, ManagedSession, SessionService (foreground service, specialUse),
 │                  ProotSessionFactory (terminal), CommandSessionFactory (headless command),
 │                  PrCliCommand + ProcessRunner, ProotProcesses (/proc scan), PrBootstrap
 └─ :proot-engine   ProotHost, ProotLauncher, PtyNative (libptyjni.so)
        │  fork with a PTY (setsid) or ProcessBuilder
        ▼
pr-cli  (libpr-cli.so, Rust)  install | login | remove | list | backup | restore | rename | reset | copy | test | clear-cache
        │  login: exec() — the pid the app forked becomes proot
        ▼
proot   (libproot.so, C; loader libproot-loader.so for W^X)  ptrace tracer, fake_id0, link2symlink
        │  ptrace
        ▼
guest processes (tracees) — real uid = the app's uid
```

- All three executables live in `nativeLibraryDir`, where SELinux allows `execve`. proot runs
  guest binaries through `PROOT_LOADER` (docs/targetsdk35-compatibility.md).
- `pr-cli login` replaces itself with proot (`src/pr-cli/src/login.rs:303`). The pid that
  `ProotLauncher` forked is therefore the tracer, which is what `ProotProcesses` scans.

### 3.2 On-disk layout

```text
files/usr/                                   APP_PREFIX
  bin/pr-cli, bin/proot                      links into nativeLibraryDir (NativeLinks)
  etc/pr/<alias>.sh, <alias>.override.sh     plugin files (legacy installs)
  var/lib/pr/
    containers/.<alias>.pr-cli-installing    marker held with flock while install/remove runs
    containers/<alias>/manifest.json         OciInstallMetadata (the container record)
    containers/<alias>/rootfs/               writable rootfs; .l2s/ hard-link store; tmp/
    installed-rootfs/<alias>/                legacy plugin rootfs (same marker scheme)
    dlcache/sha256_<hex>                     layer blobs, compressed, named by digest
    dlcache/<16 hex>-<name>                  plugin rootfs archives, named by URL hash
cache/                                       PROOT_TMP_DIR (proot's temp files, SIGSYS log)
```

### 3.3 The image path, item by item (brief §5)

| Concern | What pr does | Level |
|---------|--------------|-------|
| Reference resolution | `name[:tag]` or `name[:tag]@sha256:<64 hex>`. Docker Hub defaults (`registry-1.docker.io`, `library/`). A first segment containing `.` or `:`, or `localhost`, is a registry host. With a digest the tag is dropped (`install.rs:135-230`; input classification in `source_parse.rs`) | impl+test |
| Registry authentication | Anonymous Bearer token from the `WWW-Authenticate` challenge; a fresh token is fetched once after a 401 during long pulls (`oci.rs:332-392, 425-492`; `install.rs:347-421`). No credentials, no Basic scheme, no credential store, so private images are not supported | impl+test |
| Manifest and index | Accepts the OCI index, the Docker manifest list, the OCI manifest and the Docker v2 manifest. Only `schemaVersion` 2 (`install.rs:351-358, 576-586`) | impl+test |
| Platform selection | Index entries are scored by architecture and variant; a single manifest without a platform is accepted (`oci.rs:196-235`). The config's architecture is then checked, and a mismatch is refused before any layer is downloaded (`install.rs:492-520`; commit `57df62d`) | impl+test. docs/plans/install-from-app.md plans a phone check of the refusal; the docs read do not record its result |
| Blob download | One HTTP client: 30 s to connect, 60 s stall limit, 4 attempts with a growing delay. Data goes to `.partial` and is renamed only when its digest matches (`oci.rs:299-310, 425-575`) | impl+test; README describes slow-network behaviour |
| Blob caching | `dlcache/sha256_<hex>`, hashed again before reuse (`install.rs:705-713`). The same directory holds plugin archives. No index, no reference counts | impl+test |
| Digest verification | Pinned manifest, index-selected manifest, config, every layer (`install.rs:405-412, 469-474`; `oci.rs:561-568`) | impl+test |
| Layer extraction | gzip (several members, `oci.rs:589`), xz and plain tar. bzip2 and zstd are refused (`oci.rs:584-599`). Paths are sanitized and kept inside the rootfs; entries under `/.l2s` are ignored (`oci.rs:601-702, 924-986`) | impl+test |
| Whiteouts | `.wh.<name>` and the opaque `.wh..wh..opq`. Other aufs metadata names and `.`/`..` targets are ignored. A change of file type replaces the old path (`oci.rs:988-1064`; commit `32f1d1b`) | impl+test |
| Hard links | Stored once as link2symlink chains in `<rootfs>/.l2s` (`oci.rs:718-912`). A fresh Ubuntu takes about 130 MB instead of about 1.2 GB (README) | impl+test+device (hardlink suite, 10 tests, in the 91/91 run) |
| Post-install setup | `resolv.conf` from the active network's DNS, `hosts`, `environment`, Android uid/gid entries in `passwd`/`group`, fake `/proc` files (`install.rs:1158-1458`). OCI installs skip the per-distribution hook (`write_config_files(&rootfs, None)`, `install.rs:831`). A rootfs without `/etc` is refused (`install.rs:827-829`) | impl+test |
| Installation metadata | `containers/<alias>/manifest.json` = `install_name`, `source_kind`, `original_source_reference`, `normalized_source_reference`, `selected_architecture`, `created_at` (`install_model.rs:137-163`). No digests, no config. Since `fee584f` it also records manifest and index digests, OS and variant; still no config ([Progress](#progress)). `InstallDescriptor`/`InstallSource` (`install_model.rs:7-135`) are re-exported (`lib.rs:17`) but unused | impl+test |
| Partial installs | A marker file plus `flock` tells "busy" from "interrupted"; a later install or remove takes over and deletes the leftovers (`install_marker.rs`; `install.rs:605-693`). The app removes a cancelled install by alias (`DistroOperations.kt`). *(branch only)* The branch also cleans up a cancelled custom install without an alias | impl+test |

### 3.4 The execution path

`pr-cli login <alias> [--user U] [--isolated] [--no-link2symlink] [--custom-bind host:guest]... [-- cmd...]`
(`main.rs:39-51`, `login.rs:194-305`):

- **Command:** always `/bin/sh -l`. One argument after `--` becomes `-c <arg>`; several are quoted
  as words (`login.rs:155-169`). The image needs `/bin/sh` and an `/etc/passwd` that lists the
  user.
- **Credentials:** `--change-id=0:0` every time. `--user` sets only `HOME` and `USER`
  (`shared.rs:559`; `login.rs:226, 284-285`).
- **Working directory:** always `/` (`shared.rs:562`).
- **Environment:** cleared, then `PATH`, `HOME`, `USER`, `TERM`, `COLORTERM`, `LANG`, `TMPDIR`,
  the Android variables, and the container's `/etc/environment` minus `PROOT_*`
  (`login.rs:138-146, 171-183, 238-300`). The image's `Env` is not used.
- **Binds** (`shared.rs:433-565`):
  - Without `--isolated`: `/data/app`, the dalvik caches, the app's whole data directory (both the
    `/data/data` and `/data/user/0` spellings), the app's cache, `/storage` or `/sdcard`, the
    Android system directories and `APP_PREFIX`.
  - Always: `/dev`, `/proc`, `/sys`, `/dev/fd`, `/dev/random`, `<rootfs>/tmp` as `/dev/shm`, fake
    `/proc` files where the real ones are unreadable, and an empty `/sys/fs/selinux`.
  - The app's terminals and command sessions never pass `--isolated`
    (`ProotSessionFactory.kt:60-62`), so every guest can see every other container and pr's own
    state.
- **proot flags used:** `-L`, `--kernel-release=6.17.0-pr`, `--link2symlink`, `--kill-on-exit`,
  `--change-id=0:0`, `--rootfs`, `--cwd=/`.
- **proot features built but unused:** `--sysvipc`, `-p` (port_switch), `--ashmem-memfd`, `-H`.
- **proot features present in the tree but not built:** the `portmap` extension
  (`src/proot/src/extension/portmap/`), which is missing from the object list in
  `src/proot/src/GNUmakefile:58-90`.

### 3.5 Running processes: sessions (Kotlin)

- **Launching.** `ProotLauncher.startCustomSession` forks a child on a PTY. The child calls
  `setsid`, closes inherited descriptors and calls `execve` (`ptyjni.c:188-205`). A thread reaps
  it and records 128+signal when it is killed (`ProotLauncher.kt:94-108`).
- **Sessions.** `SessionManager` keeps sessions by a *session key*, which is not the container
  name. There are two kinds:
  - terminal sessions (`ProotSessionFactory`), which use the container name as key;
  - command sessions (`CommandSessionFactory`), with any key and an output sink.

  A key held by a session of the other kind is refused (`SessionManager.kt:86-120`).
- **End** (`ManagedSession.kt:90-104`):
  1. SIGTERM and SIGCONT to the session's processes, found by `TracerPid` in `/proc`, so daemons
     that left the shell's tree are included (`ProotPty.kt:20-25, 51, 64-71`;
     `ProotProcesses.kt:38-42`);
  2. a wait of `signalWaitMs`, 10 s by default and at most one hour;
  3. EOF, then SIGKILL to the login shell, which makes proot's `--kill-on-exit` take the rest;
  4. a force kill of every tracee, then proot.

  With the default wait the worst case is 17.5 s (docs/android-apk-architecture.md).
- **Background.** `SessionService` is a `specialUse` foreground service. It returns
  `START_NOT_STICKY` (`SessionService.kt:44`) and holds a partial wake lock on request
  (`SessionService.kt:78-88`). Installs, removals and tests hold it as tasks
  (`SessionManager.kt:56-64`).
- **When Android kills the process,** every session ends and nothing is restored
  (docs/android-apk-architecture.md, "Session lifetime and Back").
- **Exit status.** proot exits with 128+signal when its program is killed (commit `b4092ab`); Test
  checks this in its exit suite.
- **Device evidence:** the background-session lifecycle checks, including forced deep sleep, and a
  long-running gateway that kept answering for at least 30 minutes
  (docs/design/background-sessions.md §6 and §8, "Target check"). The instrumented PTY contract
  tests are planned to run on an Android 11 (API 30) emulator and on the phone
  (docs/plans/pty-fd-closing.md).

### 3.6 Library consumers and the contract they rely on

**hr** (vendor/pr pinned at `7029b1f`, 2026-11-09) uses `:proot-engine`, `:session-core` and
`:termlib`:

- **Image updates.** `ImageStore` runs `pr-cli install <hr's GHCR image>:<build tag>
  --override-alias <alias>` (`Hermes.kt:6`), then `remove` and `clear-cache` (`ImageStore.kt:191, 224, 299, 332,
  360-363`). It resolves tags against GHCR itself and keeps its own record (`image.properties`).
  For rollback it keeps the previous container, so an update needs 2 GB free
  (`ImageStore.kt:475`). This is a hand-built image/container lifecycle: two containers from
  successive images, switch, roll back.
- **The gateway** is a `CommandSessionFactory` session (`HrApp.kt:201-212`):
  - the command is hard-coded, `cd /root && HERMES_HOME=/root/.hermes exec hermes gateway run`
    (`Hermes.kt:11`);
  - a profile directory is bound into the guest;
  - `signalWaitMs` is 65 s.

  The command is what an image's `WorkingDir`, `Env` and `Cmd` would carry.
- **It reads pr's layout directly:** `var/lib/pr/containers/<alias>/rootfs` and the marker
  (`HrFiles.kt:14-16`; `ImageStore.kt:423`). It also writes into the rootfs from the host
  (`profiles.writeRootEnv`).
- **Recorded phone figures** (doc, hr design §2): the image downloads 255 MB and takes 748 MB on
  disk; the install takes 48 s, the launch 2–3 s, and `/health` answers after 25–30 s.

**rs** (vendor/pr pinned at `85764d4`, 2026-11-02) uses only `:proot-engine`, with its own
bootstrap (`EngineLinks.kt`):

- It installs `docker.io/library/alpine:latest` as `alpine` when
  `var/lib/pr/containers/alpine/rootfs/etc/passwd` is missing (`TerminalActivity.kt:142-197`).
- It starts a BusyBox `httpd` on port 8080 through `login -- "<script>"` and stops it with
  `pkill -f` (`TerminalActivity.kt:158-177`).

**The contract both rely on:**

1. **CLI:** `install <ref> --override-alias <alias>`; `login <alias> --user root
   [--custom-bind h:g]... -- "<one shell string>"`; `remove`; `clear-cache`; exit codes.
2. **On disk:** `var/lib/pr/containers/<alias>/rootfs` and `.<alias>.pr-cli-installing`.
3. **Kotlin API:**
   - `:proot-engine`: `ProotHost`, `ProotLauncher.startCustomSession`, `ProotLauncher.Session`.
   - `:session-core`: `SessionManager`, `CommandSessionFactory(host, container, command, sink,
     binds, signalWaitMs)`, `ProotSessionFactory(host, binds)`, `PrCliCommand`, `DistroCommand`,
     `Bind`, `PrBootstrap`, `SessionHost`.
   - The reserved identities listed in docs/android-apk-architecture.md.

Both consumers pin versions behind main. Use the compatibility and adoption gates in §9.4 before deprecating a consumed interface.

*(branch only)* `fix/app-behaviour` makes `:app` validate names with pr-cli's ASCII rule and find
leftover markers by comparing marker lists (`DistroOperations.kt`, `InstalledContainers.kt`). That
is a second Kotlin copy of pr-cli's naming and marker rules, and it supports the REFACTOR in §9.

### 3.7 Evidence summary for pr

| Capability | doc | impl | test | device |
|------------|:---:|:----:|:----:|:------:|
| OCI pull, digest checks, architecture refusal | yes | yes | yes (host, scripted registry in `test_http.rs`) | catalog installs and Test 91/91; the refusal itself is not recorded |
| Layer application, whiteouts, link2symlink store | yes | yes | yes | yes (hardlink suite) |
| Unfinished-install markers and takeover | yes | yes | yes | README describes the app flows; no recorded run |
| Interactive terminal sessions | yes | yes | yes (JVM, instrumented PTY) | yes |
| Headless command sessions with binds | yes | yes | yes (JVM) | hr gateway, 30-minute check (docs/design/background-sessions.md §8) |
| End: SIGTERM to every tracee, then kill | yes | yes | yes (JVM fake `/proc`, `SessionReapTest`) | background-session checks |
| Foreground service, wake lock, Doze | yes | yes | yes (JVM) | forced deep-sleep check |
| Image config run fields | no | no | no | no |
| Port remapping, SysV IPC | no | in the C tree, not wired | upstream tests only | no |
| Resource limits | no | no | no | no |

---

## 4. Inventory of reusable components (deliverable 2)

| Component | Location | Role in a container engine | Tag |
|-----------|----------|----------------------------|-----|
| OCI reference parser and registry client (Bearer, retries, stall limit) | `install.rs:135-603`, `oci.rs:299-575` | `pull` | **REUSE** (EXTEND later for credentials) |
| Platform selection and config architecture check | `oci.rs:196-260`, `install.rs:485-520` | `pull` | **REUSE** |
| Blob cache with digest re-check | `oci.rs:274-575`, `install.rs:695-723` | base of the image store | **EXTEND**: index, reference counts, keep manifest and config |
| Layer applier (whiteouts, type changes, link2symlink, confinement) | `oci.rs:576-1136` | `create` | **REUSE** |
| Post-install setup (`resolv.conf`, `hosts`, Android ids, fake `/proc`) | `install.rs:1158-1458` | a `create` step | **REUSE** (moves under `create`) |
| Install markers with `flock` | `install_marker.rs` | crash-safe create and remove | **REUSE**; **EXTEND** to pulls and image removal |
| Container record `OciInstallMetadata` | `install_model.rs:137-189` | container record | **EXTEND** with `#[serde(default)]` fields |
| `InstallDescriptor` / `InstallSource` (unused) | `install_model.rs:7-135` | none today | **REFACTOR**: remove it, or make it the in-memory container record |
| proot command builder | `shared.rs:433-612` | runtime adapter | **EXTEND**: cwd, uid, extra extension flags, isolated binds for services |
| Login environment builder | `login.rs:138-183` | runtime adapter | **EXTEND**: image `Env` |
| backup / restore (all-or-nothing, marker-aware) | `backup.rs`, `commands_extra.rs:278-391` | export / import | **REUSE** |
| `copy` between host and container | `commands_extra.rs:632-720` | `docker cp` equivalent | **REUSE** |
| `rename` (legacy only) | `commands_extra.rs:393-523` | rename | **EXTEND** for OCI containers by rewriting `.l2s` targets (**BORROW** `proot_distro/l2s.py`) |
| `reset` (installs the recorded *tag* again) | `commands_extra.rs:134-195` | recreate | **EXTEND**: an option to recreate from the recorded digest |
| Test runner | `cmd_test.rs` | diagnostics | **REUSE**, kept pr-specific (it installs tools into the container) |
| PTY launcher and reaper | `ptyjni.c`, `ProotLauncher.kt` | start, attach | **REUSE** |
| `SessionManager`, `ManagedSession`, End policy | `:session-core` | supervision | **EXTEND**: stop signal, container mapping, persisted logs |
| `ProotProcesses` (`TracerPid` scan) | `:session-core` | `ps`, `kill`, stats | **REUSE**; **EXTEND** to CPU and RSS measurement |
| `SessionService` (foreground service, wake lock) | `:session-core` | background running | **REUSE** |
| `PrCliCommand` / `ProcessRunner` | `:session-core` | pr-cli operations | **REUSE** |
| Direct readers of pr-cli's layout | `:app` `InstalledContainers`, hr `HrFiles`, rs `TerminalActivity` | listing | **REFACTOR** to `pr-cli list --json` |
| proot extensions: `fake_id0`, `link2symlink`, `port_switch` (`-p`), `sysvipc`, `ashmem_memfd`, `hidden_files`, `mountinfo`, `kompat`; `portmap` not built | `src/proot/src/extension/` | identity, hard links, ports, IPC | **REUSE** / **EXPERIMENT** |

**What stays specific to distribution installs and interactive login:**
- plugin files and the legacy path;
- `apply_rust_owned_distro_setup` (locales and a PPA; plugin path only, `install.rs:1261-1346`);
- the `/bin/sh -l` login contract and the cosmetic `--user`;
- Test's tool installation;
- the catalog's friendly names.

These stay as they are (§17 of the brief: preserve the distribution experience).

---

## 5. Gap analysis: distribution workflow vs container workflow (deliverable 3)

| Container operation | pr today | Gap | Tag |
|---------------------|----------|-----|-----|
| `pull` without creating | None: `install` always builds a rootfs | Image store | EXTEND |
| `images`, `rmi`, `prune` | None; `clear-cache` deletes every download | Image records; garbage collection by reference | EXTEND, BORROW |
| `create` from a local image | Each install fetches the manifest online | Store manifest and config; create offline | EXTEND |
| Several containers per image | Install the same reference under another alias: blobs reused, manifest fetched again, full extraction | `create --from <image>` | EXTEND |
| Start the image's default command | `/bin/sh -l [-c cmd]` | Entrypoint, Cmd, Env, WorkingDir; no shell wrapper | EXTEND |
| `run` (create, then start) | Done by hand in the app and in hr | A Kotlin composition of the two | EXTEND |
| Additional command | A new login starts another tracer | Managed auxiliary launch with its own tracer and documented lifetime (§9.3) | EXTEND |
| `attach` | A terminal screen attaches to a `ManagedSession` | Attach to the output of command sessions | EXTEND |
| `logs` | A live sink callback only | A bounded log file per container | EXTEND |
| `ps` / status | `SessionManager.running` lists session keys | Map containers to sessions; exit code; start and end times | EXTEND |
| `stop` / `kill` | End: SIGTERM+SIGCONT, wait, kill | Image `StopSignal`; a stop timeout per container | EXTEND |
| Restart policy | None | Revisit after recovery is validated and a consumer requires it | DEFER |
| `inspect` | `list -v` prints text. Since `fee584f`, `inspect-install --json` reports install state and provenance ([Progress](#progress)) | JSON output for config and runtime state | REFACTOR |
| Port publishing | No managed publishing. The `port_switch` extension can shift low ports | Compare application settings, syscall rewriting and proxying (§10.3) | EXPERIMENT |
| Volumes | `--custom-bind` | Named volume directories | EXTEND |
| CPU and memory limits | None | Enforcement impossible; measurement possible | UNSUPPORTED (enforcement), EXTEND (measurement) |
| Image `User` | Fake root only | Emulated uid | EXPERIMENT |
| Private registries | Anonymous only | Credentials in app-private storage | DEFER |
| zstd layers | Refused (`oci.rs:595`) | A pure-Rust decoder (a new dependency) | DEFER until an image needs it |

### 5.1 Image config fields (brief §7)

`ImageConfig` (`install.rs:117-124`) deserializes only three fields. The config bytes are thrown
away after the architecture check.

| Field | Parsed | Stored | Used | Proposal |
|-------|:------:|:------:|------|----------|
| `architecture` | yes | as `selected_architecture` | refuses a mismatch | keep |
| `os` | yes | no | must be `linux` or empty to match | keep |
| `variant` | yes | no | matching | keep |
| `Env` | no | no | ignored | Separate runtime and guest env. Validate precedence and dynamic loader behavior (§10.1) |
| `Entrypoint` / `Cmd` | no | no | ignored | the default argv, run without a shell |
| `WorkingDir` | no | no | ignored (`--cwd=/`) | `--cwd` |
| `User` | no | no | ignored (always fake root) | record it; fake root stays the default; an emulated uid as an experiment |
| `ExposedPorts` | no | no | ignored | Preserve as metadata. Listener exposure is caller-controlled (§10.3) |
| `Volumes` | no | no | ignored | record it; informational only |
| `StopSignal` | no | no | ignored (End sends SIGTERM) | Apply a validated signal to the designated main process (§9) |
| `Labels`, `Healthcheck` | no | no | ignored | record `Labels`; `Healthcheck` later |

---

## 6. Source-level comparison with related projects (deliverable 4)

Commit, date and license for each project are in Appendix A. "Android" below means a stock,
unrooted phone unless stated otherwise.

### 6.1 PRoot-Distro (`termux/proot-distro`)

**What it is now.** A Python package (`proot_distro/`), no longer the shell script pr's
`pr-cli` was ported from. Release v5.10.3 came out on 2026-10-25. STRUCTURE.md describes a test
suite of about 2,000 tests; 1,537 `def test_` functions were counted across unit, integration,
security and opt-in live tests.

**Image and container model** (STRUCTURE.md, "Runtime data layout"):
- An image is a manifest-cache entry (`oci_manifests/<key>.json`) plus its blobs
  (`oci_layers/<algo>_<hex>`).
- Containers are independent copies.
- `containers/<name>/manifest.json` keeps `image_ref`, `arch`, `manifest` and `image_config`.
- `remove --image` deletes blobs no other cached image references, and `clear-cache` can sweep
  orphans only (`commands/remove.py`, `commands/clear_cache.py`).

**Running** (`commands/run.py:112-152`, `commands/login/env.py`, `commands/login/proot_cmd.py`):
- `run` builds the argv from Entrypoint and Cmd; arguments after `--` replace Cmd. WorkingDir is
  the default cwd. Each field's JSON shape is checked first.
- The image's `Env` is applied with a blocklist (`IMAGE_ENV_BLOCKED`; `LD_*` and `PROOT_*`).
- Users are emulated with `--change-id=<uid>:<gid>` from the container's `passwd`
  (`proot_cmd.py:105`). The image's `User` is not consumed: only the Dockerfile build engine
  writes it.
- `--redirect-ports` passes proot `-p` (Termux's port_switch: ports below 1024 move up by 2000)
  (`proot_cmd.py:124`).

**Detached processes and process management:**
- `--detach` double-forks, calls `setsid` and redirects stdio to `/dev/null`, so a detached
  session keeps no logs (`commands/login/detach.py:20-58`).
- `ps` and `kill` read a session registry, one JSON file per pid whose liveness is an inherited
  `flock` (`session.py`).
- `kill` escalates from SIGTERM to SIGQUIT on proot, because proot ignores SIGTERM, and then to
  SIGKILL (`commands/kill.py:224-249`).

**Security posture.** State directories are walked by descriptor, archive content is treated as
hostile, and an exploit test exists for each closed hole (`tests/security/`).

**On Android** it runs inside Termux. There are two Termux builds, and they differ exactly where
this report's constraints bite (§11.2):
- **F-Droid/GitHub build** (`termux/termux-app`): targets SDK 28 (`gradle.properties:19`, unchanged
  since commit `8df73a30`, 2018-08-14), so W^X does not apply.
- **Google Play build** (`termux-play-store/termux-apps`): targets SDK 37 with minSdk 30
  (`gradle.properties`). It also packages `proot-distro` (5.10.1 in
  `termux-play-store/termux-packages`, `packages/proot-distro/build.sh`).

Either way it needs Termux's Python and the rest of its userland; it cannot run inside a
standalone APK without shipping Python. No device run of it is recorded in the sources read.

**Compared with pr:**
- pr is stronger at running inside an Android app process: the W^X loader, zygote seccomp
  handling, the link2symlink store built at install, End by signalling tracees directly, and a
  Kotlin library layer with a foreground service.
- PRoot-Distro is ahead on image/container separation, run semantics, user emulation, garbage
  collection and `ps`/`kill`.

**BORROW:**
- the container record layout (store the image config as received; check its shape when it is
  used);
- the rules for Entrypoint, Cmd, WorkingDir and Env;
- blob garbage collection by reference;
- rewriting `.l2s` targets when a rootfs moves (`l2s.py:163-214`);
- the session-registry idea.

**License:** `pyproject.toml` says GPL-3.0-only; the file headers say GPL-3.0 "or any later
version". Check specific headers, provenance and destination obligations before reuse.
See §9.4 for the separate-executable and module boundaries.

### 6.2 Termux PRoot and upstream PRoot

- **Termux PRoot** (`termux/proot`) is very active. Its November 2026 commits fix link2symlink
  chains and make proot exit with 128+signal, the same areas pr fixed in its own fork. Termux uses
  `-p` for `port_switch` (`src/cli/proot.h:277`, `GNUmakefile:85`).
- **Upstream PRoot** (`proot-me/proot`) has the `portmap` extension, `-p/--port <in>:<out>` and
  `-n/--netcoop` (`src/cli/proot.h:328-352`; `GNUmakefile:108-109`). udocker uses it to publish
  ports.
- **pr's fork** is derived from Termux's. It carries the `portmap` source without building it,
  builds `port_switch`, and gives `-p` to `port_switch` (`src/proot/src/cli/proot.h:271-278`).
- **How Termux packages proot** (`packages/proot/build.sh` in both package repositories):
  - Termux's own repository (`termux/termux-packages`) unbundles the loader into
    `$PREFIX/libexec/proot`. That is executable only because the app targets SDK 28.
  - The Google Play build's repository moves the loader into the app's `jniLibs` as
    `libproot-loader.so` (its `termux-app/build.gradle.kts:185-188` downloads it). It patches
    `src/execve/enter.c` to always use `<files>/applib/libproot-loader.so`, where `applib` is a
    symlink to `nativeLibraryDir` (`TermuxInstaller.setupAppLibSymlink`).
  - This is the same mechanism pr uses (`PROOT_LOADER` in `nativeLibraryDir`), arrived at
    independently. The Play build runs the rest of its binaries through `/system/bin/linker64`
    using an `LD_PRELOAD` exec wrapper (`termux-play-store/termux-exec` `README.md`), which cannot
    start statically linked programs.

**What `portmap` does** (`src/proot/src/extension/portmap/portmap.c:32-87`): it rewrites the port
in the socket address that the tracees of one proot instance pass to `bind`/`connect`, from a map
given on the command line. Its own log line says the remap is not guaranteed: the target port
can still be taken.

**Tags.** Enabling `portmap` under a new long option is **EXPERIMENT**, then **REUSE**. Watching
Termux's link2symlink fixes for convergence with pr's store is **BORROW** (GPL-2.0, the same
family as `src/proot`).

### 6.3 PRoot CRI (`yanmarques/proot-cri`)

A Rust gRPC server for the Kubernetes CRI. The README calls it "pre-alpha". There is one
pre-release (0.0.1, 2025-03-07), and the last commit is from 2025-03-08.

**Its parts:**
- the server (`src/main.rs`, `src/engine.rs`, `src/storage.rs`);
- the image client, a git submodule `rust-oci-client`. `.gitmodules` gives an SSH URL; the same
  repository is public over HTTPS (`https://github.com/yanmarques/rust-oci-client`). It was read at
  the commit the superproject pins (`git ls-tree HEAD rust-oci-client` → `4896633`, 2025-02-23).
  That repository is a fork of `oras-project/rust-oci-client` (crate `oci-client` 0.14.0), two
  commits ahead and 230 behind its upstream. The two commits enable `rustls-tls` and make the
  platform resolver treat Android as `linux` (`src/client.rs:1972-1985` of the fork);
- a patched proot from `yanmarques/proot` (cloned in full at `ce2057a`, 2025-03-02). It forks
  Termux's proot at `60485d2` (2024-06-04, "Add PR_epoll_wait SIGSYS handler"), adds three
  commits and is 197 commits behind Termux today. Against that fork point it changes six files:
  - **`PROOT_WRITE_INIT_PID`** (`src/tracee/event.c:111-131`): right after proot forks its first
    tracee, it writes that tracee's pid to the file the variable names, and fails the launch if it
    cannot. proot-cri passes a temporary file, polls it for up to 2 s, and later sends SIGTERM to
    that pid on stop (`src/engine.rs:381-440` of proot-cri). Nothing else in proot-cri depends on
    the fork.
  - **A static Android build** (`hack/build-android.sh`, `.github/workflows/build.yml`): NDK r27c,
    API 30, talloc 2.4.3 built as a static library, `LDFLAGS=-static`, for aarch64 and x86_64. A
    vendored `src/ashmem.h` replaces the `<linux/ashmem.h>` include of the `ashmem_memfd`
    extension, which this NDK build apparently could not resolve. The build
    does *not* set `PROOT_UNBUNDLE_LOADER`, so the loader is bundled into proot and extracted at
    run time into `PROOT_TMP_DIR`, then executed from there (`src/execve/enter.c:482-586`).
  - **Its target is `adb shell`, not an app**, with high confidence:
    - proot-cri sets `PROOT_TMP_DIR=/data/local/tmp` on Android and sets no `PROOT_LOADER`;
    - the extracted loader therefore has to execute from `/data/local/tmp`, which only the shell
      user (or root) can write and execute from;
    - `./proot` itself runs from the working directory.

    An app can do neither at targetSdk 29 or later.

**The image service** (`pull_image`, `src/main.rs:342-700`; the live code is about 50 lines; the
rest is a commented-out hand-written registry client):

| Step | What the code does |
|------|--------------------|
| Authentication | `RegistryAuth::Anonymous` always; the CRI request's credentials are ignored |
| Manifest and platform | `oci-client`'s default resolver picks the index entry whose `os` and `architecture` equal the host's (`src/client.rs:2011-2020` of the fork). The variant is ignored; with no match the pull fails |
| Accepted layers | only `application/vnd.oci.image.layer.v1.tar+gzip` and `application/vnd.docker.image.rootfs.diff.tar.gzip`; any other media type fails the pull (`validate_layers`, `src/client.rs:793-821`) |
| Digest checks | done by `oci-client`: the manifest against the reference's digest and the registry's `Docker-Content-Digest` header (`validate_digest`, `src/digest.rs:109-128`); the config and each layer against their descriptor digests while they stream (`pull_blob`, `src/client.rs:1052-1101`). `oci-client` carries 50 tests, including `tests/digest_validation.rs` |
| Download | the whole image, every layer, is collected in memory (`Vec<u8>` per layer, up to 16 at once) before anything is written (`src/client.rs:455-497`) |
| Already present | checked only *after* the full download, by manifest digest; a repeated pull downloads everything again |
| Storage | layers go to `layers/<sha256 of the bytes>/layer.tar.gz`, overwriting any existing copy (`add_image_layer`, `src/storage.rs:468-484`). The image record `images/<digest>/image.bin` holds the CRI image, the raw config and a parsed `BuildConfig`, plus one file per layer index naming the layer (`add_image`, `src/storage.rs:488-534`). The manifest is not kept, and the image size is recorded as `1` |
| Image config | `BuildConfig` reads `Entrypoint`, `Cmd`, `Env` and `WorkingDir` only (`src/storage.rs:69-87`) |
| Garbage collection | `remove_image` deletes every image, with a "TODO" (`src/storage.rs:556-562`); layers are never removed |

**The runtime side:**

| Area | What the source shows |
|------|-----------------------|
| Unimplemented calls | `exec`, `exec_sync`, `attach`, `port_forward`, the stats calls and resource updates call `unimplemented!()` (`src/main.rs:809-902`) |
| Image `Env` | When a container is created, the image's `Env` should fill in missing keys. The test is `!config.envs.iter().filter(...).count() == 0` (`src/main.rs:1178`). In Rust, `!` on an integer is a bitwise NOT, so the test is true only for a count of `usize::MAX`: the image's `Env` is never added. `Entrypoint`, `Cmd` and `WorkingDir` are applied (`src/main.rs:1156-1168`) |
| Rootfs | On first start, each layer is decompressed to a temporary tar and unpacked with `tar::Archive::unpack` (`src/engine.rs:262-300`). Whiteouts are not applied, so `.wh.*` files stay in the rootfs. Hard links go through the tar crate's `hard_link`, with no link2symlink fallback |
| proot | Runs `./proot` from the working directory with `-r`, binds of `/dev` and `/proc`, the CRI mounts as binds, `--kill-on-exit` and `-w`; no `-0`, no `--link2symlink` (`src/engine.rs:302-367`) |
| Android target | `PROOT_TMP_DIR=/data/local/tmp` on Android (`src/engine.rs:377-378`), a directory of the `adb shell` user, and `./proot` executed from the working directory. That fits an `adb shell` session, not an app process (W^X forbids executing from app data at targetSdk 29 and later) |
| Stop | SIGTERM to the init pid (read through `PROOT_WRITE_INIT_PID`), a wait for proot of up to 10 s, then SIGKILL to proot (`src/engine.rs:143-236`) |
| Tests | CI only builds (`.github/workflows/build.yml`). `test/client-test.sh` is a manual `crictl` script; there are no Rust tests in the server |

**Relevance.** The split into an image service and a runtime service is clean, and `oci-client`'s
verification is sound. As an implementation it is not reusable for pr: anonymous pulls only, whole
images in memory, no whiteouts, no hard-link handling, `Env` dropped, and an `adb shell` target.
CRI itself is **DEFER** (a §15 non-goal). Licenses: proot-cri and `oci-client` are Apache-2.0
(compatible with pr-cli's GPL-3.0-or-later; not with `src/proot`).

### 6.4 Doki (`OpceanAI/Doki`)

A Go engine created in May 2026: 229 non-vendored Go files, 67 of them test files, and release
v0.12.0. It advertises 12 execution modes, a Docker and Podman API, CRI, Compose and Kubernetes.

**Runner interface and mode registry:**
- `ContainerRunner` and `RunnerCapabilities` are defined in `pkg/runtime/runner.go:160-221`.
  The capabilities are booleans (`ExecSupport`, `StatsSupport`, `PauseSupport`, ...).
- Modes without a runner are reported as "experimental" (`pkg/runtime/runtime.go:1235-1261`).

**The PRoot runner** (`pkg/runtime/runners/proot/runner.go`, 369 lines) has a 57-line test file
that checks two helper functions.

| Behaviour | What the code does |
|-----------|--------------------|
| Capabilities | Reports `StatsSupport: true` and `PauseSupport: true` (`:60-70`) |
| Stats | Returns an empty struct (`:335-337`) |
| Pause | Sends SIGSTOP to the proot pid (`:300-307`) |
| Stop | SIGTERM, sleeps the whole timeout, then SIGKILL in every case (`:175-197`) |
| Exec | Starts a new proot instance (`:201-247`) |
| Credentials | `-i 0:0` (`:144`) |
| Second code path | `Runtime.startWithProot` in `pkg/runtime/runtime.go:1385` |
| Read-only binds | Logged as unenforceable and bound read-write (`runtime.go:1427-1435`) — the honest behaviour |

**Android.** Through Termux only (README lines 16, 31, 42; `.wiki/Architecture.md`: "proot binary
installed (Termux default)").
- Ports go through userspace TCP/UDP proxies to the loopback address, in the shared host network
  (`pkg/network/manager.go:887-955`; `pkg/common/android_env.go:170-175`).
- Storage on Android runs the `mount` command (`pkg/storage/mount_android.go`), which needs root.
- The overlay and fuse-overlayfs claims cannot hold for an unrooted app.

**Relevance.** It shows the risk of capability flags that say "yes" without the code to back
them. BORROW the idea of a capability descriptor, but with graded values (§10). Its own
`docs/COMPATIBILITY_ROADMAP.md` rule is worth adopting: claim nothing without a conformance test.
License: Apache-2.0 (can enter pr-cli; cannot enter the GPL-2.0 C code).

### 6.5 udocker (`indigo-dc/udocker`)

Python; `master` is at 1.3.17 (2024-08-28).

- **Image and container separation:** layers are stored once in a local repository; a container
  is created by untarring the layers and applying whiteouts (`udocker/container/structure.py:
  139-290`). Containers have UUIDs, with names as aliases.
- **Execution modes are chosen per container** (`udocker/engine/execmode.py`): PRoot (P1, P2),
  fakechroot (F1–F4), runc/crun (R) and Singularity (S).
- **The PRoot engine** (`udocker/engine/proot.py:97-131`) passes `-0` or `-i uid:gid`, `-b` for
  volumes, and `-p cont:host` and `-n` when the proot binary supports them.
- **Android:** Termux only, P mode, with Termux's proot (`docs/user_manual.md` §11.1).

**Newer branches** (full clone; branches ranked by date):
- **`devel3`** (`fbbd9c1`, 2025-08-13), the most recent, has four commits since 1.3.17:
  - a new tools tarball (udockertools 1.2.12, built from `jorge-lip/proot-udocker` branch
    `udocker-5`, with Fedora 40 build steps in `utils/build_tarball.sh`);
  - conversion of relative configuration paths to absolute ones (`udocker/config.py`).
- **`dev-v1.4`** (`202bdaa`, 2024-08-28; `__version__ = "1.4.1"`, never released) has 565 commits
  that are not in 1.3.17. It is a Python 3 refactor (logging, f-strings, file handling) of the
  same engines. Its `udocker/engine/proot.py` builds the same proot options (`-0`/`-i`, `-b`,
  `-p`, `-n`).
- **Latest release:** still 1.3.17.
- **Termux section:** unchanged on all three lines (`docs/user_manual.md` §11.1).

Nothing in the execution-engine abstraction, the PRoot engine, the image/container split or the
Android support has changed since 1.3.17, so the matrix does not move.

**Relevance.** This is the best existing evidence that engine independence works when the runtime
is a *per-container mode field* and the container record does not depend on it. BORROW that shape
(§10). License: Apache-2.0.

### 6.6 rurima and ruri (`RuriOSS`)

- **rurima** pulls from Docker Hub or LXC mirrors by running `curl`, `jq` and `tar`
  (`src/dockerhub.c`, `src/archive.c`).
  - It checks SHA-256 only when `sha256sum` exists and fallback mode is off
    (`dockerhub.c:632-647`). No whiteout handling was found.
  - It prints the image config (WorkingDir, Env, Command, Entrypoint) and a suggested ruri or
    proot command for the user to run (`dockerhub.c:92-205`).
  - Its README says it "does not follow OCI standard", is a "PARTIAL replacement of docker", and
    that Android users "might need to root" their phones.
- **ruri** is a chroot/unshare container runtime with cgroups, seccomp and capabilities. It needs
  root or user namespaces, and `chroot` and `mount` are in the app seccomp blocklist.

**Relevance:** low. Both are MIT.

### 6.7 box (`xnet-admin-1/box`)

The last code commit is from 2026-05-26; the repository has one star. Its latest releases hold
unrelated binary assets. `LICENSE` is a GPL-2.0 header that points to gnu.org (GitHub reports
NOASSERTION).

- **CLI:** one shell script, `cli/box`, 1,108 lines.
- **Pull:** downloads the project's own tarballs, not OCI images.
- **Containers:** the first container of an image is a *symlink to the shared image directory*;
  later ones get a `cp -a` copy (`cli/box:505-519`). The first container therefore writes into the
  image.
- **Detached runs:** a background `eval` with a pid file and a log file (`cli/box:575-588`).
- **Stop:** SIGTERM, then SIGKILL, to the proot pid (`cli/box:675-690`).
- **Exec:** a new proot instance.
- **Ports:** "metadata only" (`cli/box:1047`).
- **Other:** a compose-like `Boxfile`. No tests.

**Relevance:** user-experience ideas only (a line-based compose file). Nothing to reuse.

### 6.8 Droidspaces (`ravindu644/Droidspaces-OSS`)

A C runtime (static binary) with an Android app; v7.2.0 came out on 2026-11-07.

- **Needs root and kernel support:** namespaces (PID, UTS, IPC, NET); cgroups (memory, pids, CPU);
  overlayfs; veth, bridge and netfilter (`Documentation/Kernel-Configuration.md`).
- **Provides real semantics:**
  - a real PID 1 init;
  - NAT, gateway and macvlan networking (`src/net/`);
  - cgroup limits (`src/cgroup/limits.c`);
  - starting at boot;
  - Python tests (`tests/test_lifecycle.py`, `test_limits.py`, `test_network.py`).
- **Images:** rootfs tarballs and image files from its own repository; no OCI registry client.
- **Security:** the README calls it "a privileged container runtime".

**Relevance.** A reference for what real isolation takes, and so for what pr must mark
UNSUPPORTED. Nothing technical carries over to an unprivileged app. License: GPL-3.0.

### 6.9 Podroid (`ExTV/Podroid`)

An APK (targetSdk 36) that boots an Alpine VM and runs Podman, Docker or LXC inside it.

- **Backends:**
  - QEMU TCG by default, because apps have no `/dev/kvm`;
  - AVF/pKVM only after two development permissions are granted with `adb` or Shizuku, on some
    pKVM devices (`app/src/main/AndroidManifest.xml:62-73`);
  - an experimental UML backend.
- **Ports:** forwarded to the phone with `podroid-forward`.
- **Its own limitations page** (`docs/guide/limitations.html`):
  - TCG is "5-20x slower than native for CPU-bound work";
  - the phantom-process killer can end QEMU (exit 137);
  - the UML backend is "not a security sandbox".

**Relevance.** The only unrooted path to full container semantics on stock Android today, at a
large CPU cost and with a different product shape (a VM plus a conventional engine). It is
complementary, not a backend to plan for now. License: GPL-2.0-or-later (source headers).

### 6.10 lkm4ctr (`cyanmint/lkm4ctr`)

A kernel module, built for each GKI KMI, loaded through KernelSU on rooted devices so that Docker
runs. The README says `NET_NS` is "bookkeeping-only", so host networking is required.

**License.** Vendored kernel code is under the GPL-2.0 family. The project's own code is declared
public domain under a provenance policy (`copying.txt`). That status is unusual; do not reuse it.

**Relevance.** It documents what conventional Docker needs on Android: root, a module that matches
the kernel, overlayfs and cgroups. That confirms this path is out of scope.

### 6.11 gVisor and gvisor-android

**Upstream gVisor** (`google/gvisor` now redirects to `gvisor/gvisor`). Read at `bed29d1`
(2026-11-28): the systrap platform, `runsc`'s sandbox, gofer, container, specutils, config and
Sentry seccomp filter code, netstack's link endpoints, the gofer filesystem's mmap path, and the
architecture and user guides. What the code and docs establish:

- **Processes.** A sandbox is the `runsc` parent, a sandbox process running the Sentry (gVisor's
  kernel, written in Go), a gofer process per container that serves its files, and systrap stub
  processes. The docs count one gofer and two stub processes per sandbox, and 9 host processes for
  a pod that has a pause container (`g3doc/user_guide/no_root_container.md`). Every new guest
  address space is another stub process (`pkg/sentry/platform/systrap/systrap.go:15-49`).
- **Syscall interception (systrap).** The Sentry creates each stub with `clone` and drives it with
  `ptrace` (attach, `PTRACE_SYSEMU`, register get/set). Each stub thread installs a seccomp filter
  whose action is `SECCOMP_RET_TRAP`, so every guest syscall raises SIGSYS. A stub signal handler
  then hands the signal frame to the Sentry through shared memory
  (`pkg/sentry/platform/systrap/README.md`; `subprocess.go:193-400`). Optional kernel features are
  used when present and skipped when not: seccomp user notification, `PR_SET_SYSCALL_USER_DISPATCH`
  and `mseal` of the stub's code (`stub_unsafe.go:350-356` panics on any error but ENOSYS).
- **Memory.** Guest memory lives in a memfd owned by the Sentry (`runsc/boot/loader.go:1292`;
  `systrap.go:434-447`) and is mapped into the stubs, executable where the guest asks for it.
  File-backed guest mappings use the gofer's host file descriptors directly unless the
  `forcePageCache` mount option is set (`pkg/sentry/fsimpl/gofer/gofer.go:337-340`,
  `regular_file.go:672-698`).
- **The Sentry's own seccomp filter** is built for each configuration from `runsc/boot/filter/config/`.
  The arm64 sources name 97 host syscalls (`config.go`, `config_main.go`, `config_arm64.go`,
  `extra_filters_hostinet.go`); the logged run below installed one for 80.
- **Sandbox setup** (`runsc/sandbox/sandbox.go:1362-1510`):
  - the sandbox always gets new cgroup, IPC, mount, UTS and PID namespaces, and a new network
    namespace unless `--network=host`;
  - a non-root caller needs a user namespace (`--rootless`: only the caller's uid is mapped);
  - `--setup-root` builds a minimal root with mounts and `chroot`/`pivot_root`. Without
    `CAP_SYS_ADMIN` or a user namespace, `runsc` refuses to start ("can't run sandbox process in
    minimal chroot since we don't have CAP_SYS_ADMIN", `sandbox.go:1454`);
  - capabilities are then dropped (`runsc/cmd/sandboxsetup/caps.go`);
  - the gofer gets its own IPC, mount, network, PID and UTS namespaces and `pivot_root`s and
    `chroot`s into the container root (`runsc/container/container.go:2008`;
    `runsc/cmd/gofer.go:369`; `runsc/cmd/sandboxsetup/gofer_mount.go:290`);
  - even the test-only `--TESTONLY-unsafe-nonroot` skips only the chroot and the user switch: the
    namespaces are still created.
- **Flags** (`runsc/config/flags.go:123, 166, 176`):
  - `--rootless` re-executes `runsc` in a user namespace. Per `g3doc/user_guide/rootless.md`,
    netstack is then not supported, the host network is required, cgroup errors are ignored and
    `create` is unsupported;
  - `--ignore-cgroups` skips cgroup setup;
  - `--network=host|sandbox|none`.
- **Netstack** (`runsc/sandbox/network.go:86-110, 845-851`;
  `g3doc/architecture_guide/networking.md`):
  - `sandbox`: netstack is fed through an `AF_PACKET` raw socket (or XDP) on the interfaces of a
    network namespace;
  - `host`: hostinet, where guest sockets become host sockets of the Sentry;
  - `none`: netstack with a loopback device only.

  Netstack's `fdbased` endpoint can run on a TUN descriptor
  (`pkg/tcpip/link/fdbased/endpoint.go:15-27`), but `runsc` has no option to hand it one.
- **Compatibility** (`g3doc/user_guide/compatibility.md`, `g3doc/architecture_guide/platforms.md`):
  - a large subset of the Linux ABI;
  - `io_uring` off by default; no block-device filesystems; `iptables` partial;
  - in-sandbox cgroups are for accounting only: "resource limits are not enforced within the
    sandbox";
  - systrap has been the default platform since mid-2023; `ptrace` is deprecated; KVM needs
    `/dev/kvm`.

Evidence level upstream: doc+impl+test (large test suites), all on Linux hosts.

**gvisor-android** (`RohitKushvaha01/gvisor-android`, `b62d8d0`, 2026-08-31) is upstream as of
2026-06-13 plus ten commits. The base is now 5½ months behind upstream.

| Change | Where |
|--------|-------|
| No namespaces at all when `/proc/self/ns/user` is missing or a test clone fails (`NamespaceSupported()`); the sandbox and gofer then run as the app's uid without `chroot` or `pivot_root` | commit `62d95d9ec`: `runsc/specutils/namespace.go`, `runsc/sandbox/sandbox.go`, `runsc/container/container.go`, `runsc/cmd/gofer.go` (new `--chroot=false`), `runsc/cmd/sandboxsetup/gofer_mount.go` |
| Capability-drop errors ignored; a fixed value when `/proc/sys/kernel/cap_last_cap` cannot be read | `runsc/cmd/sandboxsetup/caps.go`, `runsc/cmd/chroot.go` (commit `62d95d9ec`) |
| `mseal` skipped on Android | `pkg/sentry/platform/systrap/stub_unsafe.go:332-352` |
| A default when `/proc/sys/vm/mmap_min_addr` cannot be read | `pkg/sentry/platform/mmap_min_addr.go` |
| The gofer serves *host* paths when it is not chrooted | commit `66cd3a65b`, `runsc/cmd/gofer.go` |
| `fchown` EPERM ignored; a `--persistent-rootfs` flag | commit `127f102a2`, `runsc/fsgofer/lisafs.go`, `runsc/config/` |
| Hard links stored as `.l2s.` symlink chains "similar to proot" | commit `31cf90b08`, `runsc/fsgofer/lisafs.go` |
| Control and port-forward sockets fall back to abstract sockets (after the release) | commit `b62d8d022`, `runsc/sandbox/sandbox.go`, `runsc/cmd/portforward.go` |
| A `runsc direct` command (Sentry in-process, no sandbox) added, then removed | commits `62d95d9ec`, `7b253dc68` |

**What is recorded about it running:**
- **The release** (v0.0.1-alpha, 2026-06-15, no notes) ships three assets. All were downloaded;
  sizes and SHA-256 match the digests GitHub lists:

  | Asset | Size | SHA-256 |
  |-------|-----:|---------|
  | `runsc-android-arm64` | 120,283,053 | `4309908e9b6dcba6cea86973a0064ed7612291247039c1b60500b6f97645bfbf` |
  | `runsc-android-x64` | 128,640,020 | `b2645775dc33e16d4b245df693af390d30491de5b4ba8e38aaa3b76b68335da3` |
  | `config.json` | 3,883 | `a85cb7551c415e86bceef08a2f10ce9d61e858a0ccae7016edcc21cbe5f9bea1` |

  `config.json` is a bundle with no namespaces, every capability, and a writable root.
- **What static inspection of the binaries shows** (`file`, `readelf`, `strings`, and a read-only
  parse of `.go.buildinfo`; neither binary was executed):
  - **Build:** both are statically linked ELF executables (AArch64 and x86-64), not stripped, with
    DWARF debug info, built by Go 1.26.3. The Go build ID reads `redacted` and `.go.buildinfo`
    carries no module or build-flag data, which is what Bazel's Go rules produce. So build tags and
    flags cannot be recovered.
  - **Target OS:** the runtime's Android-only logcat writer (`runtime.writeLogdHeader`) is absent,
    and nothing is dynamically linked. That points to `GOOS=linux`, which is why the fork detects
    Android at run time (`isAndroid()` reads `ANDROID_DATA`/`ANDROID_ROOT` or looks for
    `/system/bin/app_process`).
  - **Version:** the embedded string is `release-20260608.0-42-g31cf90b081d6-dirty`: commit
    `31cf90b08` (the `.l2s.` hard-link change) plus uncommitted edits.
  - **Fork patches present:** symbols `specutils.NamespaceSupported`,
    `specutils.UserNamespaceSupported`, `systrap.isAndroid` and `fsgofer.createFakedHardlink`, and
    the strings "Running sandbox without chroot", "Process chroot skipped", "Skipping capability
    configuration", `GVISOR_DISABLE_MSEAL`, `persistent-rootfs` and "if true, chroot to /root".
  - **Not present:** the abstract-socket fallback (commit `b62d8d022`, two months after the
    release). The released binary still needs a socket *file* for its control socket.
  - **Platforms compiled in:** systrap, ptrace and KVM (`platform/{systrap,ptrace,kvm}.New`), plus
    nvproxy and the network plugin stack. The flag help reads "systrap (default), ptrace, kvm" and
    "sandbox (default), host, none", so the defaults are upstream's.
  - **What static inspection cannot settle:**
    - the effective seccomp rules: `runsc` builds them in Go code for each configuration, and the
      precompiled programs embedded in the binary did not match the logged configuration ("No
      precompiled program found ... building seccomp program from scratch");
    - what the `-dirty` edits changed;
    - whether either binary runs on any device.

    The installed rules can be read from the second debug log instead (§11.1).
- **Three debug logs** were committed (`debugLogs.txt` at `62d95d9ec`, `66cd3a65b` and `622b2293f`).
  They come from runs inside Termux on one phone, with `--rootless --ignore-cgroups
  --directfs=false` and `--network=none` or `--network=host`. In all three:
  - `/proc/self/ns/user` was missing ("User namespaces not supported by the kernel");
  - raising `RLIMIT_MEMLOCK` and reading `/proc/sys/kernel/cap_last_cap` were refused.
- **How each run ended:**
  1. **First run:** the sandbox process died of SIGSYS on `mseal` (syscall 462) in `stubInit`. That
     was before the Sentry installed its own filter, so the trap came from the inherited zygote
     filter. This is why the fork skips `mseal`.
  2. **Second run:** `stubInit` passed. The Sentry installed its seccomp filter ("Installing
     seccomp filters for 80 syscalls", then "Seccomp filters installed") and started stubs, which
     fell back to seccomp trapping ("PR_SET_SYSCALL_USER_DISPATCH isn't supported"). The run then
failed at "Error opening /bin/sh: permission denied". The log and source suggest the permission path below.
  3. **Third run:** the gofer failed with "Failure to resolve mounts".
- **No successful run is recorded.** The later commits came without logs, and the repository has
  no issues and no Android tests.

**Likely cause of the second run's `/bin/sh` error (NEEDS TEST)**
- **Where the message comes from.** It is `pkg/sentry/loader/loader.go:194` of the fork, which logs
  any non-ENOENT error from `openPath`. `openPath` calls the Sentry's own `vfs.OpenAt` with
  `FileExec` (`loader.go:101-138`).
- **What the log shows.** The Sentry sent the gofer `WalkReq{Path: [bin]}` and got `/bin` back as
  a directory with mode `0700`, owned by the app's uid. Every rootfs directory in the log reports
  that mode and owner, except the root itself, which is `0711`. The very next line is the error.
  No walk for `sh` and no open was ever sent to the gofer.
- **Likely refusal point:** the Sentry's DAC check when searching `/bin`. The log stops before
  a gofer request for `sh`. Reproduce with controlled permissions and a trace of the gofer and
  Sentry results (§12 F).
- **Evidence for the hypothesis.** The logged spec (printed after `fixSpec`) gives the shell uid 0 and has
  no `capabilities` block and no uid mappings.
  - In gVisor a missing block means *no* capabilities (`runsc/specutils/specutils.go`
    `Capabilities`, upstream line 483).
  - `GenericCheckPermissions` lets root past mode bits only through `CAP_DAC_READ_SEARCH` or
    `CAP_DAC_OVERRIDE` (`pkg/sentry/vfs/permissions.go`, upstream).
  - With neither, uid 0 fell to the "other" bits of a `0700` directory owned by another uid, and
    was refused.
- **The fork's own next commit fits.** `66cd3a65b` adds default capabilities when a spec has none
  and, under `--rootless`, maps container uid 0 to the app's uid (`runsc/specutils/specutils.go`
  `fixSpec`). The release `config.json` lists every capability.
- **What would confirm it:**
  - the same bundle run with a build that includes `66cd3a65b`, or with a `capabilities` block, or
    with `0755` directories, getting past the open (a `WalkReq` for `sh` in the log);
  - or the same failure reproduced by removing the capabilities again.
- Executable mappings in a modern APK are a later experiment stage (§12 F).

**Evidence level for Android:** impl (the fork), plus a third party's device logs from Termux that
show partial start-up and failure. Nothing has been run in an APK at targetSdk 29 or later.

**What would remain if it ran,** by reading the code:
- The Sentry's syscall implementation and its own seccomp filter would be the only layers between
  guest code and the app.
- Namespaces, `chroot`, `pivot_root` and the capability drop are gone.
- The gofer serves host paths with the app's full file access.
- In the current source (not in the released binary), the control socket is an abstract socket
  that every process in the network namespace can reach, unless SELinux stops it.

**What it would add over PRoot, all emulated inside the Sentry:**
- a PID namespace;
- System V IPC;
- uid/gid permission checks;
- an isolated loopback with `--network=none`.

Still missing: no CPU or memory limits, and with `--network=host` the same shared network as
PRoot. §11.1 maps each requirement against an Android app.

**NEEDS TEST** — The fork's no-namespace/no-chroot mode is the APK feasibility candidate.
Experiment F separates execution feasibility and isolation assessment. The source license is
Apache-2.0 (§9.4).

---

## 7. Capability matrix (deliverable 5)

**Legend:**

| Code | Meaning |
|------|---------|
| **S** | Supported |
| **P** | Partially supported |
| **U** | Userspace approximation |
| **K** | Requires privileged or kernel support |
| **X** | Experimental |
| **N** | Unsupported |
| **?** | Unknown or unverified |
| **—** | Not applicable |

**Columns:**

| Column | What it means |
|--------|---------------|
| Docker | Docker/runc on a conventional Linux host |
| pr | pr today (`main`) |
| pr+ | Candidate follow-up behavior. Experimental and deferred features depend on device results |
| PD | PRoot-Distro 5.10.x (in Termux) |
| CRI | PRoot CRI 0.0.1 |
| Doki | Doki's PRoot runner (in Termux) |
| DS | Droidspaces (rooted, custom kernel) |
| gV | gVisor systrap on Android, as gvisor-android allows it (no namespaces, no `chroot`). Its **X** means the fork implements it but no Android run shows it working |
| VM | VM-backed containers (Podroid, QEMU TCG or AVF) |

| Capability | Docker | pr | pr+ | PD | CRI | Doki | DS | gV | VM |
|------------|:------:|:--:|:---:|:--:|:---:|:----:|:--:|:--:|:--:|
| OCI image pull | S | S¹ | S | S | P² | S | N³ | N⁴ | S |
| Image digest verification | S | S | S | S | S⁴¹ | S | — | — | S |
| Image/container separation | S | N | X | S | S | S | N | — | S |
| Multiple containers per image | S | P⁵ | S⁶ | S⁶ | S⁶ | ? | P | — | S |
| Writable rootfs | S | S | S | S | S | S | S | X | S |
| Image configuration | S | P⁷ | P⁸ | P⁸ | P⁹ | P | N | —⁴² | S |
| Entrypoint and Cmd | S | N | ? | S | S | S | N | —⁴² | S |
| Interactive execution | S | S | S | S | N¹⁰ | S | S | X | S |
| Detached execution | S | P¹¹ | P¹² | S¹³ | S | S | S | X | S |
| Process tree management | S | U¹⁴ | U¹⁴ | U | P | P | K | X⁴³ | S |
| Container logs | S | P¹⁵ | U¹⁶ | N¹³ | P | S | ? | — | S |
| Persistent volumes | S | P¹⁷ | P¹⁸ | P | P | P | S | X⁴⁴ | S |
| Port publishing | S | N | ?¹⁹ | U²⁰ | N | U²¹ | K | X⁴⁵ | P²² |
| Independent networking | S | N | N | N | N | N | K | X⁴⁶ | S |
| PID isolation | S | N | N | N | N | N | K | X⁴³ | S |
| Filesystem isolation | S | U²³ | U²³ | U | U | U | K | X⁴⁴ | S |
| User and credential semantics | S | U²⁴ | U²⁵ | U²⁵ | N | U | S | X⁴⁷ | S |
| CPU/memory enforcement | S | N | N²⁶ | N | N | N²⁷ | K | N⁴⁸ | P²⁸ |
| Crash recovery | S | P²⁹ | P³⁰ | P | P | ? | S | ? | P |
| Security isolation | S³¹ | N | N | N | N | N | P³² | X³³ | S³⁴ |
| Stock Android compatibility | N | S³⁵ | S | P³⁶ | ?⁴⁹ | P³⁶ | N | X⁵⁰ | S³⁷ |
| No-root compatibility | N³⁸ | S | S | S | S | S | N | X⁵⁰ | S |
| No-Termux compatibility | — | S | S | N | S⁴⁹ | N | S | ?⁵⁰ | S |
| OCI Runtime Specification | S | N | N³⁹ | N | N | N | N | P⁴⁰ | S |

**Notes:**

1. Anonymous registry tokens only; gzip and xz layers (zstd refused). Device-tested through catalog
   installs.
2. Through `oci-client`: anonymous pulls only; gzip layers only; the platform is matched by OS and
   architecture, ignoring the variant; the whole image is held in memory and downloaded again on
   every pull; whiteouts are not applied when unpacking (§6.3).
3. Rootfs tarballs from its own repository.
4. `runsc` runs OCI bundles; pulling needs another tool.
5. Installing the same reference again under another alias reuses blobs but fetches the manifest
   again and extracts everything again.
6. A full private copy for each container; no shared storage.
7. `os`, `architecture` and `variant` only.
8. Env, Entrypoint, Cmd, WorkingDir and StopSignal (pr+); User only as an emulated uid (pr+ as an
   experiment; PD uses the uid from `passwd`, not the image's `User`).
9. Entrypoint, Cmd, Env and WorkingDir are parsed; the image `Env` is then dropped by a bug (§6.3).
10. `attach` and `exec` are `unimplemented!()`.
11. Command sessions inside the app under the foreground service (hr's gateway); the CLI has no
    detach.
12. Supervised by the app; never a daemon.
13. A double fork with stdio sent to `/dev/null`, so no logs.
14. End uses `TracerPid` with fallbacks and escalation. This tracks one tracer tree at a time.
    `--kill-on-exit` is a tracer cleanup behavior. Survivor handling needs device tests (§9.5).
15. A live sink callback only.
16. A bounded log file per container, written by the app.
17. `--custom-bind`; no named volumes.
18. Use approved writable binds initially. Generic named volume management is optional (§13).
19. `portmap` is present in source and absent from the pr build. It rewrites bind and connect.
    Fixed remapping is an experiment (§10.3).
20. `-p` shifts low ports by 2000 for bind and selected local connect/sendto calls (§10.3).
21. Userspace TCP/UDP proxies into the shared host network.
22. Forwards from the phone into the VM; real NAT inside the VM.
23. Path translation only. The default login binds the whole app data directory, so containers see
    each other. Not a boundary.
24. Fake root only; `--user` is cosmetic.
25. Emulated uid without permission separation. Non-root workloads need validation (§8.3, A).
26. Measurement only; per-process `setrlimit` at most, and that is advisory for a container (§11).
27. The stats call returns nothing.
28. The VM as a whole is capped; cgroups inside the guest.
29. Install markers survive; sessions are lost when the app process dies.
30. Records survive. Recover observed liveness and report an unknown exit when evidence is missing (§9.5).
31. A shared kernel with namespaces, seccomp and capabilities.
32. A privileged runtime; its README warns about this.
33. The fork runs without namespaces, `chroot`, `pivot_root` or the capability drop, and its gofer
    serves host paths. The Sentry and its own seccomp filter are the only layers left (§6.11). On
    Android there is no other way: apps get no user namespaces and no capabilities (§11.3).
34. The QEMU and AVF backends; not the UML backend.
35. Device-tested on Android 16 and 17.
36. Inside Termux. The F-Droid/GitHub build targets SDK 28, without W^X. The Google Play build
    targets SDK 37 and packages proot-distro (5.10.1) with proot's loader in `nativeLibraryDir` and
    a `linker64` exec wrapper (§11.2). Doki and udocker document Termux without naming a build. No
    device runs of either were found in the sources read.
37. TCG is slow; AVF on few devices and only with `adb` grants.
38. Rootless Docker needs user namespaces and capabilities inside them. GKI kernels are built
    without user namespaces, and SELinux denies apps every capability in any namespace (§11.3).
39. pr+ documents a subset translation and never claims compliance.
40. Upstream `runsc` implements the runtime spec. The Android fork reads OCI bundles but cannot
    apply their namespaces, cgroups, capabilities or uid mappings.
41. Verified by `oci-client`: the manifest against the reference and header digests, the config and
    every layer against their descriptors; stored layers are not checked again when used.
42. An engine's job: `runsc` runs `process.args`, `env` and `cwd` from a runtime bundle and never
    reads image configs.
43. The Sentry implements PIDs and process trees itself. On the host, every guest address space is
    an ordinary stub process of the app's uid.
44. Mounts are served by the gofer. In the fork the gofer runs unchrooted, serving host paths with
    the app's full file access.
45. With `--network=host`, services bind ports in the network namespace shared with every app.
    With `--network=none`, `runsc portforward` proxies a host port into netstack over the control
    socket. Neither was seen working on Android.
46. `--network=none` gives each sandbox its own netstack loopback, with no outside connectivity.
    `--network=sandbox` needs a network namespace and an `AF_PACKET` socket, which apps cannot
    have.
47. The Sentry checks uids and gids itself. On the host every file belongs to the app's uid, and
    the fork ignores `fchown` failures.
48. In-sandbox cgroups count usage only; limits need host cgroups
    (`g3doc/user_guide/compatibility.md`).
49. Built for Android with the NDK, but aimed at an `adb shell` session: `PROOT_TMP_DIR` is
    `/data/local/tmp`, `./proot` runs from the working directory, and its proot fork extracts the
    bundled loader there and executes it (§6.3). No Termux needed, but not usable inside an app;
    no recorded device run.
50. The recorded Termux runs failed, including a shell permission failure with a missing guest
    capability block (§6.11). APK execution from `nativeLibraryDir` is proposed in Experiment F.

---

## 8. Use cases, profiles and domain model

### 8.1 Primary use cases and smallest useful scope

| Use case | Capability that delivers value | Evidence and priority |
|----------|--------------------------------|-----------------------|
| Interactive distribution | Install or restore, persistent writable rootfs, login shell and PTY, established binds and session End. A terminal can exist without a service | **CONFIRMED** — supported today. Regression baseline |
| Embedded application | Deterministic image selection, ready/install status, exact argv/env/cwd, explicit profile bind, foreground lifetime, logs/output, readiness and predictable shutdown | **CONFIRMED** — hr already assembles these. rs needs a much smaller install-and-run path. **DECISION** — validate with these consumers first |
| Standalone service | Application image defaults, one designated main, explicit data location and listener, repeated start/stop with accurate exit and recovery | **NEEDS TEST** — demonstrate one service and one short command before committing to general management |
| Cooperating services | All of the above plus per-service parameters, distinct reachable endpoints, dependency readiness and a measured process budget | **DEFER** — run a two-service capacity experiment before designing stack management |

**DECISION** — The first increment can reuse `install`, private extraction and Android sessions.
Expose reliable install inspection and a structured foreground launch with app-selected binds
and stop settings. Validate with hr's gateway and one standalone image. Docker-style named
image and container inventories, retaining images offline, generic named volumes, published
ports, restart policies and orchestration are separate features. A reproducible install and
one launch do not require those interfaces.

### 8.2 Responsibility comparison for existing consumers

| Responsibility | Current pr | Current hr | Current rs | Recommended future owner |
|----------------|------------|------------|------------|--------------------------|
| Choose release/channel | Accepts one reference | `ImageRegistry` resolves the Hermes gateway channel to build tags and versions | Uses Alpine tag | **CONFIRMED** — consumer policy. hr owns channels and update selection |
| Resolve OCI descriptors and install | Resolves reference/platform, verifies digests, extracts, handles interrupted installs | Calls install with alias, maps progress/cancel and inspects marker/path | Installs Alpine if passwd path is missing | **DECISION** — pr owns OCI resolution, materialization and installed/partial/busy inspection |
| Provenance and cache cleanup | Source string, architecture, `clear-cache` | `image.properties` records builds, aliases and switch state. Clears cache after installs | No image update workflow in examined path | **DECISION** — pr records verified digest/platform and exposes cache status. hr owns active and rollback pointers and cache timing |
| Update, rollback and activation | Install and remove independent aliases | Checks free space, stages a second alias, switches gateway, retains previous alias and rolls back | None in current server path | **DECISION** — pr supplies safe create/remove and space facts. hr keeps activation, health, failure/rollback policy and retention count |
| Persistent application data | Writable rootfs, custom binds | Owns Hermes profiles, writes root env, mounts profile into the gateway | Course/server assets and setup controlled by rs | **DECISION** — pr validates explicit guest mounts. Consumer owns location policy, secrets, profiles and data migration |
| Long-lived command | Command session with shell string, output and foreground service | Gateway command specifies cwd, environment and argv. Health on port 8642. Also runs helper commands | Launches BusyBox httpd using a shell script through `:proot-engine` | **DECISION** — pr supplies structured launch and supervision where needed. Keep both existing entry points |
| Stop and readiness | End scans tracked tracees, sends signals and escalates | Gateway stop wait is 65 s. Readiness and gateway-specific behavior are in hr | Script uses `pkill -f` in the current path | **DECISION** — pr owns lifecycle mechanics and exit observations. Keep Hermes readiness, timeout and application shutdown policy in hr |

**NEEDS TEST** — Try the hr gateway with an explicit `/root` working directory,
`HERMES_HOME=/root/.hermes`, argv `["hermes","gateway","run"]`, one approved profile bind and
the existing stop budget. Verify update interruption, first health response, restart, rollback
and profile retention before replacing any production path. `ImageStore` could drop directory
and marker inference and duplicate OCI install bookkeeping. It still owns the transaction that
selects and activates a known-good Hermes version. One successful adoption before a management
UI provides evidence that the API is reusable. rs can adopt machine-readable install inspection
or argv launch independently if either reduces its glue. A session-core dependency needs a
demonstrated supervision benefit. Sources are §3.6, hr's `ImageStore.kt`, `ImageRegistry.kt`,
`HrApp.kt` and `HermesCommand.kt`, and rs's `TerminalActivity.kt`.

### 8.3 Distribution and application profiles

**CONFIRMED** — `install_oci` in `src/pr-cli/src/install.rs` applies layers, rejects a rootfs
without `/etc` and calls `write_config_files`. That writes Android DNS, hosts and environment,
adds Android accounts, and creates fake proc/sys data. OCI installs skip distro-specific
hooks. `login.rs` chooses a shell, reads passwd and `/etc/environment`, and uses fake root.
That pipeline changes the image before its own entrypoint sees it.

| Choice | Distribution | Proposed application profile |
|--------|--------------|------------------------------|
| Materialization | Existing preparation, incl. distro-specific hooks where applicable | Apply layers and validate type, ABI, permissions and bounded paths. Keep the image's filesystem semantics, including compatibility representation of hard links |
| `/etc` and shell | Current distribution checks. Login needs a compatible shell and name/home resolution | **DECISION** — allow an image without `/etc` or `/bin/sh`. Validate the chosen executable and its interpreter when one is required |
| `/etc/environment` | Existing generation and login merge | Use declared guest env. Preserve the file as image content. Existing values such as Android `PATH`, `PULSE_SERVER` or locale overrides can change behavior |
| `passwd`, `group`, `shadow`, `gshadow` | Existing Android account augmentation | Preserve file contents and symlinks. Resolve named users inside the guest only if supported. Numeric emulation can be evaluated without generated entries. Surface unsupported identity explicitly |
| `resolv.conf` and `hosts` | Existing DNS and hosts preparation | Preserve by default. **NEEDS TEST** — where DNS is required, try generated per-run resolver content bound at a validated guest target. Compare an explicit file fallback when a bind fails. Test symlinks, missing parents, resolver reload/network change and libc differences. Avoid rewriting a symlink target such as a guest-managed resolver |
| Proc/sys, devices and temp | Existing login binds and compatibility files | Add individual dependency-driven paths (§10.2). Creating a per-rootfs temp area or engine-owned resolver file is separate from distro setup |

Profiles are explicit at creation/launch-family selection. **DECISION** — keep existing
records in the distribution profile. Image contents alone cannot reliably select a profile.
A full distro can ship an application and a shell-based entrypoint can be a legitimate
application. The five categories in §12 test the differences. A static executable avoids an
ELF interpreter, but still depends on the loader, ABI and Android syscall behavior. A dynamic
distroless executable needs its guest interpreter and libraries even when it needs no shell.
There is currently no end-to-end shell-free app-image result.

### 8.4 Image, container, execution instance and process

```text
optional source index → selected platform manifest → config and ordered layers
                                     ↓
                  persistent container (ID, alias, private rootfs, resolved config)
                                     ↓ 0..many over time
             execution instance (ID, role, config revision, tracer, observed result)
                                     ↓
                              traced process tree
```

| Entity | Identity and lifetime |
|--------|-----------------------|
| Image | Immutable selected manifest digest with platform and verified descriptors. A tag is a movable reference. A source index may refer to several such images |
| Container | Stable engine-generated ID and user-visible alias. Configuration and writable filesystem persist across runs. Alias stays the current lookup and path contract. A removed and recreated alias gets a new ID |
| Execution instance | Unique ID for each attempt and container generation. Has a role (main, auxiliary, login), stdio/PTY, tracer identity and tracees. A terminal login is an instance even when the container has no main |
| Process | Host process identity, associated with one trace tree where observable. A PID alone is temporary. The designated main is the first guest process of the main instance, and uses host PID semantics |

**DECISION** — Permit at most one active main and multiple explicitly supervised auxiliary
instances. Application auxiliaries belong to a main generation. Main exit drains them and a
new generation waits for cleanup. Distribution logins are independent and may run with no
main. Ending a session ends its tree. A container-wide stop closes admission for that
generation and drains every registered tree in its scope. Shared rootfs concurrency does
not serialize application data writes. Two processes using the same database directory or
per-instance fake credentials/IPC can still conflict. [Command semantics](#93-command-semantics)

### 8.5 Materialization benchmark

**CONFIRMED** — The current full extraction uses absolute .l2s host targets. Moving or cloning
the tree requires correct target relocation. A new staging path can break the same links
when committed by rename. Use verified re-extraction as the baseline. **NEEDS TEST** — first
validate a final-path extraction guarded by a marker versus a prepared base copied to a new
destination with target rewriting. Do not publish either until permissions, link chains,
whiteouts, executable bits, rename/backup/restore and independent writes pass.

| Strategy | Measure or investigate |
|----------|------------------------|
| A. Re-extract verified compressed layers | Baseline cold and warm cache. Time verification, decompression, tar parse, file creation/write and sync separately |
| B. Copy a prepared base with .l2s rewrite | Count scan/rewrite I/O, validate both aliases and internal metadata, include retained base and peak temp bytes |
| C. Relocatable hard-link representation | **NEEDS RESEARCH** — relative-target and root-relative representations, preserving guest-visible link/readlink/stat/rename behavior, nesting, malicious paths and compatibility with old roots and backups |
| D. Immutable sharing and CoW | **DEFER** — measure storage pressure first. Copy-up, whiteouts, links, crash consistency and Android mount constraints would need a separate design |

Use the pinned BusyBox, Alpine and Ubuntu controls in §12 plus two concrete Hermes builds
(selected in experiment prep) for update/rollback pressure. Keep device, filesystem and image
pins fixed. Compare first install, warm repeated create and three coexisting roots, with
multiple repetitions, median/range, and cold/warm cache identified. Record wall-clock, CPU
user/system, peak process PSS/RSS where available, logical and allocated bytes, inodes,
compressed-cache/base footprint and peak free-space loss. Compare decompression to a discard
sink as a diagnostic and instrument extraction phases, since filesystem work can overlap
CPU work. Include interrupted create, ENOSPC, removal of one copy, data divergence and
backup/restore at a new path. Adopt B only if measured gains cover its extra space and
correctness costs. Existing hr figures in §3.6 are comparison context.

### 8.6 Download cache, offline image store and reclamation

**CONFIRMED** — Today the blob cache is disposable. hr clears it after install. A materialized
rootfs runs independently of those layers. **DECISION** — initially retain provenance and
launch defaults with the container and retain the current disposable blob behavior.
Later, distinguish deliberate offline retention from opportunistic downloads:

| Operation or state | Proposed meaning |
|--------------------|------------------|
| `install` | Fetch/materialize, using reusable cache entries. Preserve current storage expectations. No implicit offline pin |
| Explicit `pull` / offline retention | Record a verified image and make retention intent visible. Decide CLI spelling and quota after benchmark and consumer feedback |
| `images` | Report complete offline, metadata only or incomplete/corrupt, and distinguish a pin from a cache hit. Verify required config and layers when used. Report missing content and whether an online repair was attempted |
| `clear-cache` | Delete disposable downloads, including plugin archives, once released by live operations. Preserve provenance and active rootfs. If explicit retained storage is added, give it a distinct namespace or retention policy |
| `rmi` | Release the selected image reference/pin. Leave installed containers and their provenance available. Reclaim blobs only when unpinned, unused and eligible |
| `prune` | Reclaim unpinned images/blobs and abandoned staging. Respect live transactions, report reclaimed bytes and expose failures. An installed container's provenance alone grants no layer pin |

**DECISION** — Stage downloads in unique sibling temporary files, verify before publication,
and commit metadata with atomic replacement and file/directory sync appropriate to the
durability contract. Commit the reference last. Keep the previous usable record on failure.
An install using cache files registers or acquires read protection before first use and
retains it through materialization. GC and clear-cache take an exclusive barrier or honor
live per-blob leases plus lock-protected rechecks; a hard quota never reclaims a live lease.
Prefer one simple coarse store read/write lock initially, with per-digest writer serialization
for concurrent downloads. Avoid deadlock by acquiring store protection before any container
lock where both are needed and avoiding upgrades. Handle low space by reporting required
estimate and observed free/reclaimable bytes, releasing disposable entries outside the reader
lock, retrying safely when possible and leaving the previous installation intact. Space
estimates need margin for compressed data, extracted files, inodes and peak staging. Test
crashes at each publish point, concurrent pull/create/prune/clear-cache, cancelled transfers,
and a busy legacy cache caller before changing cache internals.

### 8.7 OCI identity, verification and configuration

**CONFIRMED** — A reference pinned to an index fixes those index bytes including the available
platform descriptors. Platform choice still selects one child manifest. A manifest pin fixes
one manifest. Its config descriptor identifies the exact config bytes; layer descriptors
identify stored layer bytes (typically compressed). Config `rootfs.diff_ids` are the ordered
digests of the uncompressed layer streams. The config digest and DiffIDs answer different
questions from the manifest and layer blob digests. OCI calls the config hash the ImageID.
Use the explicit name `manifest_digest` for the engine's platform image key. Media type,
digest and byte size belong to descriptors. Platform and annotations can be relevant to
selection and provenance.
See [OCI descriptors](https://github.com/opencontainers/image-spec/blob/v1.1.1/descriptor.md),
[image manifests](https://github.com/opencontainers/image-spec/blob/v1.1.1/manifest.md),
[image indexes](https://github.com/opencontainers/image-spec/blob/v1.1.1/image-index.md),
[image configuration](https://github.com/opencontainers/image-spec/blob/v1.1.1/config.md),
[distribution pulls](https://github.com/opencontainers/distribution-spec/blob/v1.1.1/spec.md).

OCI Distribution uses a tag or digest for the manifest request, and a digest for blob
requests. Negotiate supported manifest types with `Accept` and check the stored type against
`Content-Type`. Verify a pinned request against the body, and verify `Docker-Content-Digest`
against the response bytes if used. OCI recommends the first eligible index entry when
more than one matches. Define eligibility and tie-breaking explicitly before persisting
platform selection.

**DECISION** — Persist original and normalized reference, resolution time, requested and
selected OS/arch/variant, top-level digest/media type, selected manifest descriptor, config
descriptor and ordered layer descriptors with sizes and any annotations. Preserve verified
raw index (if resolved through one), manifest and config bytes when recording content.
Parsed data can be indexed separately. Reserialization changes digest-covered bytes.
Keep a small durable copy/snapshot of provenance and effective defaults with the container.
Tag moves, selection-policy changes and cache eviction then leave existing installations
identifiable. Resolve a different platform or a moved tag through a new explicit pull/create
or update. Never silently substitute architecture or a fresh tag during exact replay. Mark
old records with unknown digest and preserve existing reset behavior for tag-based installs.

Validate digest/size for each raw object before reuse, media types and schema, selected
platform against the config, ordered supported layers and DiffID correspondence while
decompressing. Compute a digest from tag response bytes and verify any advertised digest
against them. Treat attestation/unknown-platform descriptors as ineligible runnable images.
Reject malformed or unsupported data with the failing descriptor and gate. **NEEDS RESEARCH**
— audit pr's size enforcement, DiffID validation, index nesting and duplicate platform
handling before claiming this contract. See current verification coverage in §3.3.

| Representation | Role |
|----------------|------|
| Raw OCI config | Digest-addressed original document with unknown fields preserved. Docker-family metadata also stays in the raw record |
| Resolved container config | Validated profile, argv defaults, env, guest cwd, identity/stop intent and trusted caller-defined binds. Keep unset, empty and overridden values distinct where relevant |
| Runtime launch spec | One execution's effective argv and guest env/cwd, validated root and binds, effective identity/features, PTY choice and stop settings. PRoot options and host env are derived from trusted app/build data at launch |

**CONFIRMED** — PRoot-Distro uses reference/architecture manifest cache entries plus layer
blobs, full independent rootfs copies, and installed records with manifest/config objects.
Its `run` resolves Entrypoint/Cmd and WorkingDir through the login machinery and filters image
environment variables. Its shared login/container lock and per-session registry offer useful
coordination precedents, while its detached process behavior is Termux-specific. The parsed
installed JSON is useful for launch defaults. Byte-preserving verification and retained
provenance are explicit design requirements here. See the pinned inventory in §6.1 and
[PRoot-Distro's layout and workflows](https://github.com/termux/proot-distro/blob/master/STRUCTURE.md),
[run implementation](https://github.com/termux/proot-distro/blob/master/proot_distro/commands/run.py),
[environment builder](https://github.com/termux/proot-distro/blob/master/proot_distro/commands/login/env.py)
and [image removal](https://github.com/termux/proot-distro/blob/master/proot_distro/commands/remove.py).

---

## 9. Ownership, concurrency and lifecycle

### 9.1 Ownership by record and directory

**DECISION** — Retain the Android app as supervisor and use file locks for coordination
with short-lived CLI processes. Names and paths below are illustrative. Paths that consumers
already access remain compatible (§9.4).

| Data or behavior | Authority |
|------------------|-----------|
| `var/lib/pr/containers/<alias>/manifest.json`, rootfs creation/removal, install markers, `installed-rootfs/`, `dlcache/` and future image records | Rust owns storage operations, config validation and launch planning. Guests and authorized consumers write workload data in the prepared rootfs |
| Private runtime directory outside guest roots and default application binds, keyed by container and execution ID | Kotlin owns desired admission state, observations, hand-off journals and bounded logs. One writer under an elected supervisor lock if the app uses multiple processes. This state can survive Android process death while present |
| Stable lock files outside removable container dirs | Both participate in the same advisory kernel lock protocol. Lock acquisition grants coordination authority only. Durable journals and validated observations drive recovery |
| Foreground service, PTY, child wait and signals | Kotlin `:session-core` supervises, with `:proot-engine` and native PTY helpers for process primitives. Keep `:proot-engine` usable by rs |
| Tracing, syscall translation and guest compatibility | C. Feature settings come from the trusted plan. The tracer has no image-store or app lifecycle authority |

Rust is authoritative for whether creation committed and what configuration it produced.
Kotlin's live supervisor and validated process identities are authoritative for execution
observations. An observed exit can arrive before log and status persistence. A persisted
`running` record is a historical observation. Destructive storage operations depend on
the lock protocol and recovery state. They use neither GUI state nor a stale PID as a permit.

### 9.2 Coordination without a daemon

**DECISION** — Use stable, app-private lock files that are never unlinked during removal.
Use one interoperable lock primitive such as `flock` across Rust and Kotlin/native. A Java
record lock and a Linux `flock` can be different locks. Require matching paths, ordering and
lifetime across all updated entry points. Lock implementation and crash windows are
**NEEDS TEST** in the APK. One candidate protocol follows.

1. **Create, remove and replacement** take the per-alias admission lock and an exclusive
   filesystem-use lock. Recheck the container ID, install marker and runtime recovery fence
   under the locks. Keep the old marker/cleanup behavior for legacy roots. A busy launch or
   unresolved recovery yields a distinct busy/recovery error. The app can explicitly stop,
   await confirmed drain and retry `remove`. The CLI performs no implicit kill. Reset,
   restore, rename and consistency-sensitive backup require analogous exclusion. Container
   publication waits for valid materialization and complete records. Interrupted work stays
   undiscoverable as a ready container.
2. **Start, exec and login** take the admission lock, validate rootfs generation, and
   reserve a unique instance before spawn. Take shared filesystem-use protection before
   spawn and hand it off without a gap through a lifetime lease held during execution.
   Recheck admission, active-main slot and expected generation. Batch no unrelated waits
   under the admission lock. Another start returns busy/already-running, or can be
   idempotent when the exact request ID matches.
3. **Stop and main exit** mark that generation draining under the admission lock before
   taking a snapshot of attached instances. A concurrent launch either registered before
   the fence and is drained, or sees the fence and fails. An in-flight spawn must reconcile
   with the fence before releasing its reservation. Drain auxiliaries and signal the main
   according to its validated stop policy, then escalate on timeout and reap. Persist the
   outcome and reopen admission only after verified cleanup. A timed-out or unknown tree
   retains a recovery fence. Serialize main exit, explicit stop and user-triggered End
   through the same state machine so late callbacks cannot overwrite a newer generation.
4. **Crash windows** need a durable pre-spawn reservation, specific child identity and a
   verifiable hand-off. Test a lifetime FD held by the tracer across Rust's exec if the child
   FD policy permits it, with no leak to arbitrary guest programs. Test recovery when the
   parent dies between reservation, spawn and PID publication. Loss of a tracer's lease
   alone does not prove that all tracees vanished. Keep the recovery fence until dead/live
   can be resolved, or keep that root quarantined from destructive operations. A live child
   that cannot be attributed reliably stays visible as unresolved. Avoid broad UID kills.
5. **Store locks** precede admission and filesystem-use locks when both concerns are needed
   (§8.6). A conflicting command releases promptly and returns busy. Lock ordering applies
   to cleanup as well. GC reads leases and pins, updates ref state transactionally and
   rechecks before reclaiming. It never removes a rootfs to reclaim image blobs.

The safety guarantees apply only when all involved callers honor the protocol. **NEEDS RESEARCH** — audit all destructive/read paths including app UI cancellation, reset,
backup/restore/copy and older vendored launchers. Keep existing workflows during rollout and
avoid mixing an uncoordinated older binary with a new managed root. Lock state prevents
accidental races among cooperating engine processes. Guest-facing bind policy is a separate
concern (§10.2).

### 9.3 Command semantics

**DECISION** — Use `launch` for the internal Rust primitive and launch-plan action.
Reserve `start`, `run` and managed `exec` for the engine API backed by supervision.
Keep `login` as its own public-compatible CLI action. These are candidate API names.

| Operation / layer | Preconditions | Persistent state changes | Runtime state changes | PRoot instances created | Lifetime | Expected exit behavior |
|-------------------|---------------|--------------------------|------------------------|-------------------------|----------|------------------------|
| `create` / Rust storage | Verified source or offline complete image, free alias and space | Commits rootfs/config and ID, or leaves recoverable partial state | None | 0 | Until commit/error | Create success or typed storage error |
| `launch` / internal Rust | Prepared root, validated spec, execution reservation for managed launches | None | Replaces CLI with tracer for one instance | 1 | Foreground tracer lifetime | Startup error or observed wait result. Supervisor interprets it |
| `start` / engine | Created app container with valid main config, no active/draining main. Interactive selection needs PTY or explicit stdin handling | Config persists, new execution observation | New main generation | 1 | Foreground attached or supervised after caller returns | Attached caller observes completion. Background start returns instance ID/admission result, readiness and final exit are separate |
| `run` / engine | Inputs for create and start | Same as create. Leave committed container available if launch fails | Same as start | 1 on launch | Same as start | Return distinguishable create error, launch error or observed exit |
| `exec` / engine | Active managed main, open admission in the same generation, explicit guest argv | No config change. Writes to rootfs/data persist | Adds an auxiliary with separate tracer state | 1 | Command completion or drain on stop/main exit | Own exit result, recorded independently. Stopped main rejects exec |
| `login` / legacy CLI and distribution UI | Ready distribution or explicitly compatible shell-bearing environment, valid shell and login setup | No config change. Guest writes persist | Independent session, including when a main is absent | 1 | Terminal or shell command completion/End | Existing shell exit/termination behavior. Managed application roots require the application profile and its admission rules |
| `attach` / engine | Live instance with retained stream/PTY | None | Connects to an existing stream | 0 | Until detach or instance end | Attach/detach result and instance exit when observed |
| End session / supervisor | Identified live session | No config change. Exit observation may be recorded | Drain one instance. Ending the designated main also triggers main-generation cleanup | 0 | Through graceful/forced drain bound | Distinguish observed completion from timeout |
| `stop` / engine | Container ID, serialized generation ownership | No config change. Record stop intent and observations | Close admission, drain all scoped instances and release leases after observation | 0 | Until drained or recovery needed | Idempotent for an already drained container. Return unknown/timeout when applicable |
| `remove` / Rust storage | Exclusive use lease, completed recovery, matching ID | Remove record and rootfs with recoverable marker. Preserve explicitly external data unless selected separately | None | 0 | Until commit/error | Success or typed busy/recovery/storage error |

A short-lived default command can complete before the caller attaches. Use waitable exit
observations. Interactive defaults use an explicit PTY or stdin policy. Service health is a
probe on top of process lifetime. Separate instances share the filesystem and host network,
and do not join a tracer, fake credentials or emulated IPC state.

### 9.4 Supported interfaces, migration and licensing

**CONFIRMED** — `hr` and `rs` pin vendored versions and exercise CLI arguments, exit
behavior and the filesystem layout in §3.6. Treat consumed spellings, one-string shell vs
multi-argument quoting, install/list output where parsed, exit behavior, alias rules,
marker/rootfs paths, cache/reset semantics, Kotlin (including Java) constructors and
legacy session keys as supported contracts until consumers migrate. Internal native
command wiring and the new runtime storage layout can remain internal.

**DECISION** — Add versioned JSON from its first consumer-facing use. Use a versioned
success/error envelope with a stable machine code, operation/phase and optional typed
details. Keep human text and existing process exit behavior for legacy invocations.
Candidate codes include `INVALID_REFERENCE`, `UNSUPPORTED_PLATFORM`, `IMAGE_INCOMPLETE`,
`DIGEST_MISMATCH`, `INSUFFICIENT_SPACE`, `CONTAINER_BUSY`, `RECOVERY_REQUIRED` and
`UNSUPPORTED_CONFIG`. Guest exit (code/signal/unknown) stays distinct from engine error.
Reserve new IDs for managed executions independently of legacy alias/session keys.

Load old records lazily as distribution profile with unknown provenance fields. Avoid
rewriting legacy records when reading. Prefer additive fields or versioned sidecars after
reader tests. Preserve supplied fields on round-trip and keep old path readers working
for legacy-compatible roots. New minimal application roots may lack passwd and cannot be
advertised to old consumers as login-ready distributions. Check backup, restore and
rollback with mixed versions. Retire a contract after both pinned consumers have adopted,
supported downgrade/recovery is tested and an announced deprecation window has elapsed.
A single update cycle alone gives no such evidence.

**NEEDS TEST** — Reuse CLI tests, Kotlin/Java constructor and session-key tests, hr's
`ImageStoreTest`/`HermesCommandTest` and rs's Alpine install/server path as regressions.
Pin old pr binaries or fixtures for install/no-op/partial/cancel/remove/cache cleanup,
actual shell escaping, attach/End, and shape/unknown-version JSON tests. Add device smoke
checks for the old paths and comparison with the new launch. Verify mixed-version refusal
or compatible behavior before enabling managed launch in a previously shared directory.

**CONFIRMED** — pr's license map identifies Rust as GPL-3.0-or-later, C as GPL-2.0-or-later
and Kotlin as MIT, with separate native executables. The C binary linked with talloc has
additional LGPL/GPL distribution obligations described there. **DECISION** — borrow
architectural ideas and validate behavior independently. Before code reuse check source
headers and provenance, destination license compatibility and redistribution requirements.
GPL code copied into an MIT module cannot simply be shipped under the module's MIT label.
A separate executable protocol preserves the existing boundary. **NEEDS RESEARCH** —
review any proposed linking/extraction and corresponding-source/notice obligations at
release time. [pr license map](../LICENSE)

### 9.5 Runtime state and Android recovery

| Field | Meaning |
|-------|---------|
| Desired state | Accepted intent for this generation, such as run or stop. No implicit restart policy |
| Last observed state | Persisted start/exit/stop observation with time, source and generation |
| Current observation | `starting`, `live`, `draining`, `absent` or `unknown` based on current evidence. `absent` requires a checked scope |
| Exit outcome | Exit code, observed signal, completed graceful or forced stop with corroboration, or `unknown`. A stop request and a historical app-exit event can be recorded as context |

**CONFIRMED** — Android's Task Manager Stop removes the app process and gives it no callback.
An app-level `ApplicationExitInfo` reason is useful context and cannot supply per-tracee
wait status. The service's `onDestroy` cancels its observer and releases the wake lock.
That callback does not end trees. PRoot `event.c` sets trace/fork/exit ptrace flags and
does not request `PTRACE_O_EXITKILL` in the checked configuration. `--kill-on-exit` and
Kotlin End act on tracees while their respective cleanup paths execute. AOSP separately
discovers and trims phantom processes, and some policy paths kill the related app/process
group. These mechanisms are insufficient evidence that every child dies synchronously
with every app exit. [Android Task Manager](https://developer.android.com/develop/background-work/services/fgs/handle-user-stopping),
[AOSP phantom-process implementation](https://android.googlesource.com/platform/frameworks/base/+/a42e14ce6379/services/core/java/com/android/server/am/PhantomProcessList.java).

**DECISION** — On launch, reconcile each unfinished reservation under the admission lock.
Use PID plus process start time, boot identity and UID, with live process handles/pidfds
where supported. Confirm tracer/tracee association and recheck identity immediately before
any signal. Unavailable proc fields, unresolved spawn or PID reuse require an explicit
unknown result. A matching live instance is surviving/unmanaged until it can be safely
supervised or drained. A confirmed gone tree with no wait result is interrupted with
unknown exit. Even a recorded `128+signal` tracer exit code may be ambiguous without
direct status evidence. No automatic restart. **NEEDS TEST** — verify PID/FD observability,
identity races and cleanup for app-only death, service-only stop, independent tracer/child
kill, Task Manager stop, force stop, swipe and reboot. Evaluate parent-death handling or
ptrace exit-kill as candidate cleanup mechanisms only after observing survivor cases,
including launch windows and nested tracing compatibility.

---

## 10. Launch, security, networking and capabilities

### 10.1 Direct execution and the three environments

**CONFIRMED** — `ProotLauncher.kt` and `PrCliCommand.kt` supply host paths and settings.
Today `login.rs` clears and rebuilds one environment for PRoot. C initializes binds and
cwd, resolves the guest executable via `initialize_exe`/`which` (which can use process
`PATH`), forks, starts tracing and calls `execvp` for the first tracee. The child
inherits the tracer environment. `translate_execve_enter` expands shebangs, reads ELF and
selects a trusted loader using `PROOT_LOADER[_32]` from the tracer. The loader handles
static and interpreter-backed paths differently. `execve/ldso.c` and the QEMU path have
additional `LD_*` handling. Direct first-tracee execution is distinct from a Bionic guest
program executing a distro binary later, which has a documented `ENOSYS` caveat.
Sources are `src/proot/src/cli/cli.c`, `path/path.c`, `tracee/event.c`,
`execve/enter.c`, `execve/ldso.c` and [the APK loader design](targetsdk35-compatibility.md).

| Environment | Source of values and proposed boundary |
|-------------|----------------------------------------|
| Android host / CLI | App-owned absolute executable paths, `APP_PREFIX`, `APP_HOME`, `APP_PACKAGE`, app-derived DNS and minimal Android values required by the launch path. No image interpolation or app secrets forwarded implicitly |
| PRoot runtime | Explicit allowlist from verified native-library and app-private paths. Includes loader, temp dir, link2symlink store and required runtime flags such as `PROOT_NO_SECCOMP`. Keep runtime PATH and Android configuration trusted. Image config never sets PRoot argv, env, FDs or native loader paths |
| Guest application | Guest profile defaults < image `Env` < persistent caller overrides < per-execution overrides. Higher precedence replaces lower by key, including an explicit empty value. Allow explicit removal in overrides if needed. Derive actual `PWD` from validated cwd and reserve it for the launcher. Preserve explicitly assigned `HOME`/`PATH` subject to guest-only resolution |

**DECISION** — Validate config shape and types, nonempty argv[0], env entries split at
the first `=`, nonempty keys with a documented portable syntax, no NULs, argument/env
size bounds and deterministic last-wins duplicate handling. Preserve values literally.
Reserve `PROOT_*` and app-internal control keys for trusted runtime configuration.
Reject an attempted reserved override with a clear error. Resolve bare commands using
the effective guest PATH in the virtual filesystem after cwd/binds validation, or
require an absolute guest executable in the first trial and compare the two. Resolve
relative guest paths inside the selected root and validated binds. An optional cwd defaults
to `/` when absent, null or empty, and a requested nonexistent cwd is a launch error. Avoid PRoot's current silent
fallback. Use Entrypoint + Cmd, let user-supplied args replace Cmd, and allow an explicit
entrypoint replacement. Missing effective argv is a config error. Keep shell syntax
literal unless the selected image/caller explicitly supplies a shell as the program.

**NEEDS TEST** — Pass a bounded guest environment to PRoot via a private control channel
and apply it to the first traced `execve` or its child-side launch path after the tracer
has read trusted startup settings. This is a design candidate. The translated exec into
the Android loader is itself a host exec boundary. Verify that host dynamic linker,
loader startup, helpers and Android-specific exec transitions see trusted env only.
If necessary, inject guest env after loader exec at the guest stack/auxv hand-off. Compare
this with an engine-owned native guest trampoline only if it actually preserves those
boundaries. Both candidates can avoid `/bin/sh` and `/usr/bin/env` inside the image.
Keep image `LD_*` out of host exec environments. Support guest-only `LD_LIBRARY_PATH`
when verified with a dynamic fixture. Evaluate guest `LD_PRELOAD`/`LD_AUDIT` against
every affected exec route before permitting them. Fail clearly for fields the validated
path cannot honor. PRoot-Distro's coarse `LD_*` blocklist is a reference for a shared-env
design. Test a guest library search path, reserved-var rejection, no host env leakage,
no host PRoot settings in the guest, shell and no-shell cases, native and script
entrypoints, and subsequent guest exec. Until separated execution is verified, use
reviewed explicit values in the feasibility harness.

OCI `User`, `StopSignal`, `Volumes`, `ExposedPorts` and labels are inputs or metadata.
Apply a validated stop signal to the main process with an explicit grace policy.
A declared user requiring unsupported credentials should fail with an explanation or
require an explicit user override. Binds and listener exposure require trusted caller
configuration. The OCI Runtime Specification is a vocabulary reference for args/env/cwd.
The PRoot launch spec implements only the supported subset (§7).

### 10.2 Minimal binds and threat model

**CONFIRMED** — Current `login --isolated` removes broad default app data, Android
system and shared-storage binds. It still applies custom binds and retains host
`/dev`, `/proc`, `/sys` and compatibility binds, including `/dev/shm` backed by the
rootfs temp directory. This reduces reachability through ordinary translated paths.
PRoot tracees retain the app's real UID and Android policy, share host process and
network resources, and can access any explicitly exposed writable paths. A malicious
workload must be assumed capable of affecting same-UID data/processes where host policy
permits or translation provides access. These profiles provide filesystem virtualization
and compatibility. They offer no supported security boundary within the app.
Source is `src/pr-cli/src/shared.rs::build_proot_args` and §11.

**DECISION** — Call the application profile's default `minimal-binds`. Start with the
guest root, required trusted loader mechanism and only stdio FDs. Add individual device
nodes such as null and random as demonstrated, and PTY support for interactive runs.
Evaluate proc, sys, shm, temp and a resolver file separately, based on actual failures.
Bind app-owned data only at an explicitly approved guest path. Keep engine metadata,
app prefix, private cache and shared storage out of the guest plan by default. Resolve
and validate host source paths under trusted roots and guest targets under the planned
filesystem. Verify safe traversal through symlinks and hard-link metadata and ownership
of runtime FDs. Preserve legacy login binds for consumers depending on them, including
Android/system tooling and shared storage workflows. **NEEDS RESEARCH** — inventory
actual hr/rs and distro dependencies before migrating them to the new profile.
**NEEDS TEST** — use harmless sentinel files and FD inspection in a disposable app
namespace to validate exposure and normal guest writes, then test DNS, dev/proc/shm and
PTY needs. Publish application launch as a trusted-image workflow after compatibility
and security review. Executing adversarial images as a sandboxed service is **DEFER**.

| Property | Meaning |
|----------|---------|
| Integrity | Verify bytes against expected digests and sizes. A tag resolved over TLS and verified against its own descriptors still depends on the selected publisher/reference |
| Authenticity and trust | Publisher identity and workload trust require an independently trusted digest, signature verification or explicit user/consumer trust policy. Define verification policy separately if needed |
| Filesystem virtualization | PRoot translates paths and applies validated binds. Least exposure helps ordinary workloads avoid accidental host writes |
| Security isolation | Kernel or comparably assessed security boundary with a supported threat model. PRoot application profiles advertise none between same-app workloads |

### 10.3 Ports and shared networking

**CONFIRMED** — This pr build includes `port_switch` (`-p`) and compiles SysV IPC.
`portmap` exists in the tree but is absent from the build list. The code handles both
`bind` and `connect` (and the legacy `socketcall` variants) for AF_INET and AF_INET6.
Its map changes the port and leaves the address intact. The key is the port alone, with
no protocol or address selector. It does not reverse-map ordinary `getsockname` output.
Netcoop mode asks for port 0 for eligible binds and chains an internal `getsockname`
on the listen path to learn the assigned port. This has no equivalent discovery for
ordinary unconnected UDP traffic. The fixed map also leaves `sendto`/`recvfrom` alone.
Review sockaddr lengths and unmapped/Unix cases before enabling it. Sources are
`src/proot/src/GNUmakefile` and `extension/portmap/{portmap,map}.c`.

**CONFIRMED** — `port_switch` shifts positive ports below 1024 by 2000 for IPv4/IPv6
bind, and for connect/sendto to exactly `127.0.0.1` or `::1` in the checked code.
It gives both nginx instances the same shifted port for the same original port.
It does not choose an interface. Combining it with portmap has order-dependent potential
for a second rewrite. **DECISION** — keep them mutually exclusive until the actual hook
ordering and collision behavior are validated. Use a separate long option if a fixed map
is adopted. [Current port_switch source](../src/proot/src/extension/port_switch/port_switch.c)

| Mechanism | Strength | Limits and initial use |
|-----------|----------|------------------------|
| Application-level settings | Direct high loopback port, separate per-service config, ordinary socket semantics and no extra proxy | Needs app support and overrides. First choice for rs, nginx, Redis and PostgreSQL trials |
| PRoot syscall port remap | Two tracers could map guest bind 80 to different free host ports, each with separate rules | Each guest's kernel socket reflects its host port. Connect rewrites can also alter outbound destinations on that port, including remote HTTP. An exec in another tracer needs consistent settings or the real endpoint. Loopback depends on the requested bind address. Fixed map leaves collisions to the kernel |
| Userspace TCP/UDP proxy | App can choose a front-end address/port and receive clear bind errors. Can target configured high loopback backends without changing outbound syscalls | Workers, copy and buffering cost, connection endpoints change. UDP needs packet/peer/timeout management. Proxy cannot grant low-port privileges to itself or fix a guest that insists on binding the same occupied port |

**NEEDS TEST** — test two listeners on different mapped ports, `getsockname` output
and self-connect to logical and actual ports, host and separate-tracer access, remote
destination preservation using a controlled endpoint, collision/`EADDRINUSE` including
reuse/wildcard options, and loopback vs LAN reachability. Compare IPv4, IPv6 (including
dual-stack), TCP, connected UDP and unconnected `sendto`. Confirm device low-port
policy by actual APK binds on stock releases, including whether
`ip_unprivileged_port_start` is readable and how it relates to observed behavior.
A loopback bind still lets other permitted apps on the device connect. None of these
mechanisms gives per-container network namespaces or NAT. Ship application port
overrides first if they satisfy the target workloads. Defer generic publishing unless
the tests demonstrate a concrete need.

### 10.4 Evidence-based capability contract

**DECISION** — Report build facts separately from device and launch results. A compact
descriptor has a schema version and entries with mechanism, scope, build availability,
effective device/config state, and validation evidence. Keep theoretical support and
source-only extensions in research documentation. New keys should not change the meaning
of earlier values. Preserve unknown values safely.

| Evidence dimension | Source and example |
|--------------------|--------------------|
| Implemented and built | Generated from build flags, versions and native feature inventory. `portmap` is source-only here. `sysvipc` is built |
| Device availability | `available`, `blocked` or `unknown` with a cause. Probe safe OS-dependent facts such as proc/identity observability and loopback socket handling in the actual APK context |
| Container and instance | `enabled`, `disabled`, `unsupported` or `experimental` with reason and scope. A SysV flag requests emulation scoped to one tracer tree. Sharing across instances is unsupported by that mechanism |
| Validated behavior | Record probe or conformance test ID, build, Android environment, image/config scope and outcome. A compiled feature, an enabled flag and a passing test are independent facts |

Conformance covers direct argv/env and loader correctness, signal/stop and recovery,
IPC behavior within and across tracers, bind semantics, port remap and relevant image
assumptions. Keep persistent probe caches tied to binary/build, ABI, OS/kernel and
relevant device policy. Invalidate on changes. Scope workload results to image digest
and launch settings. Label stale and untested features explicitly. Runtime probes are
small, read-only or self-contained. Capability reporting should not start another
container or promise a specific process budget. Use the descriptor to explain why a
run was blocked and what was validated. PRoot PID namespace, real credentials, separate
network, read-only bind enforcement, container resource limits and security isolation
remain unavailable in this model.

---

## 11. Android-specific constraints and risks (deliverable 9)

| # | Constraint | Effect on container features | Evidence | Response |
|---|------------|------------------------------|----------|----------|
| 1 | W^X for targetSdk 29 and later | Guest ELF files in app data use the PRoot loader. Trusted host executables can be packaged in nativeLibraryDir | doc+impl+device (docs/targetsdk35-compatibility.md) | Reuse loader and validate direct launch |
| 2 | Zygote seccomp filter | SIGSYS handlers. Untranslatable path syscalls (`openat2`, `fchmodat2`, `*xattrat`) get ENOSYS. SysV IPC calls are not in the app allowlist, so they reach the default handler and get ENOSYS (by reading the code; not tested) | impl+test+device (syscalls suite); docs/important-notes.md | Watch new images; enable `--sysvipc` per container as an EXPERIMENT |
| 3 | `mount`, `umount2`, `chroot`, `sethostname`, `setuid` family blocked for apps; no user namespaces, and no capabilities inside one (§11.3) | No namespaces, overlayfs or hostname; identity can only be emulated | `vendor/bionic/libc/SECCOMP_BLOCKLIST_APP.TXT` (bionic `731631f`, 2025-03-26); GKI `gki_defconfig`; `system/sepolicy` `private/app.te:524` | UNSUPPORTED |
| 4 | `link()` denied | Hard links stored through `.l2s`; a rootfs cannot be relocated; copying it needs a rewrite | doc+impl+device | REUSE; BORROW the rewrite |
| 5 | Phantom-process trimming (Android 12+) | AOSP starts at a configurable 32 tracked children system-wide. Tracers, workers and helpers add pressure | AOSP source (§12 D), existing background session notes | Measure stock capacity before multi-service management |
| 6 | `specialUse` foreground service, `START_NOT_STICKY`, Task Manager Stop (Android 13+) | Service loss and app death are distinct. Task Manager Stop gives no app callback | doc+impl (§9.5) | Observe recovery and tree cleanup |
| 7 | Doze and vendor battery savers | Screen-off, wake lock and network behavior depend on device policy | recorded device check in background session notes | Test sustained services under stock settings first |
| 8 | App process death | In-memory supervision is lost. Tracee survival and exit outcome need reconciliation | impl+doc (§9.5) | No automatic restart. Test cleanup and record uncertainty |
| 9 | Networking | Shared host network and loopback. A wildcard listener may expose the service on LAN. Low-port behavior varies with policy | doc+impl (§10.3) | Test stock devices. Start with application-configured loopback ports |
| 10 | DNS | Android-derived resolver configuration for distribution login | impl+test | Keep legacy behavior and test explicit DNS for applications (§8.3) |
| 11 | VPN-based networking | A `VpnService` captures traffic for a whole app or device; one VPN at a time; needs user consent; does not separate containers | — | DEFER / UNSUPPORTED as container networking |
| 12 | A userspace network stack (gVisor netstack) | Under PRoot it would need every socket syscall redirected: a large project. box's to-do list describes such an extension, unbuilt. Inside gVisor, netstack needs no privilege only as a loopback-only stack (`--network=none`). With outside connectivity it needs a network namespace and an `AF_PACKET` socket (§11.1). Its `fdbased` endpoint could run on a `VpnService` TUN descriptor, but `runsc` has no way to take one | doc (box `TODO.md`); impl (gVisor `runsc/sandbox/network.go:86-110`) | DEFER |
| 13 | Storage | Only app-private paths; scoped storage limits `/sdcard`. Storage Access Framework documents are content URIs, not paths, so they cannot be bound | doc | Volumes in app storage; SAF import/export by copying (EXTEND later); SAF binds UNSUPPORTED |
| 14 | Unix sockets | proot translates socket paths. Abstract sockets bypass the filesystem and are shared by every container in the app | upstream proot behaviour | Document |
| 15 | Same uid | Broad default login binds expose app data, and processes share the app's real uid | impl | Minimal application binds reduce accidental exposure (§10.2) |
| 16 | Resource controls | No cgroups. `setrlimit` is per process (`RLIMIT_NPROC` counts the whole app's uid, so it is harmful as a container limit). `nice` is possible. Usage can be read from `/proc` per tracee | — | Enforcement UNSUPPORTED; measurement EXTEND; label it "advisory" |
| 17 | 16 KB pages | Binaries are linked with `max-page-size=16384` (`scripts/build.sh:257`, `src/pr-cli/.cargo/config.toml:3`) | impl; no recorded run on a 16 KB device | Add a device run when one is available |
| 18 | Performance | ptrace costs a context switch per syscall; servers have not been measured | — | Experiments A and C |
| 19 | Store distribution | Google Play's yearly target-API requirement and its rules on downloading executable code apply to a store release. pr targets 35 (Podroid targets 36) | — | Review separately; not a technical blocker for this design |
| 20 | Consumers lag | hr and rs pin older pr commits | §3.6 | Additive rollout with tested adoption gates (§9.4) |

### 11.1 What gVisor needs from Android

This maps upstream gVisor's requirements (§6.11) against an app process at targetSdk 35: zygote
seccomp filter, SELinux `untrusted_app`, W^X on app data, the phantom-process limit, and (per the
only device evidence) no user namespaces. The "gvisor-android" column says what the fork changed.

**Evidence levels in this table:**
- *code*: read in the source here;
- *pr device*: pr's own phone runs;
- *fork log*: the fork's committed debug logs from Termux on one phone;
- *unverified*: no evidence either way.

| Requirement (upstream) | Where upstream needs it | Android app, targetSdk 35 | gvisor-android | Evidence |
|------------------------|-------------------------|---------------------------|----------------|----------|
| Run `runsc`, and re-exec it as gofer, sandbox and helpers | `runsc/cmd/sandboxsetup/process.go`; `container.go` | Exec is allowed only from `nativeLibraryDir`, so `runsc` must ship as a `lib*.so`; the release binary is 120 MB. Re-execs of `/proc/self/exe` resolve there. A static binary like `runsc` cannot use the `linker64` workaround either (§11.2) | Uses the real path of `/proc/self/exe` | W^X: pr device. `runsc` in an APK: unverified (the fork ran from Termux's home directory, which targetSdk 28 allows) |
| `ptrace` of the Sentry's own child stubs | `pkg/sentry/platform/systrap/subprocess*.go` | `ptrace` is in the app allowlist, and an app may trace its own children | unchanged | pr device (proot relies on it); fork log (a stub started) |
| Seccomp `SECCOMP_RET_TRAP` filters in the stubs | systrap `README.md` | `seccomp` is in the app allowlist (`SECCOMP_ALLOWLIST_COMMON.TXT:34`). Filters stack: the zygote filter traps or allows, and a trap from either becomes SIGSYS for the stub | unchanged | code; fork log ("User syscalls will be trapped by seccomp") |
| The Sentry's own seccomp filter (built for each configuration; 97 syscall names in the arm64 sources) | `runsc/boot/filter/config/` | Installs on top of the zygote filter | unchanged | fork log (80 syscalls, "Seccomp filters installed") |
| Every host syscall the Sentry makes must also pass the zygote filter | the Sentry as a whole | The Sentry filter in the logged run (`--network=none --directfs=false`; "80 syscalls") lists 78 distinct syscall numbers. Each was mapped to its name (bionic's arm64 `unistd.h`) and checked against bionic's app allowlist at each release tag (the `SYSCALLS.TXT` and `SECCOMP_*` files of `android-10.0.0_r1` … `android-16.0.0_r4`, minus the app blocklist), all are allowed from Android 11 on. Android 10 lacks `statx`. `mseal`, which systrap calls before the Sentry's filter exists, is allowed only from `android-16.0.0_r1`. The gofer's logged filter (71 syscalls) also allows `accept`, which no release's app filter allows (bionic uses `accept4`); whether the gofer ever calls it was not established | Skips `mseal` on Android | fork log: SIGSYS on `mseal` killed the sandbox process; allowlists: code |
| Optional kernel features: seccomp user notification, syscall user dispatch | systrap | Depend on the kernel; both fell back on the logged device | unchanged | fork log |
| A memfd for guest memory, mapped executable into stubs for code the guest generates (JITs) | `runsc/boot/loader.go:1292`; `systrap.go:434-447` | `memfd_create` is in the allowlist. Whether a memfd may be mapped executable varies: pr's notes report a vendor kernel that labels memfds non-executable (they also note that Android 14 seals new memfds against exec by default, but that concerns `execve`, not executable mappings) | unchanged | pr doc (docs/targetsdk35-compatibility.md); for gVisor unverified |
| Guest executables mapped from the gofer's host file descriptors | `pkg/sentry/fsimpl/gofer/regular_file.go:672-698` | An executable `mmap` of `app_data_file` is what pr's loader does at targetSdk 35. Only `execve` is refused | unchanged | pr device (loader); unverified for gVisor. The fork's second log failed earlier, in the Sentry's own permission check while opening `/bin/sh` (§6.11), so it says nothing about mappings |
| A user namespace (any non-root start) | `sandbox.go:1399-1510`; `MaybeRunAsRoot` | Not available to apps (§11.3): GKI kernels are built without `CONFIG_USER_NS`, and SELinux denies apps every capability, including inside a user namespace. On the logged device `/proc/self/ns/user` did not exist | Carries on as the app's uid | kernel config and policy: primary sources; fork log |
| New cgroup, IPC, mount, UTS and PID namespaces for the sandbox; network too unless `--network=host`; the same for the gofer | `sandbox.go:1362-1390`; `container.go:2008` | Need `CAP_SYS_ADMIN`, which apps never hold, not even in a user namespace (§11.3). GKI kernels also build without `CONFIG_PID_NS` | All skipped | code; policy; fork log ("Running sandbox without chroot", `Cloneflags:0`) |
| `mount`, `pivot_root`, `chroot` for the minimal root and the gofer | `sandbox.go:1443-1455`; `cmd/gofer.go:369`; `sandboxsetup/gofer_mount.go:290` | `mount`, `umount2` and `chroot` are in the app blocklist (`SECCOMP_BLOCKLIST_APP.TXT:40-45`), so they raise SIGSYS even inside a user namespace | Skipped (`--setup-root=false --chroot=false`) | code |
| Capability drop; reading `/proc/sys/kernel/cap_last_cap` | `sandboxsetup/caps.go` | Reading it was refused for the app on the logged device | Errors ignored; a fixed fallback value | fork log |
| `RLIMIT_MEMLOCK` raise; `/proc/sys/vm/mmap_min_addr` | `sandbox.go:1172`; `pkg/sentry/platform/mmap_min_addr.go` | The raise was refused (logged only; not fatal); `mmap_min_addr` may be unreadable | Default value for `mmap_min_addr` | fork log |
| cgroups | `runsc/cgroup`; `--ignore-cgroups` | Apps cannot write cgroupfs | `--ignore-cgroups` | fork log (flag used) |
| Netstack with outside connectivity (`--network=sandbox`) | `runsc/sandbox/network.go:91-99, 845-851` | Needs a network namespace and `CAP_NET_RAW` for `AF_PACKET` | not available | code |
| Host sockets (`--network=host`) | `network.go:100` | Works with the app's sockets: one namespace shared with every app, the same as PRoot; ports below 1024 refused | used in the last log | code; the logged run failed earlier |
| Loopback-only netstack (`--network=none`) | `network.go:86-90` | Pure userspace; needs nothing from Android | used in two logs | code |
| Unix socket files for control and port forwarding | `sandbox.go:97` (`createControlSocket`) | Socket files under app storage: the fork's later commit says they could not be created there; not checked here | The released binary still uses socket files. Source after the release falls back to abstract sockets, reachable by any process in the network namespace that SELinux lets connect (at least the app's own) | code; release binary strings |
| Host processes | `g3doc/user_guide/no_root_container.md` | The `runsc` parent, a gofer, the Sentry, two stubs, and one more stub per guest address space all count toward the phantom-process limit | unchanged | doc; unverified on Android |

**What this means.**
- **Upstream `runsc` cannot set up its sandbox in an app.** The mounts and `chroot` it needs are
  blocked by the app's seccomp filter whether or not user namespaces exist.
- **The candidate APK mode is the fork's fallback.** It keeps the Sentry and its seccomp filter
  while skipping the namespace and chroot setup.
- **Whether even that runs depends on:**
  - the Android release (`mseal` before Android 16);
  - the vendor's memfd policy (executable guest memory);
- a valid guest bundle. The capability-block explanation remains a hypothesis (§12 F).

The reviewed sources contain no APK run at targetSdk 29 or later.

### 11.2 "Works in Termux" is not "works in a targetSdk 35 app"

Much of the prior art (PRoot-Distro, Doki, udocker, gvisor-android) is documented or logged only
inside Termux. What separates the two environments:

| | Termux, F-Droid/GitHub build | Termux, Google Play build | An app at targetSdk 35 (pr, hr, rs) |
|---|---|---|---|
| Target SDK | 28 (`termux-app` `gradle.properties:19`, since commit `8df73a30`, 2018-08-14). Issue #1072 (2019, "No more exec from data folder on targetAPI >= Android Q") and the still-open #2155 ("Revisit the Android W^X problem") are why it stays there | 37, minSdk 30 (`termux-play-store/termux-apps` `gradle.properties`) | 35 |
| Executing files in app data | Allowed (the targetSdk ≤ 28 domain) | `execve` refused. Binaries run as `/system/bin/linker64 <file>` through an `LD_PRELOAD` wrapper, which cannot start static binaries or catch raw `execve` syscalls (`termux-exec` `README.md`) | `execve` refused; only `nativeLibraryDir` executes. pr runs guests through proot's loader there |
| proot's loader | Unbundled into `$PREFIX/libexec/proot` (`termux-packages` `packages/proot/build.sh`) | Shipped in the APK's `jniLibs` as `libproot-loader.so`; proot patched to use it | Shipped in `jniLibs` as `libproot-loader.so`, selected with `PROOT_LOADER` |
| Foreground service | `TermuxService`, no service type (not needed below SDK 34); `START_NOT_STICKY`; a partial wake lock plus a high-performance Wi-Fi lock (`TermuxService.java:165, 206, 314-320`) | `specialUse`, with a written justification in the manifest | `specialUse` (`SessionService`), wake lock on request |
| Phantom-process limit | Not worked around. The README tells users that Android 12+ kills processes beyond 32 and points to the developer-option and `adb` workarounds (issue #2366). The app only reports the settings (`PhantomProcessUtils.java`) | same code base | Same; documented in docs/design/background-sessions.md §6 |

So a claim that something "runs on Android in Termux" usually means the F-Droid build: no W^X,
and anything may execute from app data. It carries over to a targetSdk 35 app only if every
executable either lives in `nativeLibraryDir` or is started through proot's loader or
`linker64`.

### 11.3 Can apps on Android create user namespaces?

Answer, with high confidence: **no usable ones**.
- Kernels built from Android's GKI branches (`android12-5.10` and later, the kernels of most
  devices launched with Android 12 or later) have no user namespaces at all.
- On any Android release since 10, SELinux denies apps every capability, inside a user namespace
  too. So even a kernel that lets an app create one leaves it unable to mount, `chroot` or
  `pivot_root` inside it.

| Source | What it says |
|--------|--------------|
| GKI defconfigs, `arch/arm64/configs/gki_defconfig` at the heads of `kernel/common` `android12-5.10` (`4c7c54d5`), `android13-5.15` (`7f10d301`), `android14-6.1` (`dd2874e8`), `android15-6.6` (`3cd17066`), `android16-6.12` (`5a9b268f`) | `CONFIG_NAMESPACES=y` and `# CONFIG_PID_NS is not set`; `CONFIG_USER_NS` is not set, so it takes its Kconfig default, `n` (`init/Kconfig:1333-1335` on `android16-6.12`) |
| Android's required kernel configs (`kernel/configs`, `bd79f38`, files `*/android-*/android-base.config`) | Require `CONFIG_NAMESPACES`, `CONFIG_NET_NS` and `CONFIG_UTS_NS`; never mention `CONFIG_USER_NS`. Non-GKI kernels (older launches) may set it either way: vendor-specific, not established |
| bionic app seccomp filter (`libc/seccomp/seccomp_policy.cpp`; `SYSCALLS.TXT:326-327`; `SECCOMP_ALLOWLIST_COMMON.TXT:14`) | `unshare`, `setns` and `clone` are allowed. The filter checks arguments only for `setresuid`/`setresgid`, so `CLONE_NEWUSER` is not filtered: seccomp is not what stops it |
| SELinux policy (`system/sepolicy`, `4571ddd`; `private/app.te:524`, and `public/app.te` in the API 29, 30, 33, 34 and 202404 prebuilts) | `neverallow { appdomain -bluetooth -network_stack } self:capability_class_set *;`, where `capability_class_set` includes `cap_userns` and `cap2_userns` (`public/global_macros:4`). No allow rule for `cap_userns` exists for any app domain. Apps can hold no capability in any user namespace |
| SELinux `user_namespace { create }` | The class appears only in the API 202504 (Android 16) policy, with no allow rule for any domain. The kernel hook that checks it (`selinux_userns_create`) is in `android14-6.1` and `android16-6.12` but not in `android13-5.15`. On Android 16 with such a kernel, creation is denied outright |
| `kernel.unprivileged_userns_clone` | A Debian/Ubuntu patch; absent from the `android16-6.12` kernel sources. `user.max_user_namespaces` exists only when `CONFIG_USER_NS` is set |
| Device evidence | The only one found: gvisor-android's logs, where `/proc/self/ns/user` did not exist on the test phone |

**Per release:**
- **Android 10 and 11, and devices still on pre-GKI kernels:** whether the kernel has user
  namespaces is the vendor's choice, but apps get no capabilities in them.
- **Kernels from the GKI branches for Android 12 to 16:** no user namespaces.
- **Android 16 policy:** also refuses to create one.

**What it means for this report:**
- gVisor's sandbox, rootless Podman/runc/crun, bubblewrap and ruri's rootless mode are out of
  reach for an app, because each needs namespaces or capabilities inside them.
- That leaves three kinds of runtime: ptrace-based ones (PRoot), gVisor without namespaces (the
  fork's mode), and VMs (Podroid's QEMU, or AVF where its permissions can be granted).
- The capability descriptor (§10.4) should report effective scope for the actual build and device.
  Sentry emulation and kernel namespaces require distinct claims.

---

## 12. Proposed experiments and acceptance criteria

All device work below is **NEEDS TEST**. Run through a test APK in its normal untrusted
app process first, with the production target SDK, packaged loader and stock developer and
battery settings. A host reference run can help classify image assumptions. `adb run-as`
uses a different seccomp context, so use it only as a diagnostic. Record Android release,
SDK, target SDK, kernel/ABI, page size, SELinux context, build hash/feature flags and
relevant power/network settings. Follow the repository privacy rules for device data.

### A. Workload and launch compatibility

**A0 — test the existing path first.** Install selected existing-compatible OCI images by
digest. Record the raw config from registry metadata in the experiment inputs. Use the
current login and manually supply effective Entrypoint + Cmd, cwd and reviewed env through
a trusted shell command. This can start immediately after agreement and establish ABI,
install, entrypoint and syscall behavior for several workloads. Test with controlled
loopback settings and no real secrets. This path still includes distro writes, shell
startup and login binds. Some images will fail at install/login. Treat those as measured
pipeline limits.

**A1 — isolate the gaps.** In a separately agreed throwaway harness, reuse layer extraction
and the existing Android PRoot launch assets. Use reviewed explicit argv, cwd and env,
application materialization and minimal binds. Bypass distribution preparation only in the
harness. Compare shell-based and direct first-tracee launch with the same image and config.
Keep rootfs representation, loader, guest env policy, test data and expected outcome fixed.
No durable image store, public schema or management UI is needed to test this path. Decide
fixture trust/bind scope, measurable outcomes and runtime identity before running. Defer
persistent schema, command naming and retention choices until after these observations.

The following `sha256:` values identify **selected Linux arm64/v8 manifests**. They come
from the tagged official-image metadata snapshots linked in each row. Verify digests and
availability at test setup. Capture the actual config digest, optional index digest,
`Env`, cwd, user and stop signal from the pinned bytes. Do not silently resolve a moving tag
if a pin disappears. The table describes planned outcomes.

| Fixture and pin (hex after `sha256:`) | Published default | Expected behavior and controlled variants |
|---------------------------------------|-------------------|------------------------------------------|
| [BusyBox 1.37.0 musl](https://raw.githubusercontent.com/docker-library/repo-info/master/repos/busybox/remote/1.37.0-musl.md) `a4b7bbbb14a7e50bec3f6cbc4e2560c9b6792a7ae7062637bdfc25793817d4ff` | Cmd `["sh"]` | Run `/bin/busybox printf '%s' ok` for exact output and exit 0. Run a command that exits 7 to distinguish guest failure from launch failure. Capture default shell with PTY or closed stdin |
| [Alpine 3.22](https://raw.githubusercontent.com/docker-library/repo-info/master/repos/alpine/remote/3.22.md) `e233f2058b0628266762f745a2c17e623b418e0090f47d223909d1f9a7d4367e` | Cmd `["/bin/sh"]` | Interactive prompt, input/output, explicit exit and PTY detach/End. Verify installed file persists at next login. Repeat selected argv launch without a login shell |
| [Python 3.13 Alpine](https://raw.githubusercontent.com/docker-library/repo-info/master/repos/python/remote/3.13-alpine.md) `9cf2fdca7b3dd6082fd160ff5b8664f108c7441e200018a36554b2e8028f45df` | Cmd `["python3"]` | Default with PTY is interpreter. Replace Cmd with a known script and verify imports, env, cwd, stdout and exit. This is a compiled program launched directly |
| [Node 22 Alpine](https://raw.githubusercontent.com/docker-library/repo-info/master/repos/node/remote/22-alpine.md) `286344ef340c151df65af44a8c8cf2996c1783073d49b88fabcf90a56ea82023` | Entrypoint `["docker-entrypoint.sh"]`, Cmd `["node"]` | Compare default TTY, script via entrypoint and direct Node. Compare normal and `--jitless` on a deterministic hot loop. Record seccomp or executable-memory errors rather than assuming JIT works |
| [nginx stable Alpine](https://raw.githubusercontent.com/docker-library/repo-info/master/repos/nginx/remote/stable-alpine.md) `4bd7abff67b3541b9f2ff905196b1f29d204c167c238af6f05f49f2fb061788f` | Entrypoint `["/docker-entrypoint.sh"]`, Cmd `["nginx","-g","daemon off;"]` | Record default port 80 behavior. Use one worker and explicit high loopback listener for baseline. Require HTTP response, graceful SIGQUIT, successful rebinding and distinct collision error. Compare direct binary with the reviewed entrypoint |
| [Redis 7.4 Alpine](https://raw.githubusercontent.com/docker-library/repo-info/master/repos/redis/remote/7.4-alpine.md) `52d1ea8a654b10f06af3ecda4e9dbcd035c7868b5c49ee7975de917f81de13db` | Entrypoint `["docker-entrypoint.sh"]`, Cmd `["redis-server"]` | Explicit loopback/high port, writable data, PING and write/read after restart if persistence is enabled. Separate entrypoint privilege-drop/ownership behavior from Redis itself. Verify controlled graceful stop and child exit |
| [PostgreSQL 17 Alpine](https://raw.githubusercontent.com/docker-library/repo-info/master/repos/postgres/remote/17-alpine.md) `e5f8ac607c7d44a0da3a42712a3e978b75fb1757e9f3e1488cd0cca4dbec76e9` | Entrypoint `["docker-entrypoint.sh"]`, Cmd `["postgres"]` | Disposable data and test credentials, loopback/high port, low connection count. Separate clean `initdb` and restart. Require SQL query and durable row after deliberate SIGINT stop. Test non-root identity and IPC independently |
| [Ubuntu 26.04](https://raw.githubusercontent.com/docker-library/repo-info/master/repos/ubuntu/remote/26.04.md) `7e7957462d7b6db141de67623f46135d82a6bc131bc2ff369aedfccfa91c0a1b` | Cmd `["/bin/bash"]` | Full distribution control. Preserve normal install, login, package tooling and exit. Compare same image with explicit app command and no distribution fixups |
| [Distroless](https://github.com/GoogleContainerTools/distroless) derived from `gcr.io/distroless/base-debian12:nonroot` | Set `Entrypoint=["/probe"]` in fixture | Pin the base's arm64 manifest and derived manifest in prep. Run a deterministic dynamically linked Linux arm64 executable with a known guest library path, no shell, no env utility, explicit cwd/env, and selected numeric identity. Verify output, exit and loaded library |
| Scratch-derived fixture | Set `Entrypoint=["/probe"]` | Build deterministic static Linux arm64 ELF and OCI artifact in prep. Pin manifest and config digests. Rootfs contains only the executable. Require exact output and exit with no `/etc`, shell, ELF interpreter or devices |

Distroless/scratch pins remain pending artifact preparation. The base registry manifest
was unavailable through the metadata lookup. For Hermes resolve the exact `gateway` build
tags through hr's resolver, fetch and verify both arm64 manifests (current and candidate)
and bundle the pins with the test inputs. Record entrypoint scripts, image config,
fixture build source/toolchain, injected config and version. Avoid replacing a fixture
with a floating tag. These pins identify planned provenance, with no claimed Android run.

**NEEDS TEST** — Test PostgreSQL with stock settings, then change one factor at a time.
Check the entrypoint's user switch/ownership steps and `initdb`'s root check, then
try explicit emulated UID/GID where the build supports it. Observe the return status
of IPC syscalls with emulation off and on. PostgreSQL 17's default Linux configuration
uses a small SysV shared-memory segment plus larger anonymous mmap and POSIX semaphores.
Changing the main shared-memory mode cannot be assumed to remove every SysV use.
Check dynamic shm backing, child/helper counts, and one instance versus independently
traced instances. Never claim fake UID maps enforce file permissions. Redis privilege
drop and nginx worker behavior also deserve explicit variants. Test whether scripts
expect PID 1 or reaping and signal-forwarding semantics by inspecting the pinned scripts
and measuring their process trees. Diagnose the first differing operation against
a matching Linux reference. [PostgreSQL 17 kernel resources](https://www.postgresql.org/docs/17/kernel-resources.html)

**Acceptance:** for each row record actual vs expected stdout/interactive semantics,
readiness probe where applicable, exit or stop behavior, and the first named cause
for a failure. Test stock image defaults and intentional overrides as separate runs.
An image that exits cleanly or provides a working terminal has met its own contract.
For the first increment, require the existing distribution control, one short argv run,
one sustained service and the hr consumer comparison to pass their gates. Shell-free
fixtures gate claims for distroless and scratch images. Record unsupported cases and why.

Result template for each run (secrets and device identifiers omitted):

```text
Run / fixture / expected behavior:
Reference / index? / manifest / config digest / platform:
APK and native build / Android SDK, ABI, kernel, pages / stock or variant settings:
Profile / actual argv, cwd, env keys and safe values / identity / binds / ports / IPC:
Install / first exec / readiness or output / observed exit code or signal / latency:
Peak and steady process count / orphan or unknown outcome:
Failure phase / first error or syscall / reference behavior / workaround and result:
```

### B. Materialization and store recovery

Use the A/B benchmark design in §8.5. Start it when extraction cost or install peak
space can be measured, independent of the offline store. Include cold/warm downloads,
insufficient bytes/inodes, projected peak rollback space, partial downloads/creates,
and conflicts with cache eviction. Use repeated fresh roots and measure per-stage cost.
Validate that clearing the cache leaves a standalone app and hr's rollback root usable.
Acceptance is correct recovery and an evidence-backed comparison of CPU, memory, elapsed
time and disk costs, with any proposed storage change justified by an observed shortfall.

### C. Lifecycle and recovery

Run a single HTTP service, a short-lived command, a PTY and an auxiliary. Exercise
readiness/attach, natural exit, configured graceful stop, forced timeout, simultaneous
start/stop/exec/remove, and crash during spawn/lease hand-off. Independently stop the
foreground service, swipe the UI, apply Task Manager Stop, force stop, terminate just the
app process, terminate just a tracer or guest child, and recover after reboot. Repeat each
path under stock power policy and verify a 30-minute screen-off run for sustained services.
Use test-owned process identities and record which stop request, app history, tracer wait
and observed child events are available. Simulate PID reuse as a negative control. Check
survivors by role and validated identity, including orphaned descendants and helpers.

**Acceptance:** an admitted instance is either drained or visibly held for recovery.
Stale observations cannot authorize deletion or signal a reused PID. Main-exit and stop
races produce one coherent outcome, logs are bounded, and a replacement start waits for
cleanup. Any unavailable exit evidence is shown as unknown. Compare requested graceful and
forced-stop budgets with observed behavior. Lifecycle release requires reproducible
cleanup for supported configurations, including destructive-operation exclusion.

### D. Network and process capacity

Run the socket matrix in §10.3 during A, with app-configured ports first. Then measure
capacity on stock Android with a single workload plus its auxiliaries, two independent
services and a small cooperating pair (e.g. HTTP app and Redis on fixed loopback ports).
Run a PostgreSQL combination only where A qualified it. Increase workload one step at a
time. Compare a few worker/connection counts, cold setup peaks, steady peaks and a
30-minute concurrent foreground-service/screen-off run. Repeat across supported Android
releases, a pre-12 control if available and more than one vendor/kernel profile. Record
workload-induced kills, independent child failures and what recovery observes. Developer
options and adb configuration changes are separately labelled variants.

**CONFIRMED** — AOSP starts with a configurable default of 32 tracked phantom processes,
with system-wide trimming and parent importance involved. Available headroom varies with
other workloads and device policy. **NEEDS TEST** — observe per-workload counts at
startup, steady traffic and shutdown. Count unique process identities and label tracers,
main processes, helpers and workers. Threads and framework-managed app processes should
be reported separately. Additional PRoot instances normally add a tracer and at least one
guest process while live. Attribute helpers and short-lived peaks with multiple samples
or test-harness spawn events, then correlate kill reasons with AOSP/Android evidence.
RSS summed across processes double-counts shared pages. Prefer PSS estimates with timestamps
where observable, and CPU deltas from process samples. Document missed exits, permissions,
sampling and attribution limitations. [AOSP limit configuration](https://android.googlesource.com/platform/frameworks/base/+/master/services/core/java/com/android/server/am/ActivityManagerConstants.java),
[AOSP trimming logic](https://android.googlesource.com/platform/frameworks/base/+/a42e14ce6379/services/core/java/com/android/server/am/PhantomProcessList.java).

**Acceptance:** publish observed supported workload combinations, peak budget ranges and
the first reproducible failure per stock configuration. A future warning may use measured
local demand and uncertainty. Avoid a hard limit prediction from unreadable global state.
Only scope multi-service management around combinations that show reliable starts and recovery.

### E. Embedded consumer validation

Run current hr gateway against structured launch with identical image digest, profile
contents, memory/load state and stop intent. Compare health timing, response, gateway
output, stop latency, exit observation, profile retention and latest/previous activation.
Check cancelled update, each recovery/rollback boundary and retained free-space policy.
Inventory which `ImageStore` responsibilities actually disappear. In rs, exercise
Alpine first install and launch of the BusyBox server on 8080, content/probe, stop and
relaunch. Compare using existing `:proot-engine` alone and an optional structured launch.
Acceptance is behavioral equivalence for the supported integration and meaningful removal
of duplicated bookkeeping in at least one consumer, before a general management UI.

### F. gVisor as independent feasibility work

| Evidence stage | Proposed experiment and gate |
|----------------|------------------------------|
| Source feasibility — **CONFIRMED** for paths in §6.11 and §11.1 | Fork disables namespaces, chroot and capability drop on its fallback. The dirty alpha predates abstract-socket support and has no recorded successful execution. Its binaries do not establish a reproducible build |
| Reproducible build — **NEEDS RESEARCH** | Pin `RohitKushvaha01/gvisor-android@b62d8d022485`, which includes the abstract control/port socket fallback as well as prior capability and gofer changes. Read that tree's Bazel/Go versions and build files. Attempt its pinned Bazel arm64 Linux runsc target (begin with `//runsc:runsc`, check target in the pinned tree). Record dependency locks, compiler, build flags, ELF attributes, SHA-256 and clean source state. Retain any patches and rerun from scratch. [Fork commit](https://github.com/RohitKushvaha01/gvisor-android/commit/b62d8d022485) |
| Successful execution — **NEEDS TEST** | Use a disposable targetSdk 35+ APK with launcher and re-execs from nativeLibraryDir, app-private bundle/state and a pinned static arm64 probe. Use systrap, `--rootless --ignore-cgroups --directfs=false --network=none` as candidate flags, checking the pinned build's options. Start with no OCI namespaces/mounts beyond required fixture paths, explicit guest UID/GID/cwd/argv/env and guest capability block. Test direct static echo first and static BusyBox `/bin/sh` next. Confirm host ELF re-exec, Sentry filter, stub mapping and gofer walk/exec independently |
| Recorded permission failure — **NEEDS TEST** | Replay the shell fixture with fixed executable/root dir modes (including searchable ancestors), then compare missing versus explicit capability block, and reduce guest privileges deterministically. Capture gofer request/error and Sentry permission result. Vary abstract socket fallback versus previous code only if that stage fails. Inspect actual host capability state separately from guest-emulated capabilities. The earlier logs suggest a bundle issue, with causation still unverified |
| Application compatibility and performance — **DEFER** until execution | Test on two Android versions (include Android 15 and newer where feasible) from the APK. Evaluate syscall/filter, executable mappings and JIT, guest fs/link behavior, loopback-only netstack and separately host mode. Benchmark startup, PSS, file/network throughput and process peaks including Sentry, gofer and stubs against PRoot with the same workload |
| Isolation — **DEFER** | Document effective Sentry and host protection from the specific build and threat model. Missing namespaces/chroot/capability drop and host-path gofer access materially change the boundary. Echo success is an execution feasibility result only |

Go/no-go for this track concerns reproducible startup and direct execution. Record first
blocked layer (build, host exec, seccomp, mapping, socket/gofer, guest execution), including
any Android-only changes. Stop the feasibility spike at a hard host privilege/policy
blocker. It does not gate the PRoot roadmap or create a second-runtime interface.

---

## 13. Revised milestone roadmap

**DECISION** — Compare the two sequences before approving implementation.

| Order | What it learns first | Tradeoff |
|-------|----------------------|----------|
| Original M0–M7 | Define schema and JSON, move consumers, build image store, then add default command, lifecycle, ports/IPC and identity | Provides reusable storage early. Commits model and UI assumptions before testing first-tracee env, app-image materialization, shutdown and Android feature blockers |
| Experiment-driven | Existing OCI install and manually supplied defaults → app-profile/direct launch feasibility → capture verified image config → execute defaults → lifecycle and consumer adoption → explicit image/store separation | Gets compatibility evidence before settling API and cache design. Early harness uses explicit config and disposable roots. Provenance is recorded in the experiment inputs from the start |

Early tests can precede a persistent schema or user-facing command names. Select fixtures
and known trust/bind limits, existing platform/loader assumptions, success measurements and
a disposable APK environment up front. Use A0 to establish baseline, then A1, port/identity/
IPC checks and selected C process observations. Start B and D once workloads run. Use the
evidence to design stop/recovery, then use E before expanding management features. This can
reject unsupported workload assumptions cheaply and keep metadata and orchestration changes
out of the uncertain loader path.

| Milestone | Proposed work | Evidence required to proceed |
|-----------|---------------|------------------------------|
| M0 — feasibility and decisions | Agree on A0/A1 and early network, identity, IPC and recovery probes. Record fixture/device facts and open decisions | **NEEDS TEST** — named outcomes from an existing distro, direct short command and candidate service. Document why failures occur. Initial security boundary reviewed |
| M1 — capture config at install | Reuse installer. Persist verified provenance and raw defaults for app-profile work. Add only the install/inspect metadata needed by the chosen consumer. **Partly done on `main`**: install inspection, manifest/index digests and platform; config and defaults remain ([Progress](#progress)) | **DECISION** — schema after pilot data. Old install/reset/cache paths and legacy records pass contract regressions |
| M2 — structured foreground/default launch | Validate config, basic minimal binds, guest env separation and direct argv/cwd execution. Support only proven features and typed failures | **NEEDS TEST** — A launch and exposure checks, including shell-free fixtures before claiming shell-free support |
| M3 — supervised lifecycle | Main and auxiliary generation model, locks, bounded logs, observed exits and stop/recovery semantics using existing Android sessions | **NEEDS TEST** — C passes, including races, drain and no unsafe delete or signal on ambiguous recovery |
| M4 — embed with a consumer | Pilot hr gateway and install inspection. Validate rs regression and let rs adopt useful pieces independently | **NEEDS TEST** — E verifies a real reduction in duplicated lifecycle glue with consumer behavior preserved |
| M5 — image/container interfaces | If needed, formalize pull/create and offline image availability, versioned inspection and retention/GC | **DECISION** — demonstrated reuse/offline requirement, B correctness and a compatible clear-cache policy |
| M6 — improve materialization | Benchmark extraction and relocation/copy. Change representation only for a measured problem | **NEEDS TEST** — B quantifies cost and validates whichever path is evaluated |
| M7 — broader service UX and cooperation | Scope additional ports, volumes, IPC and identity to proven needs. Consider UI or small stack workflow only after measured capacity | **DEFER** pending D and demand. Individual compatibility features can move earlier if M2 depends on them |

The minimum consumer-facing target ends at M4. A supported standalone service can use the
same launch and supervisor before M5. **DEFER** private registry credentials, broad image
format claims, resource enforcement, restart policies, Docker API/Compose/CRI, snapshotter
and runtime framework. gVisor's F track proceeds independently if agreed.

---

## 14. Criteria for extracting oonid/cr

**DECISION** — Continue in `oonid/pr`. Defer the new repository. A second runtime is
one possible trigger. Require evidence across all three of these dimensions:

| Dimension | Evidence that would justify extraction |
|-----------|-----------------------------------------|
| Demonstrated reuse | Independent consumers need shared image/container functionality or a producer/consumer needs OCI storage without PRoot. A validated second backend or sustained separate release cadence can strengthen the case |
| Architectural independence | A narrow in-repo Rust library builds and passes tests without PRoot or Android. Registry/OCI verification, generic metadata and storage policy can be portable. PRoot .l2s materialization, loader/binds/syscall flags, and Android session/process observations remain behind platform-specific boundaries. A consumer demonstrates the boundary |
| Net maintenance benefit | A stable versioned contract in actual use, release ownership, migration and compatibility policy, license provenance and corresponding-source distribution plan. Compare the measured benefit with the cost of version skew, packaging, publishing and separate CI |

First try a reusable module or Rust library inside `pr` once reuse is demonstrated.
Keep the Kotlin Android lifecycle with its Android consumers, exposing only the protocol
needed to use Rust-generated records/plans. An extracted engine could remain PRoot-only
without absorbing Android's service or JNI code. This decision can be revisited when a
portable store, separate consumer or release bottleneck supplies evidence. Any move
retains the applicable licenses (§9.4).

---

## 15. Follow-up review disposition

| Review item | Classification and next evidence | Section |
|-------------|---------------------------------|---------|
| 1. Use cases | **DECISION** — embed and validate one independent service first | §8.1 |
| 2. Consumer validation | **CONFIRMED** — hr has an update lifecycle. **NEEDS TEST** — reduce shared plumbing and quantify what remains | §8.2, E |
| 3. Application vs distribution | **CONFIRMED** — current install/login is distribution-oriented. **DECISION** — explicit profiles. **NEEDS TEST** — shell-free images | §8.3, A |
| 4. Sequence | **DECISION** — workload-first, before store/UI | §12–13 |
| 5. Container and instance | **DECISION** — persistent root/config, one main per generation, explicitly supervised auxiliaries | §8.4 |
| 6. Command semantics | **DECISION** — internal launch, managed start/exec and existing independent distribution login | §9.3 |
| 7. Ownership | **DECISION** — storage and runtime owners per record. **NEEDS TEST** — lock/lease interoperability and crash hand-off | §9.1–9.2 |
| 8. Recovery | **CONFIRMED** — task stop gives no app callback. **NEEDS TEST** — survivors, process identity and attribution | §9.5, C |
| 9. OCI | **CONFIRMED** — descriptor and DiffID semantics; manifest and index digests recorded since `fee584f`. **NEEDS RESEARCH** — verifier and selection gaps | §8.7, [Progress](#progress) |
| 10. Environment | **CONFIRMED** — current first tracee inherits runtime environment. **NEEDS TEST** — separated guest stack/env and dynamic library lookup | §10.1, A |
| 11. Eviction | **DECISION** — retain provenance, distinguish disposable from explicit retention. **NEEDS TEST** — concurrent reclamation | §8.6, B |
| 12. Materialization | **NEEDS TEST** — A/B cost and correctness. **DEFER** — CoW | §8.5, B |
| 13. Security | **CONFIRMED** — current binds and same-UID semantics. **DECISION** — minimal binds for trusted app launch, with device exposure checks | §10.2 |
| 14. Networking | **CONFIRMED** — port rewriting details in source. **NEEDS TEST** — family/protocol/collision and Android low-port behavior | §10.3, D |
| 15. Workload coverage | **NEEDS TEST** — digest-scoped and behavior-specific, incl. IPC and user checks | A |
| 16. Capacity | **NEEDS TEST** — stock APK process peaks and supported service combinations | D |
| 17. gVisor | **NEEDS RESEARCH** — clean build. **NEEDS TEST** — modern APK startup. **DEFER** — runtime integration | F |
| 18. Extraction | **DEFER** — revisit with demonstrated reuse, independent boundaries and net benefit | §14 |
| 19. Capabilities | **DECISION** — expose build, device, launch and validation evidence | §10.4 |
| 20. Migration | **DECISION** — adoption and verified compatibility govern deprecation. **NEEDS RESEARCH** — check licensing at proposed reuse boundaries | §9.4 |

---

## Appendix A. Sources

### pr and its consumers

| Project | Location | Commit | Date | License |
|---------|----------|--------|------|---------|
| pr (`oonid/pr`) | local working copy, `main` | `baf4672` | 2026-11-29 | multi-license: `src/proot` GPL-2.0-or-later, `src/pr-cli` GPL-3.0-or-later, `android/` MIT (`LICENSE`) |
| pr branch `fix/app-behaviour` | local | 10 commits on `main` | 2026-11-29 | — |
| hr | local (`hr.oo.or.id`) | `549c413` | 2026-11-13 | no license file read |
| rs | local (`rs.oo.or.id`) | `049660f` | 2026-11-03 | multi-license: code MIT; course content CC BY-NC 4.0 |
| bionic (pr's `vendor/bionic`) | https://android.googlesource.com/platform/bionic | `731631f` | 2025-03-26 | BSD (AOSP) |
| Termux app (F-Droid/GitHub build) | https://github.com/termux/termux-app (full history, blobs on demand) | `8629e632fc` | 2026-09-26 | GPL-3.0-only, with Apache-2.0 parts (`LICENSE.md`) |

### External repositories

All were read from shallow clones on 2026-11-29. Dates are the commit dates.

| Repository | URL | Commit | Date | License | Notes |
|------------|-----|--------|------|---------|-------|
| PRoot-Distro | https://github.com/termux/proot-distro | `f8abdd9957f8` | 2026-11-08 | GPL-3.0 (`pyproject.toml`: GPL-3.0-only; file headers: or later) | Python rewrite; release v5.10.3 (2026-10-25) |
| Termux PRoot | https://github.com/termux/proot | `c0b2d098469a` | 2026-11-24 | GPL-2.0 (`COPYING`; GitHub: NOASSERTION) | active |
| PRoot (upstream) | https://github.com/proot-me/proot | `25dc6a313489` | 2026-10-02 | GPL-2.0 | has `portmap` |
| PRoot CRI | https://github.com/yanmarques/proot-cri | `0c513f3b2541` | 2025-03-08 | Apache-2.0 | pre-alpha; one pre-release |
| PRoot CRI's image client | https://github.com/yanmarques/rust-oci-client (`.gitmodules` gives `git@github.com:yanmarques/rust-oci-client.git`) | `48966331b248` (the pinned commit, from `git ls-tree HEAD rust-oci-client`) | 2025-02-23 | Apache-2.0 | public fork of `oras-project/rust-oci-client` (crate `oci-client` 0.14.0); 2 commits ahead, 230 behind (compared through the GitHub API) |
| PRoot CRI's proot | https://github.com/yanmarques/proot | `ce2057a6ca5f` (full clone, compared with Termux PRoot at the fork point `60485d2`) | 2025-03-02 | GPL-2.0 (`COPYING`; GitHub: NOASSERTION) | 3 commits on top of Termux PRoot 2024-06-04 |
| Doki | https://github.com/OpceanAI/Doki | `4a58ef73621f` | 2026-10-07 | Apache-2.0 | release v0.12.0 (2026-07-28) |
| udocker | https://github.com/indigo-dc/udocker | `638bc42f236e` (`master`, release 1.3.17); full clone, also read `devel3` `fbbd9c1d4f7e` (2025-08-13) and `dev-v1.4` `202bdaa` (2024-08-28) | 2024-08-28 | Apache-2.0 | 1.3.17 is still the latest release |
| rurima | https://github.com/RuriOSS/rurima | `30a0637331a9` | 2026-09-07 | MIT | |
| ruri | https://github.com/RuriOSS/ruri | `4ae941d519c8` | 2026-10-28 | MIT | |
| box | https://github.com/xnet-admin-1/box | `ddb3a794c6a6` | 2026-05-26 | GPL-2.0 text (GitHub: NOASSERTION) | latest releases are unrelated binary assets |
| Droidspaces | https://github.com/ravindu644/Droidspaces-OSS | `77e63323c937` | 2026-11-24 | GPL-3.0 | needs root and a configured kernel |
| Podroid | https://github.com/ExTV/Podroid | `e3fc1befa3c1` | 2026-11-10 | GPL-2.0-or-later | release v1.3.0 (2026-11-09) |
| lkm4ctr | https://github.com/cyanmint/lkm4ctr | `d033555d2d7f` (branch `lkm4ctr`) | 2026-10-19 | vendored GPL-2.0 family; project code declared public domain (`copying.txt`) | needs root and a matching kernel |
| gVisor | https://github.com/gvisor/gvisor (`google/gvisor` redirects) | `bed29d1f9a74` | 2026-11-28 | Apache-2.0 | Partial checkout. Read: `pkg/sentry/platform/systrap/`, `pkg/sentry/platform/mmap_min_addr.go`, `runsc/sandbox/` (`sandbox.go`, `network.go`), `runsc/cmd/` (`gofer.go`, `sandboxsetup/`), `runsc/container/container.go`, `runsc/specutils/namespace.go`, `runsc/config/flags.go`, `runsc/boot/loader.go`, `runsc/boot/filter/config/`, `pkg/tcpip/link/fdbased/`, `pkg/sentry/fsimpl/gofer/` (mmap path), and `g3doc/` (platforms, compatibility, rootless, no-root-container, networking) |
| gvisor-android | https://github.com/RohitKushvaha01/gvisor-android | `b62d8d022485` | 2026-08-31 | Apache-2.0 | One pre-release, v0.0.1-alpha. Read through the API: its release `config.json`, the patches of its ten Android commits, and `debugLogs.txt` at `62d95d9ec`, `66cd3a65b` and `622b2293f`. Its release assets were downloaded and checked: `runsc-android-arm64` (SHA-256 `4309908e…5bfbf`), `runsc-android-x64` (`b2645775…35da3`) and `config.json` (`a85cb755…bea1`), all matching GitHub's digests. They were inspected statically only, never executed |

### Android platform sources (read for §11.2 and §11.3)

| Source | URL | Commit read | Date | License |
|--------|-----|-------------|------|---------|
| Termux, Google Play build | https://github.com/termux-play-store/termux-apps | `fea9fe2cfc48` | 2026-10-31 | GPL-3.0-only, with Apache-2.0 parts (`LICENSE.md`) |
| termux-exec (Play build) | https://github.com/termux-play-store/termux-exec | `47633d5df2db` | 2026-02-23 | Apache-2.0 |
| Termux packages (`packages/proot`, `proot-distro`, `termux-exec` only) | https://github.com/termux/termux-packages | `c0f58b61a71e` | 2026-11-29 | per package (proot GPL-2.0) |
| Termux packages, Play build (same paths) | https://github.com/termux-play-store/termux-packages | `1d36a62274ef` | 2026-10-21 | per package |
| GKI kernel configs and sources (`gki_defconfig`, `init/Kconfig`, `security/selinux/hooks.c`, `kernel/fork.c`, `kernel/user_namespace.c`) | https://android.googlesource.com/kernel/common | branch heads `android12-5.10` `4c7c54d52825`, `android13-5.15` `7f10d301a299`, `android14-6.1` `dd2874e8da55`, `android15-6.6` `3cd1706664f3`, `android16-6.12` `5a9b268fa91d` | fetched 2026-11-29 | GPL-2.0 |
| Android kernel config requirements | https://android.googlesource.com/kernel/configs | `bd79f38685cf` | 2025-03-27 | Apache-2.0 (`Android.bp`: `Android-Apache-2.0`) |
| SELinux policy | https://android.googlesource.com/platform/system/sepolicy | `4571ddd9440a` (including the API 29–202504 prebuilts) | 2025-03-27 | public domain (`NOTICE`, `MODULE_LICENSE_PUBLIC_DOMAIN`); build files Apache-2.0 |
| bionic app seccomp lists per release | pr's `vendor/bionic`, read with `git show <tag>:libc/...` for `android-10.0.0_r1` to `android-16.0.0_r4` | tags | — | BSD (AOSP) |

The `kernel/configs` and `system/sepolicy` mirrors on android.googlesource.com stop at 2025-03-27;
newer policy may exist outside the public mirror.

### Specifications and follow-up sources

- [OCI Image Specification v1.1.1](https://github.com/opencontainers/image-spec/tree/v1.1.1)
- [OCI Distribution Specification v1.1.1](https://github.com/opencontainers/distribution-spec/blob/v1.1.1/spec.md)
- [OCI Runtime Specification](https://github.com/opencontainers/runtime-spec) (launch vocabulary)
- AOSP process and Task Manager behavior (§9.5 and §12 D), official image metadata and PostgreSQL documentation (§12 A), and PRoot-Distro's documented workflow (§8.7).

### Inaccessible or differing repositories

Every repository named in the brief could be cloned, and every remaining branch or submodule the
report relies on was read. PRoot CRI's image-client submodule is listed with an SSH URL but is
public over HTTPS, and was read at its pinned commit. What remains is a difference, not a gap:

| Repository | How it differs from the brief |
|------------|-------------------------------|
| `google/gvisor` | Now redirects to `gvisor/gvisor` |
| box | Its release list mixes the described releases with unrelated binary assets; no tests |
