use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::os::unix::fs::{FileExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};

const MAX_LINKS: usize = 40;
const MAX_HEADER: usize = 4096;
const MAX_PROGRAM_HEADERS: u16 = 256;
const PT_INTERP: u32 = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    pub guest: String,
    pub host: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolveError {
    NotFound,
    Loop,
    LinkSpelling { target: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProgramError {
    NotExecutable(String),
    WrongArchitecture(String),
    InterpreterNotFound(String),
    Interpreter(ResolveError, String),
}

pub fn resolve(rootfs: &Path, guest: &str) -> Result<Resolved, ResolveError> {
    let mut done: Vec<OsString> = Vec::new();
    let mut pending = parts(Path::new(guest));
    pending.reverse();
    let mut links = 0;
    while let Some(part) = pending.pop() {
        if part == ".." {
            done.pop();
            continue;
        }
        done.push(part);
        let host = host_path(rootfs, &done);
        let metadata = fs::symlink_metadata(&host).map_err(|_| ResolveError::NotFound)?;
        if metadata.file_type().is_symlink() {
            links += 1;
            if links > MAX_LINKS {
                return Err(ResolveError::Loop);
            }
            let target = fs::read_link(&host).map_err(|_| ResolveError::NotFound)?;
            if let Some(store) = l2s_store(rootfs, &target)? {
                if !pending.is_empty() {
                    return Err(ResolveError::NotFound);
                }
                return Ok(Resolved {
                    guest: guest_path(&done),
                    host: store_file(rootfs, store, &mut links)?,
                });
            }
            done.pop();
            if target.is_absolute() {
                done.clear();
            }
            pending.extend(parts(&target).into_iter().rev());
        } else if !metadata.is_dir() && !pending.is_empty() {
            return Err(ResolveError::NotFound);
        }
    }
    Ok(Resolved {
        guest: guest_path(&done),
        host: host_path(rootfs, &done),
    })
}

fn store_file(
    rootfs: &Path,
    mut store: PathBuf,
    links: &mut usize,
) -> Result<PathBuf, ResolveError> {
    loop {
        let metadata = fs::symlink_metadata(&store).map_err(|_| ResolveError::NotFound)?;
        if metadata.is_file() {
            return Ok(store);
        }
        *links += 1;
        if *links > MAX_LINKS {
            return Err(ResolveError::Loop);
        }
        let target = fs::read_link(&store).map_err(|_| ResolveError::NotFound)?;
        store = l2s_store(rootfs, &target)?.ok_or(ResolveError::NotFound)?;
    }
}

fn parts(path: &Path) -> Vec<OsString> {
    path.components()
        .filter_map(|component| match component {
            Component::Normal(name) => Some(name.to_os_string()),
            Component::ParentDir => Some(OsString::from("..")),
            _ => None,
        })
        .collect()
}

fn host_path(rootfs: &Path, parts: &[OsString]) -> PathBuf {
    parts
        .iter()
        .fold(rootfs.to_path_buf(), |path, part| path.join(part))
}

fn guest_path(parts: &[OsString]) -> String {
    let joined: Vec<String> = parts
        .iter()
        .map(|part| part.to_string_lossy().into_owned())
        .collect();
    format!("/{}", joined.join("/"))
}

fn l2s_store(rootfs: &Path, target: &Path) -> Result<Option<PathBuf>, ResolveError> {
    if !target.is_absolute() {
        return Ok(None);
    }
    let components: Vec<Component> = target.components().collect();
    let Some(at) = components
        .iter()
        .position(|component| component.as_os_str() == ".l2s")
    else {
        return Ok(None);
    };
    if components.len() != at + 2 {
        return Ok(None);
    }
    let base: PathBuf = components[..at].iter().collect();
    if base == rootfs {
        return Ok(Some(target.to_path_buf()));
    }
    let tail: Vec<Component> = rootfs.components().collect();
    let tail: PathBuf = tail[tail.len().saturating_sub(3)..].iter().collect();
    if base.ends_with(&tail) {
        return Err(ResolveError::LinkSpelling {
            target: target.to_string_lossy().into_owned(),
        });
    }
    Ok(None)
}

pub fn check_program(rootfs: &Path, program: &Resolved, machine: u16) -> Result<(), ProgramError> {
    let shown = &program.guest;
    let metadata = fs::metadata(&program.host)
        .map_err(|_| ProgramError::NotExecutable(format!("{} cannot be read", shown)))?;
    if !metadata.is_file() {
        return Err(ProgramError::NotExecutable(format!(
            "{} is not a regular file",
            shown
        )));
    }
    if metadata.permissions().mode() & 0o111 == 0 {
        return Err(ProgramError::NotExecutable(format!(
            "{} has no execute permission",
            shown
        )));
    }
    let file = fs::File::open(&program.host)
        .map_err(|_| ProgramError::NotExecutable(format!("{} cannot be read", shown)))?;
    let mut header = Vec::new();
    file.take(MAX_HEADER as u64)
        .read_to_end(&mut header)
        .map_err(|_| ProgramError::NotExecutable(format!("{} cannot be read", shown)))?;
    let interpreter = if header.starts_with(b"\x7fELF") {
        let file = fs::File::open(&program.host)
            .map_err(|_| ProgramError::NotExecutable(format!("{} cannot be read", shown)))?;
        elf_interpreter(&file, shown, machine)?
    } else if let Some(line) = header.strip_prefix(b"#!") {
        Some(script_interpreter(line, shown)?)
    } else {
        return Err(ProgramError::NotExecutable(format!(
            "{} is neither an ELF program nor a #! script",
            shown
        )));
    };
    let Some(interpreter) = interpreter else {
        return Ok(());
    };
    match resolve(rootfs, &interpreter) {
        Ok(found) if fs::metadata(&found.host).is_ok_and(|m| m.is_file()) => Ok(()),
        Ok(_) | Err(ResolveError::NotFound) => Err(ProgramError::InterpreterNotFound(interpreter)),
        Err(error) => Err(ProgramError::Interpreter(error, interpreter)),
    }
}

fn read_at(file: &fs::File, offset: u64, len: usize, shown: &str) -> Result<Vec<u8>, ProgramError> {
    let mut bytes = vec![0u8; len];
    file.read_exact_at(&mut bytes, offset)
        .map_err(|_| ProgramError::NotExecutable(format!("{} is a truncated ELF file", shown)))?;
    Ok(bytes)
}

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().expect("4 bytes"))
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().expect("8 bytes"))
}

fn elf_interpreter(
    file: &fs::File,
    shown: &str,
    machine: u16,
) -> Result<Option<String>, ProgramError> {
    let header = read_at(file, 0, 64, shown)?;
    if header[4] != 2 || header[5] != 1 {
        return Err(ProgramError::WrongArchitecture(format!(
            "{} is not a 64-bit little-endian ELF program",
            shown
        )));
    }
    let found = u16_at(&header, 18);
    if found != machine {
        return Err(ProgramError::WrongArchitecture(format!(
            "{} is built for ELF machine {}, this device runs machine {}",
            shown, found, machine
        )));
    }
    let table = u64_at(&header, 32);
    let entry_size = u64::from(u16_at(&header, 54));
    let entries = u16_at(&header, 56).min(MAX_PROGRAM_HEADERS);
    if entry_size < 56 {
        return if entries == 0 {
            Ok(None)
        } else {
            Err(ProgramError::NotExecutable(format!(
                "{} has a malformed ELF program header table",
                shown
            )))
        };
    }
    for index in 0..u64::from(entries) {
        let entry = read_at(file, table + index * entry_size, 56, shown)?;
        if u32_at(&entry, 0) != PT_INTERP {
            continue;
        }
        let size = u64_at(&entry, 32);
        if size == 0 || size > MAX_HEADER as u64 {
            return Err(ProgramError::NotExecutable(format!(
                "{} has a malformed ELF interpreter entry",
                shown
            )));
        }
        let path = read_at(file, u64_at(&entry, 8), size as usize, shown)?;
        let path = path.split(|byte| *byte == 0).next().unwrap_or_default();
        return Ok(Some(String::from_utf8_lossy(path).into_owned()));
    }
    Ok(None)
}

fn script_interpreter(line: &[u8], shown: &str) -> Result<String, ProgramError> {
    let line = line.split(|byte| *byte == b'\n').next().unwrap_or_default();
    let line = String::from_utf8_lossy(line);
    match line.split_whitespace().next() {
        Some(interpreter) => Ok(interpreter.to_string()),
        None => Err(ProgramError::NotExecutable(format!(
            "{} has an empty #! line",
            shown
        ))),
    }
}

pub const fn host_machine() -> u16 {
    if cfg!(target_arch = "aarch64") {
        183
    } else if cfg!(target_arch = "x86_64") {
        62
    } else if cfg!(target_arch = "arm") {
        40
    } else {
        3
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::{symlink, PermissionsExt};

    pub(crate) fn temp_rootfs(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("time")
            .as_nanos();
        let base =
            std::env::temp_dir().join(format!("pr-cli-{}-{}-{}", name, std::process::id(), nanos));
        let rootfs = base.join("containers/box/rootfs");
        fs::create_dir_all(&rootfs).expect("create rootfs");
        fs::canonicalize(rootfs).expect("canonical rootfs")
    }

    pub(crate) fn elf(machine: u16, interp: Option<&str>) -> Vec<u8> {
        let mut bytes = vec![0u8; 64 + 56];
        bytes[..4].copy_from_slice(b"\x7fELF");
        bytes[4] = 2;
        bytes[5] = 1;
        bytes[6] = 1;
        bytes[16..18].copy_from_slice(&2u16.to_le_bytes());
        bytes[18..20].copy_from_slice(&machine.to_le_bytes());
        bytes[32..40].copy_from_slice(&64u64.to_le_bytes());
        bytes[54..56].copy_from_slice(&56u16.to_le_bytes());
        let interp = interp.map(|path| [path.as_bytes(), b"\0"].concat());
        bytes[56..58].copy_from_slice(&u16::from(interp.is_some()).to_le_bytes());
        if let Some(interp) = interp {
            let offset = bytes.len() as u64;
            bytes[64..68].copy_from_slice(&3u32.to_le_bytes());
            bytes[72..80].copy_from_slice(&offset.to_le_bytes());
            bytes[96..104].copy_from_slice(&(interp.len() as u64).to_le_bytes());
            bytes.extend_from_slice(&interp);
        }
        bytes
    }

    pub(crate) fn put(rootfs: &Path, guest: &str, bytes: &[u8], mode: u32) {
        let path = rootfs.join(guest.trim_start_matches('/'));
        fs::create_dir_all(path.parent().expect("parent")).expect("create parent");
        fs::write(&path, bytes).expect("write file");
        fs::set_permissions(&path, fs::Permissions::from_mode(mode)).expect("chmod");
    }

    pub(crate) fn link(rootfs: &Path, guest: &str, target: &str) {
        let path = rootfs.join(guest.trim_start_matches('/'));
        fs::create_dir_all(path.parent().expect("parent")).expect("create parent");
        symlink(target, path).expect("symlink");
    }

    fn cleanup(rootfs: &Path) {
        let _ = fs::remove_dir_all(rootfs.ancestors().nth(3).expect("base"));
    }

    #[test]
    fn a_plain_file_resolves_to_itself() {
        let rootfs = temp_rootfs("gp-plain");
        put(&rootfs, "/bin/tool", b"x", 0o755);
        let resolved = resolve(&rootfs, "/bin/tool");
        cleanup(&rootfs);
        assert_eq!(
            resolved,
            Ok(Resolved {
                guest: "/bin/tool".to_string(),
                host: rootfs.join("bin/tool"),
            })
        );
    }

    #[test]
    fn a_missing_path_is_not_found() {
        let rootfs = temp_rootfs("gp-missing");
        let resolved = resolve(&rootfs, "/bin/none");
        cleanup(&rootfs);
        assert_eq!(resolved, Err(ResolveError::NotFound));
    }

    #[test]
    fn an_absolute_symlink_stays_inside_the_rootfs() {
        let rootfs = temp_rootfs("gp-abs");
        put(&rootfs, "/usr/bin/tool", b"x", 0o755);
        link(&rootfs, "/bin", "/usr/bin");
        let resolved = resolve(&rootfs, "/bin/tool").map(|r| r.guest);
        cleanup(&rootfs);
        assert_eq!(resolved, Ok("/usr/bin/tool".to_string()));
    }

    #[test]
    fn a_relative_symlink_resolves_from_its_directory() {
        let rootfs = temp_rootfs("gp-rel");
        put(&rootfs, "/usr/lib/real", b"x", 0o755);
        link(&rootfs, "/usr/bin/tool", "../lib/real");
        let resolved = resolve(&rootfs, "/usr/bin/tool").map(|r| r.guest);
        cleanup(&rootfs);
        assert_eq!(resolved, Ok("/usr/lib/real".to_string()));
    }

    #[test]
    fn dot_dot_stops_at_the_rootfs() {
        let rootfs = temp_rootfs("gp-dotdot");
        put(&rootfs, "/etc/passwd", b"x", 0o644);
        link(&rootfs, "/bin/up", "../../../../etc/passwd");
        let through_link = resolve(&rootfs, "/bin/up").map(|r| r.guest);
        let direct = resolve(&rootfs, "/../../etc/./passwd").map(|r| r.guest);
        cleanup(&rootfs);
        assert_eq!(through_link, Ok("/etc/passwd".to_string()));
        assert_eq!(direct, Ok("/etc/passwd".to_string()));
    }

    #[test]
    fn a_symlink_to_a_host_path_is_read_as_a_guest_path() {
        let rootfs = temp_rootfs("gp-host");
        let outside = rootfs.ancestors().nth(3).expect("base").join("outside");
        fs::write(&outside, b"secret").expect("write outside");
        link(&rootfs, "/bin/out", outside.to_str().expect("utf-8"));
        let resolved = resolve(&rootfs, "/bin/out");
        cleanup(&rootfs);
        assert_eq!(resolved, Err(ResolveError::NotFound));
    }

    #[test]
    fn a_symlink_loop_is_reported() {
        let rootfs = temp_rootfs("gp-loop");
        link(&rootfs, "/a", "/b");
        link(&rootfs, "/b", "/a");
        let resolved = resolve(&rootfs, "/a");
        cleanup(&rootfs);
        assert_eq!(resolved, Err(ResolveError::Loop));
    }

    #[test]
    fn a_file_used_as_a_directory_is_not_found() {
        let rootfs = temp_rootfs("gp-notdir");
        put(&rootfs, "/bin/tool", b"x", 0o755);
        let resolved = resolve(&rootfs, "/bin/tool/more");
        let parent = resolve(&rootfs, "/bin/tool/..");
        cleanup(&rootfs);
        assert_eq!(resolved, Err(ResolveError::NotFound));
        assert_eq!(parent, Err(ResolveError::NotFound));
    }

    #[test]
    fn an_l2s_link_resolves_to_its_store_file_under_its_own_guest_path() {
        let rootfs = temp_rootfs("gp-l2s");
        put(&rootfs, "/.l2s/.l2s.busybox0001", b"x", 0o755);
        let store = rootfs.join(".l2s/.l2s.busybox0001");
        link(&rootfs, "/bin/sh", store.to_str().expect("utf-8"));
        let resolved = resolve(&rootfs, "/bin/sh");
        cleanup(&rootfs);
        assert_eq!(
            resolved,
            Ok(Resolved {
                guest: "/bin/sh".to_string(),
                host: store,
            })
        );
    }

    fn store_pair(rootfs: &Path, intermediate_target: &str) -> PathBuf {
        put(rootfs, "/.l2s/.l2s.[0001.0002", b"x", 0o755);
        link(rootfs, "/.l2s/.l2s.[0001", intermediate_target);
        let intermediate = rootfs.join(".l2s/.l2s.[0001");
        link(rootfs, "/bin/printf", intermediate.to_str().expect("utf-8"));
        rootfs.join(".l2s/.l2s.[0001.0002")
    }

    #[test]
    fn an_l2s_link_through_its_intermediate_resolves_to_the_data_file() {
        let rootfs = temp_rootfs("gp-l2s-pair");
        let data = rootfs.join(".l2s/.l2s.[0001.0002");
        let data = store_pair(&rootfs, data.to_str().expect("utf-8"));
        let resolved = resolve(&rootfs, "/bin/printf");
        cleanup(&rootfs);
        assert_eq!(
            resolved,
            Ok(Resolved {
                guest: "/bin/printf".to_string(),
                host: data,
            })
        );
    }

    #[test]
    fn an_intermediate_under_another_spelling_of_the_rootfs_is_reported() {
        let rootfs = temp_rootfs("gp-l2s-pair-spelling");
        let target =
            "/data/user/0/pkg/files/usr/var/lib/pr/containers/box/rootfs/.l2s/.l2s.[0001.0002";
        store_pair(&rootfs, target);
        let resolved = resolve(&rootfs, "/bin/printf");
        cleanup(&rootfs);
        assert_eq!(
            resolved,
            Err(ResolveError::LinkSpelling {
                target: target.to_string()
            })
        );
    }

    #[test]
    fn an_intermediate_pointing_out_of_the_store_is_not_found() {
        let rootfs = temp_rootfs("gp-l2s-pair-out");
        put(&rootfs, "/etc/passwd", b"x", 0o755);
        let outside = rootfs.join("etc/passwd");
        store_pair(&rootfs, outside.to_str().expect("utf-8"));
        let resolved = resolve(&rootfs, "/bin/printf");
        cleanup(&rootfs);
        assert_eq!(resolved, Err(ResolveError::NotFound));
    }

    #[test]
    fn intermediates_that_loop_are_reported() {
        let rootfs = temp_rootfs("gp-l2s-pair-loop");
        let intermediate = rootfs.join(".l2s/.l2s.[0001");
        store_pair(&rootfs, intermediate.to_str().expect("utf-8"));
        let resolved = resolve(&rootfs, "/bin/printf");
        cleanup(&rootfs);
        assert_eq!(resolved, Err(ResolveError::Loop));
    }

    #[test]
    fn a_link_into_a_subdirectory_of_the_store_is_an_ordinary_link() {
        let rootfs = temp_rootfs("gp-l2s-nested");
        put(&rootfs, "/.l2s/sub/file", b"x", 0o755);
        let nested = rootfs.join(".l2s/sub/file");
        link(&rootfs, "/bin/sh", nested.to_str().expect("utf-8"));
        let resolved = resolve(&rootfs, "/bin/sh");
        cleanup(&rootfs);
        assert_eq!(resolved, Err(ResolveError::NotFound));
    }

    #[test]
    fn an_l2s_link_under_another_spelling_of_the_rootfs_is_reported() {
        let rootfs = temp_rootfs("gp-spelling");
        let target = "/data/user/0/pkg/files/usr/var/lib/pr/containers/box/rootfs/.l2s/.l2s.sh0001";
        link(&rootfs, "/bin/sh", target);
        let resolved = resolve(&rootfs, "/bin/sh");
        cleanup(&rootfs);
        assert_eq!(
            resolved,
            Err(ResolveError::LinkSpelling {
                target: target.to_string()
            })
        );
    }

    #[test]
    fn an_l2s_store_of_another_container_is_not_a_spelling_problem() {
        let rootfs = temp_rootfs("gp-other");
        link(
            &rootfs,
            "/bin/sh",
            "/data/data/pkg/files/usr/var/lib/pr/containers/other/rootfs/.l2s/.l2s.sh0001",
        );
        let resolved = resolve(&rootfs, "/bin/sh");
        cleanup(&rootfs);
        assert_eq!(resolved, Err(ResolveError::NotFound));
    }

    fn program(rootfs: &Path, guest: &str) -> Result<(), ProgramError> {
        let resolved = resolve(rootfs, guest).expect("resolve program");
        check_program(rootfs, &resolved, 183)
    }

    #[test]
    fn a_static_elf_for_this_machine_passes() {
        let rootfs = temp_rootfs("gp-static");
        put(&rootfs, "/bin/tool", &elf(183, None), 0o755);
        let checked = program(&rootfs, "/bin/tool");
        cleanup(&rootfs);
        assert_eq!(checked, Ok(()));
    }

    #[test]
    fn a_file_without_an_execute_bit_is_not_executable() {
        let rootfs = temp_rootfs("gp-mode");
        put(&rootfs, "/bin/tool", &elf(183, None), 0o644);
        let checked = program(&rootfs, "/bin/tool");
        cleanup(&rootfs);
        assert!(
            matches!(checked, Err(ProgramError::NotExecutable(_))),
            "{:?}",
            checked
        );
    }

    #[test]
    fn a_directory_is_not_executable() {
        let rootfs = temp_rootfs("gp-dir");
        fs::create_dir_all(rootfs.join("bin/tool")).expect("dir");
        let checked = program(&rootfs, "/bin/tool");
        cleanup(&rootfs);
        assert!(
            matches!(checked, Err(ProgramError::NotExecutable(_))),
            "{:?}",
            checked
        );
    }

    #[test]
    fn an_elf_for_another_machine_is_the_wrong_architecture() {
        let rootfs = temp_rootfs("gp-arch");
        put(&rootfs, "/bin/tool", &elf(62, None), 0o755);
        let checked = program(&rootfs, "/bin/tool");
        cleanup(&rootfs);
        assert!(
            matches!(checked, Err(ProgramError::WrongArchitecture(_))),
            "{:?}",
            checked
        );
    }

    #[test]
    fn a_32_bit_elf_is_the_wrong_architecture() {
        let rootfs = temp_rootfs("gp-elf32");
        let mut bytes = elf(183, None);
        bytes[4] = 1;
        put(&rootfs, "/bin/tool", &bytes, 0o755);
        let checked = program(&rootfs, "/bin/tool");
        cleanup(&rootfs);
        assert!(
            matches!(checked, Err(ProgramError::WrongArchitecture(_))),
            "{:?}",
            checked
        );
    }

    #[test]
    fn a_dynamic_elf_needs_its_interpreter() {
        let rootfs = temp_rootfs("gp-interp");
        put(
            &rootfs,
            "/bin/tool",
            &elf(183, Some("/lib/ld-musl-aarch64.so.1")),
            0o755,
        );
        let missing = program(&rootfs, "/bin/tool");
        put(&rootfs, "/lib/ld-musl-aarch64.so.1", &elf(183, None), 0o755);
        let present = program(&rootfs, "/bin/tool");
        cleanup(&rootfs);
        assert_eq!(
            missing,
            Err(ProgramError::InterpreterNotFound(
                "/lib/ld-musl-aarch64.so.1".to_string()
            ))
        );
        assert_eq!(present, Ok(()));
    }

    #[test]
    fn a_script_needs_its_interpreter() {
        let rootfs = temp_rootfs("gp-script");
        put(
            &rootfs,
            "/app/run",
            b"#!/usr/bin/env  python3\nprint(1)\n",
            0o755,
        );
        let missing = program(&rootfs, "/app/run");
        put(&rootfs, "/usr/bin/env", &elf(183, None), 0o755);
        let present = program(&rootfs, "/app/run");
        cleanup(&rootfs);
        assert_eq!(
            missing,
            Err(ProgramError::InterpreterNotFound(
                "/usr/bin/env".to_string()
            ))
        );
        assert_eq!(present, Ok(()));
    }

    #[test]
    fn a_file_that_is_neither_elf_nor_script_is_not_executable() {
        let rootfs = temp_rootfs("gp-data");
        put(&rootfs, "/bin/tool", b"just text", 0o755);
        let checked = program(&rootfs, "/bin/tool");
        cleanup(&rootfs);
        assert!(
            matches!(checked, Err(ProgramError::NotExecutable(_))),
            "{:?}",
            checked
        );
    }

    #[test]
    fn an_interpreter_behind_an_old_spelling_link_reports_the_spelling() {
        let rootfs = temp_rootfs("gp-interp-spelling");
        put(&rootfs, "/bin/tool", &elf(183, Some("/lib/ld.so")), 0o755);
        let target = "/data/user/0/pkg/files/usr/var/lib/pr/containers/box/rootfs/.l2s/.l2s.ld0001";
        link(&rootfs, "/lib/ld.so", target);
        let checked = program(&rootfs, "/bin/tool");
        cleanup(&rootfs);
        assert_eq!(
            checked,
            Err(ProgramError::Interpreter(
                ResolveError::LinkSpelling {
                    target: target.to_string()
                },
                "/lib/ld.so".to_string()
            ))
        );
    }
}
