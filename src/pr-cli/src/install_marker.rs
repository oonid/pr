use std::ffi::{CStr, CString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::io::{AsRawFd, FromRawFd};
use std::path::{Path, PathBuf};

pub const INSTALL_MARKER_SUFFIX: &str = ".pr-cli-installing";
pub const BUSY: &str = "busy";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PendingInstall {
    InProgress,
    Interrupted,
}

pub fn marker_path(parent: &Path, name: &str) -> PathBuf {
    parent.join(marker_name(name))
}

fn marker_name(name: &str) -> String {
    format!(".{}{}", name, INSTALL_MARKER_SUFFIX)
}

pub struct InstallMarker {
    path: PathBuf,
    _file: File,
    took_over: bool,
}

impl InstallMarker {
    pub fn claim(parent: &Path, name: &str) -> Result<Self, String> {
        fs::create_dir_all(parent).map_err(|e| format!("create {}: {}", parent.display(), e))?;
        let path = marker_path(parent, name);
        let mut opened: Option<(File, bool)> = None;
        for _ in 0..CLAIM_ATTEMPTS {
            if opened.is_none() {
                opened = open_marker(&path)?;
            }
            if let Some((file, _)) = &opened {
                if lock(file, libc::LOCK_EX) {
                    if still_at(file, &path) {
                        let (file, took_over) = opened.take().expect("opened marker");
                        return Ok(Self {
                            path,
                            _file: file,
                            took_over,
                        });
                    }
                    opened = None;
                    continue;
                }
            }
            std::thread::sleep(CLAIM_RETRY_DELAY);
        }
        Err(BUSY.to_string())
    }

    pub fn claim_reporting(parent: &Path, name: &str) -> Result<Self, String> {
        Self::claim(parent, name).inspect_err(|e| {
            if e == BUSY {
                crate::shared::msg_error(&format!(
                    "another pr-cli process is changing '{}'; try again once it finishes.",
                    name
                ));
            }
        })
    }

    pub fn took_over(&self) -> bool {
        self.took_over
    }

    pub fn finish(self) -> Result<(), String> {
        fs::remove_file(&self.path).map_err(|e| format!("remove {}: {}", self.path.display(), e))
    }
}

pub const IN_USE: &str = "in use";

pub fn in_use_message(name: &str) -> String {
    format!(
        "'{}' is in use: a session, a running container, a test or a backup holds it. Stop it and try again.",
        name
    )
}

pub struct ContainerLock {
    _file: File,
}

impl AsRawFd for ContainerLock {
    fn as_raw_fd(&self) -> std::os::unix::io::RawFd {
        self._file.as_raw_fd()
    }
}

impl ContainerLock {
    pub fn shared(dir: &Path) -> Result<Option<Self>, String> {
        lock_container(dir, libc::LOCK_SH)
    }

    pub fn exclusive(dir: &Path, name: &str) -> Result<Option<Self>, String> {
        lock_container(dir, libc::LOCK_EX).map_err(|e| {
            if e != BUSY {
                return e;
            }
            crate::shared::msg_error(&in_use_message(name));
            IN_USE.to_string()
        })
    }
}

pub(crate) fn open_directory(dir: &Path) -> std::io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(dir)
}

fn open_directory_granting_read(dir: &Path) -> std::io::Result<File> {
    match open_directory(dir) {
        Err(e) if e.raw_os_error() == Some(libc::EACCES) => {
            let meta = fs::symlink_metadata(dir)?;
            if !meta.is_dir() {
                return Err(e);
            }
            let mode = meta.mode() & 0o7777;
            fs::set_permissions(dir, fs::Permissions::from_mode(mode | 0o500))?;
            open_directory(dir)
        }
        other => other,
    }
}

fn lock_container(dir: &Path, operation: libc::c_int) -> Result<Option<ContainerLock>, String> {
    for _ in 0..CLAIM_ATTEMPTS {
        let file = match open_directory_granting_read(dir) {
            Ok(file) => file,
            Err(e) if matches!(e.raw_os_error(), Some(libc::ENOTDIR | libc::ELOOP)) => {
                if fs::symlink_metadata(dir).is_ok_and(|meta| meta.file_type().is_symlink()) {
                    return Err(symlink_refusal(dir));
                }
                return Ok(None);
            }
            Err(e) if e.raw_os_error() == Some(libc::ENOENT) => return Ok(None),
            Err(e) => return Err(format!("open {}: {}", dir.display(), e)),
        };
        if lock(&file, operation) {
            if still_at(&file, dir) {
                return Ok(Some(ContainerLock { _file: file }));
            }
            continue;
        }
        std::thread::sleep(CLAIM_RETRY_DELAY);
    }
    Err(BUSY.to_string())
}

pub fn symlink_refusal(dir: &Path) -> String {
    format!(
        "'{}' is a symbolic link; refusing",
        dir.file_name().unwrap_or(dir.as_os_str()).to_string_lossy()
    )
}

const CLAIM_ATTEMPTS: u32 = 10;
const CLAIM_RETRY_DELAY: std::time::Duration = std::time::Duration::from_millis(20);

fn open_marker(path: &Path) -> Result<Option<(File, bool)>, String> {
    let open = |create_new: bool| {
        OpenOptions::new()
            .write(true)
            .create_new(create_new)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path)
    };
    match open(true) {
        Ok(file) => Ok(Some((file, false))),
        Err(e) if e.kind() == ErrorKind::AlreadyExists => match open(false) {
            Ok(file) => Ok(Some((file, true))),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("open {}: {}", path.display(), e)),
        },
        Err(e) => Err(format!("create {}: {}", path.display(), e)),
    }
}

pub fn has_marker(parent: &Path, name: &str) -> bool {
    fs::symlink_metadata(marker_path(parent, name)).is_ok()
}

pub fn pending_install(parent: &Path, name: &str) -> Option<PendingInstall> {
    let path = marker_path(parent, name);
    fs::symlink_metadata(&path).ok()?;
    let held = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&path)
    {
        Ok(file) => !lock(&file, libc::LOCK_SH),
        Err(e) if e.kind() == ErrorKind::NotFound => return None,
        Err(_) => false,
    };
    Some(if held {
        PendingInstall::InProgress
    } else {
        PendingInstall::Interrupted
    })
}

pub(crate) fn inspect_pending_install(
    parent: &File,
    name: &str,
) -> io::Result<Option<PendingInstall>> {
    let leaf = CString::new(marker_name(name))
        .map_err(|error| io::Error::new(ErrorKind::InvalidInput, error))?;
    for _ in 0..CLAIM_ATTEMPTS {
        let Some(file) = open_at(parent, &leaf, libc::O_NONBLOCK)? else {
            return Ok(None);
        };
        if let Some(state) = inspect_marker(&file, parent, &leaf)? {
            return Ok(Some(state));
        }
    }
    Err(io::Error::new(
        ErrorKind::WouldBlock,
        "install marker changed during inspection",
    ))
}

fn inspect_marker(file: &File, parent: &File, leaf: &CStr) -> io::Result<Option<PendingInstall>> {
    let opened = file.metadata()?;
    if !opened.is_file() {
        return Err(std::io::Error::new(
            ErrorKind::InvalidData,
            "install marker is not a regular file",
        ));
    }
    let state = match try_lock(file, libc::LOCK_SH) {
        Ok(()) => PendingInstall::Interrupted,
        Err(error) if error.kind() == ErrorKind::WouldBlock => PendingInstall::InProgress,
        Err(error) => return Err(error),
    };
    let Some(named) = open_at(parent, leaf, libc::O_NONBLOCK)? else {
        return Ok(None);
    };
    let named = named.metadata()?;
    Ok((opened.dev() == named.dev() && opened.ino() == named.ino()).then_some(state))
}

pub(crate) fn open_at(parent: &File, leaf: &CStr, flags: libc::c_int) -> io::Result<Option<File>> {
    let fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            leaf.as_ptr(),
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC | flags,
        )
    };
    if fd >= 0 {
        return Ok(Some(unsafe { File::from_raw_fd(fd) }));
    }
    let error = io::Error::last_os_error();
    if error.kind() == ErrorKind::NotFound {
        Ok(None)
    } else {
        Err(error)
    }
}

pub fn marked_names(parent: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(parent) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|entry| {
            let file_name = entry.file_name();
            let name = file_name.to_str()?;
            let alias = name
                .strip_prefix('.')?
                .strip_suffix(INSTALL_MARKER_SUFFIX)?;
            crate::shared::is_valid_container_name(alias).then(|| alias.to_string())
        })
        .collect();
    names.sort();
    names
}

fn lock(file: &File, operation: libc::c_int) -> bool {
    try_lock(file, operation).is_ok()
}

fn try_lock(file: &File, operation: libc::c_int) -> std::io::Result<()> {
    if unsafe { libc::flock(file.as_raw_fd(), operation | libc::LOCK_NB) } == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

fn still_at(file: &File, path: &Path) -> bool {
    match (file.metadata(), fs::symlink_metadata(path)) {
        (Ok(open), Ok(named)) => open.dev() == named.dev() && open.ino() == named.ino(),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(prefix: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time")
            .as_nanos();
        std::env::temp_dir().join(format!("{}-{}-{}", prefix, std::process::id(), nanos))
    }

    fn entries(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .expect("read dir")
            .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_container_lock_skips_what_is_missing_or_not_a_directory() {
        let parent = unique_temp_dir("pr-cli-container-lock");
        fs::create_dir_all(&parent).expect("create parent");
        fs::write(parent.join("file"), b"x").expect("write file");
        for name in ["gone", "file"] {
            assert!(
                matches!(ContainerLock::shared(&parent.join(name)), Ok(None)),
                "{}",
                name
            );
            assert!(
                matches!(ContainerLock::exclusive(&parent.join(name), name), Ok(None)),
                "{}",
                name
            );
        }
        let _ = fs::remove_dir_all(parent);
    }

    #[test]
    fn a_container_lock_refuses_a_symbolic_link() {
        let parent = unique_temp_dir("pr-cli-container-lock-link");
        fs::create_dir_all(parent.join("real")).expect("create dir");
        std::os::unix::fs::symlink("real", parent.join("link")).expect("symlink");
        std::os::unix::fs::symlink("nowhere", parent.join("dangling")).expect("symlink");

        for name in ["link", "dangling"] {
            let refusal = Some(format!("'{}' is a symbolic link; refusing", name));
            assert_eq!(
                ContainerLock::shared(&parent.join(name)).err(),
                refusal,
                "{}",
                name
            );
            assert_eq!(
                ContainerLock::exclusive(&parent.join(name), name).err(),
                refusal,
                "{}",
                name
            );
        }
        let _ = fs::remove_dir_all(parent);
    }

    #[test]
    fn the_in_use_message_names_every_kind_of_holder() {
        assert_eq!(
            in_use_message("box"),
            "'box' is in use: a session, a running container, a test or a backup holds it. Stop it and try again."
        );
    }

    #[test]
    fn a_container_lock_adds_owner_read_once_and_reports_other_errors() {
        use std::os::unix::fs::PermissionsExt;
        let parent = unique_temp_dir("pr-cli-container-lock-mode");
        fs::create_dir_all(parent.join("sealed")).expect("create dir");
        fs::create_dir_all(parent.join("closed/inner")).expect("create dir");
        fs::set_permissions(parent.join("sealed"), fs::Permissions::from_mode(0o000))
            .expect("chmod");
        fs::set_permissions(parent.join("closed"), fs::Permissions::from_mode(0o000))
            .expect("chmod");

        let shared = ContainerLock::shared(&parent.join("sealed"));
        let sealed_mode = fs::metadata(parent.join("sealed")).map(|m| m.mode() & 0o7777);
        let hidden = ContainerLock::shared(&parent.join("closed/inner"));

        fs::set_permissions(parent.join("sealed"), fs::Permissions::from_mode(0o700))
            .expect("chmod back");
        fs::set_permissions(parent.join("closed"), fs::Permissions::from_mode(0o700))
            .expect("chmod back");
        assert!(matches!(shared, Ok(Some(_))));
        assert_eq!(sealed_mode.ok(), Some(0o500));
        assert!(matches!(&hidden, Err(e) if e.starts_with("open ")));
        let _ = fs::remove_dir_all(parent);
    }

    #[test]
    fn claim_puts_only_the_marker_beside_the_container() {
        let parent = unique_temp_dir("pr-cli-marker-claim");

        let marker = InstallMarker::claim(&parent, "box").expect("claim");

        assert_eq!(entries(&parent), vec![".box.pr-cli-installing".to_string()]);
        assert!(!marker.took_over());
        drop(marker);
        let _ = fs::remove_dir_all(parent);
    }

    #[test]
    fn finish_removes_the_marker() {
        let parent = unique_temp_dir("pr-cli-marker-finish");

        InstallMarker::claim(&parent, "box")
            .expect("claim")
            .finish()
            .expect("finish");

        assert!(entries(&parent).is_empty());
        assert_eq!(pending_install(&parent, "box"), None);
        let _ = fs::remove_dir_all(parent);
    }

    #[test]
    fn a_running_install_is_in_progress() {
        let parent = unique_temp_dir("pr-cli-marker-running");

        let marker = InstallMarker::claim(&parent, "box").expect("claim");

        assert_eq!(
            pending_install(&parent, "box"),
            Some(PendingInstall::InProgress)
        );
        assert_eq!(pending_install(&parent, "other"), None);
        drop(marker);
        let _ = fs::remove_dir_all(parent);
    }

    #[test]
    fn an_install_that_ended_without_finishing_is_interrupted() {
        let parent = unique_temp_dir("pr-cli-marker-killed");

        drop(InstallMarker::claim(&parent, "box").expect("claim"));

        assert_eq!(
            pending_install(&parent, "box"),
            Some(PendingInstall::Interrupted)
        );
        let _ = fs::remove_dir_all(parent);
    }

    #[test]
    fn a_name_without_a_marker_has_no_pending_install() {
        let parent = unique_temp_dir("pr-cli-marker-none");
        fs::create_dir_all(parent.join("box")).expect("create container");

        assert_eq!(pending_install(&parent, "box"), None);
        assert_eq!(pending_install(&parent.join("missing"), "box"), None);
        let _ = fs::remove_dir_all(parent);
    }

    #[test]
    fn a_second_claim_is_refused_while_the_first_is_held() {
        let parent = unique_temp_dir("pr-cli-marker-twice");
        let first = InstallMarker::claim(&parent, "box").expect("claim");

        let second = InstallMarker::claim(&parent, "box");

        assert_eq!(second.err(), Some(BUSY.to_string()));
        assert_eq!(
            pending_install(&parent, "box"),
            Some(PendingInstall::InProgress)
        );
        drop(first);
        let _ = fs::remove_dir_all(parent);
    }

    #[test]
    fn a_claim_takes_over_the_marker_of_a_killed_install() {
        let parent = unique_temp_dir("pr-cli-marker-take-over");
        drop(InstallMarker::claim(&parent, "box").expect("claim"));

        let marker = InstallMarker::claim(&parent, "box").expect("take over");

        assert!(marker.took_over());
        assert_eq!(
            pending_install(&parent, "box"),
            Some(PendingInstall::InProgress)
        );
        marker.finish().expect("finish");
        assert_eq!(pending_install(&parent, "box"), None);
        let _ = fs::remove_dir_all(parent);
    }

    fn hold_shared(path: &Path) -> File {
        let file = File::open(path).expect("open marker");
        assert_eq!(
            unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_SH | libc::LOCK_NB) },
            0
        );
        file
    }

    #[test]
    fn a_status_check_running_at_the_same_time_still_sees_an_interrupted_install() {
        let parent = unique_temp_dir("pr-cli-marker-probe");
        drop(InstallMarker::claim(&parent, "box").expect("claim"));
        let probe = hold_shared(&marker_path(&parent, "box"));

        assert_eq!(
            pending_install(&parent, "box"),
            Some(PendingInstall::Interrupted)
        );
        drop(probe);
        let _ = fs::remove_dir_all(parent);
    }

    #[test]
    fn inspection_ignores_open_markers_removed_or_replaced_before_observation() {
        let parent = unique_temp_dir("pr-cli-marker-replaced");
        let path = marker_path(&parent, "box");
        let original = InstallMarker::claim(&parent, "box").expect("claim marker");
        let opened = File::open(&path).expect("open marker");
        let dir = open_directory(&parent).expect("open layout directory");
        let leaf = c".box.pr-cli-installing";
        original.finish().expect("remove original marker");
        assert_eq!(
            inspect_marker(&opened, &dir, leaf).expect("probe removed"),
            None
        );
        assert_eq!(
            inspect_pending_install(&dir, "box").expect("missing marker"),
            None
        );

        let replacement = InstallMarker::claim(&parent, "box").expect("replace marker");
        assert_eq!(
            inspect_marker(&opened, &dir, leaf).expect("probe replaced"),
            None
        );
        assert_eq!(
            inspect_pending_install(&dir, "box").expect("probe current"),
            Some(PendingInstall::InProgress)
        );

        replacement.finish().expect("finish replacement");
        let _ = fs::remove_dir_all(parent);
    }

    #[test]
    fn inspection_reads_markers_from_the_open_layout() {
        let base = unique_temp_dir("pr-cli-layout-replaced");
        let parent = base.join("containers");
        let marker = InstallMarker::claim(&parent, "box").expect("claim marker");
        let dir = open_directory(&parent).expect("open layout directory");
        fs::rename(&parent, base.join("original")).expect("move original layout");
        fs::create_dir(&parent).expect("create replacement layout");
        assert_eq!(
            inspect_pending_install(&dir, "box").expect("probe original layout"),
            Some(PendingInstall::InProgress)
        );
        assert_eq!(
            inspect_pending_install(&open_directory(&parent).expect("replacement"), "box")
                .expect("probe replacement layout"),
            None
        );
        drop(marker);
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn a_claim_waits_out_a_status_check() {
        let parent = unique_temp_dir("pr-cli-marker-claim-probe");
        drop(InstallMarker::claim(&parent, "box").expect("claim"));
        let probe = hold_shared(&marker_path(&parent, "box"));
        let release = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(30));
            drop(probe);
        });

        let marker = InstallMarker::claim(&parent, "box");

        release.join().expect("join");
        assert!(marker.expect("claimed after the check").took_over());
        let _ = fs::remove_dir_all(parent);
    }

    #[test]
    fn marked_names_lists_every_name_with_a_marker() {
        let parent = unique_temp_dir("pr-cli-marker-names");
        drop(InstallMarker::claim(&parent, "box").expect("claim"));
        drop(InstallMarker::claim(&parent, "deb.old").expect("claim"));
        fs::create_dir_all(parent.join("plain")).expect("container");
        fs::write(parent.join(".notes"), b"x").expect("other dot file");
        fs::write(parent.join(".a b.pr-cli-installing"), b"").expect("invalid name");

        assert_eq!(
            marked_names(&parent),
            vec!["box".to_string(), "deb.old".to_string()]
        );
        assert!(marked_names(&parent.join("missing")).is_empty());
        let _ = fs::remove_dir_all(parent);
    }

    #[test]
    fn a_marker_that_is_a_symlink_is_not_followed() {
        let parent = unique_temp_dir("pr-cli-marker-symlink");
        let outside = unique_temp_dir("pr-cli-marker-symlink-target");
        fs::create_dir_all(&parent).expect("create parent");
        fs::write(&outside, b"x").expect("write outside");
        std::os::unix::fs::symlink(&outside, marker_path(&parent, "box")).expect("symlink");
        let held = File::open(&outside).expect("open outside");
        assert_eq!(
            unsafe { libc::flock(held.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) },
            0
        );

        assert_eq!(
            pending_install(&parent, "box"),
            Some(PendingInstall::Interrupted)
        );
        assert!(InstallMarker::claim(&parent, "box").is_err());
        assert_eq!(fs::read(&outside).expect("outside intact"), b"x");
        drop(held);
        let _ = fs::remove_dir_all(parent);
        let _ = fs::remove_file(outside);
    }
}
