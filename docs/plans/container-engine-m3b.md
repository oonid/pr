# Plan: M3b, locks, exec and races

Design: [`docs/design/container-engine-m3b.md`](../design/container-engine-m3b.md) (the six
decisions agreed 2026-12-20). One branch per step from `explore/container-engine`, each with a
PR back.

| Step | Branch | Status |
|------|--------|--------|
| 1. Run leases: proot `--lease-fd`, pr-cli leases for `login`, `launch`, `test` and `copy`, `CONTAINER_BUSY`, the in-use message, two `exit` suite cases (§4–§6) | `m3b/lease` | In progress: PR #99 |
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

Commits: `09c90f7` passes the descriptor without `--lease-fd` (the device red: the guest holds
it); the next adds proot's option and pr-cli's flag (green).
