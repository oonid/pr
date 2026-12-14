# Plan: M2, structured foreground launch

Design: [`docs/design/container-engine-m2.md`](../design/container-engine-m2.md) (decisions D1–D5
confirmed 2026-12-13). One branch per step from `explore/container-engine`, each with a PR back.

| Step | Branch | Status |
|------|--------|--------|
| 1. Keep the image config at install (§3) | `m2/config` | Done: PR #85 |
| 2. Launch plan, validation, resolver, `launch --plan` (§4–§6, §8, §9) | `m2/plan` | In review |
| 3. proot `--guest-env-fd`; launch starts proot (§7) | `m2/guest-env` | Not started |
| 4. Device acceptance test and request (§11) | `m2/device` | Not started |

## Step 1: config kept at install

An OCI install writes the verified config bytes to `containers/<alias>/config.json` and records
`provenance.config_digest`. Containers installed before have neither.

## Step 2: the launch plan

`pr-cli launch <alias> --plan` prints `{"schema":1,"plan":{…}}` and exits 0, or prints one line
`pr-cli: launch: <CODE>: <message>` on stderr (and, with `--json`, the error object on stdout)
and exits 125, 126 or 127. Without `--plan` it validates the same way, then refuses with
`LAUNCH_NOT_AVAILABLE` (125) until step 3. The command is hidden from `--help`.

| Code | Exit | When |
|------|------|------|
| `INVALID_ALIAS` | 125 | not a name pr-cli accepts |
| `INSTALL_INSPECTION_FAILED` | 125 | the install state cannot be read |
| `CONTAINER_NOT_FOUND` | 125 | not installed |
| `CONTAINER_NOT_READY` | 125 | being installed, or the install was interrupted |
| `NOT_AN_OCI_CONTAINER` | 125 | a distribution (plugin) install; use `login` |
| `IMAGE_CONFIG_UNAVAILABLE` | 125 | no `config.json` and no explicit command, or it cannot be read |
| `CONFIG_INVALID` | 125 | malformed config, a wrong type, an image `Env` entry without `=`, a NUL or more than 128 KiB in the arguments, `config.json` over 1 MiB |
| `NO_COMMAND` | 125 | empty argv or empty argv[0] |
| `ENV_INVALID` | 125 | `--env` without `=`, an empty key or one with `=` or NUL, a NUL value, more than 128 KiB |
| `ENV_RESERVED` | 125 | `PROOT_*`, `LD_*` except `LD_LIBRARY_PATH`, `APP_PREFIX`, `APP_DNS_SERVERS`; setting or unsetting `PWD` |
| `USER_UNSUPPORTED` | 125 | `User` other than root (`0`, `root`, both parts of `uid:gid`) without `--user root` |
| `CWD_NOT_FOUND` | 125 | the working directory is missing or not a directory |
| `EXECUTABLE_NOT_FOUND` | 127 | the program is not in the rootfs or the guest `PATH` |
| `PATH_LOOP` | 127 | more than 40 symbolic links on the way |
| `LINK_SPELLING` | 127 | the program or interpreter is a hard link stored under another spelling of the app directory (#78); reinstall |
| `NOT_EXECUTABLE` | 126 | not a regular file, no execute bit, neither ELF nor `#!`, a malformed ELF |
| `WRONG_ARCHITECTURE` | 126 | an ELF that is not 64-bit little-endian for this device's machine |
| `INTERPRETER_NOT_FOUND` | 127 | the ELF `PT_INTERP` or `#!` interpreter is not in the rootfs |

The resolver (`guest_path.rs`) walks guest paths inside the rootfs: absolute link targets restart
at the rootfs, `..` stops there, a host path outside it is read as a guest path. A symlink to
`<rootfs>/.l2s/<file>` is the hard-link store and resolves to that file under the link's own guest
path; a target in the same container's store under another spelling is `LINK_SPELLING`.

Testing: 48 new unit tests (resolver 21, plan 24, CLI 3), red first; a hand mutation check of 24
mutants, all killed after tests were tightened in five places and one dead check removed (two not
run: removing the link limit hangs the loop test; an empty-`WorkingDir` filter is equivalent). A host run of
`launch --plan` against a throwaway prefix gave the expected plan, `INTERPRETER_NOT_FOUND` before
the loader was added, and `CONTAINER_NOT_FOUND`.
