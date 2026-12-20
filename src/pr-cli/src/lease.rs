use crate::install_marker::{ContainerLock, BUSY};
use crate::shared::{get_oci_container_dir, resolve_installed_rootfs, InstalledSourceType};
use std::os::unix::io::{AsRawFd, RawFd};
use std::path::{Path, PathBuf};

#[derive(Debug, PartialEq, Eq)]
pub enum LeaseError {
    Busy,
    Gone,
    Failed(String),
}

pub struct Lease {
    lock: ContainerLock,
    rootfs: String,
    source: InstalledSourceType,
}

pub fn lease_dir(name: &str, source: InstalledSourceType, rootfs: &str) -> PathBuf {
    match source {
        InstalledSourceType::Legacy => PathBuf::from(rootfs),
        InstalledSourceType::Oci => PathBuf::from(get_oci_container_dir(name)),
    }
}

impl Lease {
    pub fn take(name: &str) -> Result<Self, LeaseError> {
        let (rootfs, source) = resolve_installed_rootfs(name).ok_or(LeaseError::Gone)?;
        let lock = match ContainerLock::shared(&lease_dir(name, source, &rootfs)) {
            Ok(Some(lock)) => lock,
            Ok(None) => return Err(LeaseError::Gone),
            Err(error) if error == BUSY => return Err(LeaseError::Busy),
            Err(error) => return Err(LeaseError::Failed(error)),
        };
        if resolve_installed_rootfs(name) != Some((rootfs.clone(), source)) {
            return Err(LeaseError::Gone);
        }
        Ok(Self {
            lock,
            rootfs,
            source,
        })
    }

    pub fn rootfs(&self) -> &str {
        &self.rootfs
    }

    pub fn source(&self) -> InstalledSourceType {
        self.source
    }

    pub fn lock_fd(&self) -> RawFd {
        self.lock.as_raw_fd()
    }

    pub fn proot_args(&self) -> std::io::Result<Vec<String>> {
        proot_lease_args(&self.lock)
    }
}

pub fn proot_lease_args(fd: &impl AsRawFd) -> std::io::Result<Vec<String>> {
    let fd = inheritable(fd)?;
    Ok(lease_flag(fd))
}

pub fn lease_flag(fd: RawFd) -> Vec<String> {
    vec![format!("--lease-fd={}", fd)]
}

pub fn inheritable(fd: &impl AsRawFd) -> std::io::Result<RawFd> {
    let fd = fd.as_raw_fd();
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
    if flags < 0 {
        return Err(std::io::Error::last_os_error());
    }
    if unsafe { libc::fcntl(fd, libc::F_SETFD, flags & !libc::FD_CLOEXEC) } < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(fd)
}

pub fn holds_path(pid: u32, path: &Path) -> std::io::Result<bool> {
    for entry in std::fs::read_dir(format!("/proc/{}/fd", pid))? {
        if std::fs::read_link(entry?.path()).is_ok_and(|target| target == path) {
            return Ok(true);
        }
    }
    Ok(false)
}

pub fn busy_message(name: &str) -> String {
    format!(
        "'{}' is busy: an install, removal, rename or restore is running; try again once it finishes.",
        name
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::install_marker::InstallMarker;
    use std::fs;

    struct Prefix {
        base: PathBuf,
        _guard: std::sync::MutexGuard<'static, ()>,
    }

    impl Prefix {
        fn new(name: &str) -> Self {
            let guard = crate::shared::global_test_env_lock()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let base =
                std::env::temp_dir().join(format!("pr-cli-lease-{}-{}", name, std::process::id()));
            let _ = fs::remove_dir_all(&base);
            fs::create_dir_all(base.join("usr/var/lib/pr/containers")).expect("containers");
            fs::create_dir_all(base.join("usr/var/lib/pr/installed-rootfs")).expect("legacy");
            std::env::set_var("APP_PREFIX", base.join("usr"));
            Self {
                base: fs::canonicalize(base).expect("canonical"),
                _guard: guard,
            }
        }

        fn oci(&self, alias: &str) -> PathBuf {
            let dir = self.base.join("usr/var/lib/pr/containers").join(alias);
            fs::create_dir_all(dir.join("rootfs")).expect("rootfs");
            dir
        }

        fn legacy(&self, name: &str) -> PathBuf {
            let dir = self.base.join("usr/var/lib/pr/installed-rootfs").join(name);
            fs::create_dir_all(&dir).expect("rootfs");
            dir
        }
    }

    impl Drop for Prefix {
        fn drop(&mut self) {
            std::env::remove_var("APP_PREFIX");
            let _ = fs::remove_dir_all(&self.base);
        }
    }

    fn flock(path: &Path, operation: libc::c_int) -> Option<fs::File> {
        let file = crate::install_marker::open_directory(path).expect("open");
        let locked = unsafe { libc::flock(file.as_raw_fd(), operation | libc::LOCK_NB) } == 0;
        locked.then_some(file)
    }

    #[test]
    fn a_lease_holds_the_oci_container_directory_shared() {
        let prefix = Prefix::new("oci");
        let dir = prefix.oci("box");
        let lease = Lease::take("box").expect("lease");
        assert_eq!(lease.rootfs(), dir.join("rootfs").to_str().expect("path"));
        assert_eq!(lease.source(), InstalledSourceType::Oci);
        assert!(flock(&dir, libc::LOCK_EX).is_none());
        assert!(flock(&dir, libc::LOCK_SH).is_some());
        drop(lease);
        assert!(flock(&dir, libc::LOCK_EX).is_some());
    }

    #[test]
    fn a_lease_holds_a_legacy_rootfs_shared() {
        let prefix = Prefix::new("legacy");
        let dir = prefix.legacy("deb");
        let lease = Lease::take("deb").expect("lease");
        assert_eq!(lease.source(), InstalledSourceType::Legacy);
        assert!(flock(&dir, libc::LOCK_EX).is_none());
        drop(lease);
        assert!(flock(&dir, libc::LOCK_EX).is_some());
    }

    #[test]
    fn a_lease_is_busy_while_the_container_is_held_exclusive() {
        let prefix = Prefix::new("busy");
        let dir = prefix.oci("box");
        let held = flock(&dir, libc::LOCK_EX).expect("exclusive");
        assert_eq!(Lease::take("box").err(), Some(LeaseError::Busy));
        drop(held);
        assert!(Lease::take("box").is_ok());
    }

    #[test]
    fn a_lease_on_a_missing_or_unfinished_container_is_gone() {
        let prefix = Prefix::new("gone");
        assert_eq!(Lease::take("none").err(), Some(LeaseError::Gone));
        prefix.oci("half");
        let marker = InstallMarker::claim(&prefix.base.join("usr/var/lib/pr/containers"), "half")
            .expect("marker");
        assert_eq!(Lease::take("half").err(), Some(LeaseError::Gone));
        drop(marker);
    }

    #[test]
    fn proot_lease_args_keep_the_descriptor_across_exec() {
        let prefix = Prefix::new("args");
        prefix.oci("box");
        let lease = Lease::take("box").expect("lease");
        let fd = lease.lock_fd();
        let cloexec = |fd: RawFd| unsafe { libc::fcntl(fd, libc::F_GETFD) } & libc::FD_CLOEXEC;
        assert_ne!(cloexec(fd), 0);
        assert_eq!(lease.proot_args().expect("args"), lease_flag(fd));
        assert_eq!(cloexec(fd), 0);
    }

    #[test]
    fn the_lease_flag_names_the_descriptor_for_proot() {
        assert_eq!(lease_flag(7), vec!["--lease-fd=7".to_string()]);
    }

    #[test]
    fn inheritable_clears_close_on_exec_on_that_descriptor_only() {
        let first = fs::File::open("/").expect("first");
        let second = fs::File::open("/").expect("second");
        let cloexec = |file: &fs::File| {
            (unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETFD) }) & libc::FD_CLOEXEC
        };
        assert_eq!(inheritable(&first).expect("inheritable"), first.as_raw_fd());
        assert_eq!(cloexec(&first), 0);
        assert_ne!(cloexec(&second), 0);
    }

    #[test]
    fn holds_path_finds_an_open_directory_of_a_process() {
        let dir = std::env::temp_dir().join(format!("pr-cli-holds-{}", std::process::id()));
        fs::create_dir_all(&dir).expect("dir");
        let dir = fs::canonicalize(&dir).expect("canonical");
        let me = std::process::id();
        assert!(!holds_path(me, &dir).expect("read"));
        let open = crate::install_marker::open_directory(&dir).expect("open");
        assert!(holds_path(me, &dir).expect("read"));
        drop(open);
        assert!(!holds_path(me, &dir).expect("read"));
        assert!(holds_path(u32::MAX, &dir).is_err());
        let _ = fs::remove_dir(&dir);
    }

    #[test]
    fn the_busy_message_names_the_container_and_the_operations() {
        assert_eq!(
            busy_message("box"),
            "'box' is busy: an install, removal, rename or restore is running; try again once it finishes."
        );
    }
}
