# Plan: M3b, locks, exec and races

Design: [`docs/design/container-engine-m3b.md`](../design/container-engine-m3b.md) (the six
decisions agreed 2026-12-20). One branch per step from `explore/container-engine`, each with a
PR back.

| Step | Branch | Status |
|------|--------|--------|
| 1. Run leases: proot `--lease-fd`, pr-cli leases for `login`, `launch`, `test` and `copy`, `CONTAINER_BUSY`, the in-use message, two `exit` suite cases (§4–§6) | `m3b/lease` | Done 2026-12-21: PR #99, request 028 |
| 2. Supervisor `exec`, record fields, drain, crash-window tests, the app's Remove (§7–§10) | `m3b/exec` | Not started |
| 3. Harness additions and device request (§12) | `m3b/harness` | Not started |

## Step 1: run leases

`src/pr-cli/src/lease.rs` takes the container directory's `ContainerLock` shared, then checks
that the container still resolves to the same rootfs and source; a missing or unfinished
container is `Gone`, an exclusive holder makes it `Busy`.

| Caller | Holds the lease | Busy |
|--------|-----------------|------|
| `login` | proot, through `--lease-fd` | "'X' is busy: an install, removal, rename or restore is running; …", exit 1 |
| `launch` | proot, through `--lease-fd` | `CONTAINER_BUSY`, exit 125; a container gone or changed meanwhile is `CONTAINER_NOT_FOUND` |
| `test` | pr-cli itself, until the suites end | as `login` |
| `copy` | pr-cli itself, for each container named on either side | as `login` |

`ContainerLock::exclusive` (install, remove, rename, restore) now answers a held lock with
"'X' is in use: a session, a running container, a test or a backup holds it. Stop it and try
again." and the error `in use` (was `backup running`).

The `exit` suite gains two cases on a scratch directory under the proot cache
(`pr-lease-<pid>`), locked shared and passed to a `sleep 30 & exec sleep 31` proot:

- **the guest does not inherit the lease:** `/proc/<tracer>/fd` holds the directory and no
  tracee's `/proc/<pid>/fd` does;
- **a killed tracer releases the lease:** an exclusive lock fails while proot runs and succeeds
  within 2 s of SIGKILL to proot.

Commits: `09c90f7` and its binaries `32eca9a` pass the descriptor without `--lease-fd` (the
device red: the guest holds it); `b83ae87` adds proot's option and pr-cli's flag, and
`baea7d8` carries both binaries (green).

## Request 028 (step 1 on the device)

Run 2026-12-21 on the same phone as 026 and 027 (Android 17), over `adb`, with no hand action
on the phone; result in `~/nomad-requests/028-device-m3b-lease.result.md`.

| Check | Result |
|-------|--------|
| Red build (`32eca9a`), `pr-cli test alpine -s exit` | 6/7, exit 1: "the guest does not inherit the lease: guest processes … hold the lease"; "a killed tracer releases the lease" passes |
| Head build (`baea7d8`), the same suite | 7/7, exit 0 |
| The app's Test, head build | **94/94** on `alpine:latest` and on Ubuntu 26.04.1 |
| `login m3b-scratch -- sleep 120` held | proot's fd 3 is `containers/m3b-scratch`; the guest `sleep` has only fds 0–2 (`/dev/null`) |
| `remove m3b-scratch` while held | exit 1, "'m3b-scratch' is in use: a session, a running container, a test or a backup holds it. Stop it and try again."; `list` still has it |
| SIGKILL to that proot, then `remove` | the `sleep` went with it; `remove` exit 0, and `list` no longer has it |

A `login`'s proot shows as `proot` in `ps`, not `libproot.so` (pr-cli execs it through the
`proot` link in `usr/bin`); request 028's lookup by the library name found nothing, and the
operator read the descriptors by PID instead.
