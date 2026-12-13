use crate::install_marker::{has_marker, pending_install, PendingInstall};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub const DEFAULT_FAKE_KERNEL_RELEASE: &str = "6.17.0-pr";
pub const DEFAULT_FAKE_KERNEL_VERSION: &str =
    "#1 SMP PREEMPT_DYNAMIC Fri, 10 Oct 2025 00:00:00 +0000";
pub const DEFAULT_PRIMARY_NAMESERVER: &str = "8.8.8.8";
pub const DEFAULT_SECONDARY_NAMESERVER: &str = "8.8.4.4";

/// First line of a resolv.conf that pr-cli owns and rewrites at each login.
pub const RESOLV_CONF_MARKER: &str =
    "# Managed by pr-cli: refreshed at login from the active network's DNS. Delete this line to keep your own servers.\n";

/// What pr-cli wrote before network DNS, so existing installs are refreshed too.
const LEGACY_RESOLV_CONFS: [&str; 2] = [
    "nameserver 8.8.8.8\nnameserver 8.8.4.4\n",
    "nameserver 8.8.8.8\nnameserver 1.1.1.1\n",
];

/// DNS servers of the active Android network, passed by the app as `APP_DNS_SERVERS` (comma-separated).
pub fn network_dns_servers() -> Vec<String> {
    std::env::var("APP_DNS_SERVERS")
        .map(|v| {
            v.split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

/// At most three nameservers (the musl and glibc limit): up to two from the network, so some
/// networks that block public DNS still resolve, then the public servers as fallback.
pub fn resolv_conf_contents(network: &[String]) -> String {
    let mut servers: Vec<String> = Vec::new();
    for raw in network {
        // A scoped or link-local address (fe80::1%wlan0) cannot be used from resolv.conf.
        let ip = match raw.parse::<std::net::IpAddr>() {
            Ok(std::net::IpAddr::V6(v6)) if (v6.segments()[0] & 0xffc0) == 0xfe80 => continue,
            Ok(ip) => ip.to_string(),
            Err(_) => continue,
        };
        if !servers.contains(&ip) && servers.len() < 2 {
            servers.push(ip);
        }
    }
    for fallback in [DEFAULT_PRIMARY_NAMESERVER, DEFAULT_SECONDARY_NAMESERVER] {
        if servers.len() < 3 && !servers.iter().any(|s| s == fallback) {
            servers.push(fallback.to_string());
        }
    }
    let mut contents = String::from(RESOLV_CONF_MARKER);
    for server in servers {
        contents.push_str(&format!("nameserver {}\n", server));
    }
    contents
}

pub fn read_rootfs_file(
    rootfs: &std::path::Path,
    relative: &str,
) -> Result<Option<String>, String> {
    use std::os::unix::fs::PermissionsExt;
    let path = crate::oci::resolve_in_root(rootfs, std::path::Path::new(relative), true)?;
    match std::fs::read_to_string(&path) {
        Ok(contents) => return Ok(Some(contents)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            let meta = std::fs::symlink_metadata(&path)
                .map_err(|e| format!("stat {}: {}", path.display(), e))?;
            if !meta.is_file() {
                return Err(format!("read {}: {}", path.display(), e));
            }
            let mode = meta.permissions().mode() | 0o400;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode))
                .map_err(|e| format!("chmod {}: {}", path.display(), e))?;
        }
        Err(e) => return Err(format!("read {}: {}", path.display(), e)),
    }
    std::fs::read_to_string(&path)
        .map(Some)
        .map_err(|e| format!("read {}: {}", path.display(), e))
}

pub fn write_rootfs_file(
    rootfs: &std::path::Path,
    relative: &str,
    contents: &str,
    mode: Option<u32>,
) -> Result<(), String> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let path = crate::oci::resolve_in_root(rootfs, std::path::Path::new(relative), false)?;
    let file_name = path
        .file_name()
        .ok_or_else(|| format!("no file name in {}", relative))?
        .to_string_lossy()
        .into_owned();
    let mode = match mode {
        Some(mode) => mode,
        None => {
            match crate::oci::resolve_in_root(rootfs, std::path::Path::new(relative), true)
                .and_then(|current| std::fs::symlink_metadata(&current).map_err(|e| e.to_string()))
            {
                Ok(meta) if meta.is_file() => (meta.permissions().mode() & 0o7777) | 0o600,
                _ => 0o644,
            }
        }
    };
    let tmp = path.with_file_name(format!(".{}.pr-cli.{}", file_name, std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    let write = || -> std::io::Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode)
            .open(&tmp)?;
        std::io::Write::write_all(&mut file, contents.as_bytes())?;
        file.set_permissions(std::fs::Permissions::from_mode(mode))?;
        std::fs::rename(&tmp, &path)
    };
    write().map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("write {}: {}", path.display(), e)
    })
}

/// The current resolv.conf for [`resolv_conf_is_managed`]: None only when the file is missing. A file
/// that cannot be read as text (not UTF-8, no permission) is the user's, so it reads as unmanaged.
pub fn read_existing_resolv_conf(path: &str) -> Option<String> {
    match std::fs::read_to_string(path) {
        Ok(contents) => Some(contents),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => Some(String::new()),
    }
}

/// True when login may rewrite resolv.conf: missing, written by pr-cli, or an old pr-cli default.
pub fn resolv_conf_is_managed(existing: Option<&str>) -> bool {
    match existing {
        None => true,
        Some(contents) => {
            contents.starts_with(RESOLV_CONF_MARKER) || LEGACY_RESOLV_CONFS.contains(&contents)
        }
    }
}
pub const DEFAULT_PATH_ENV_SUFFIX: &str =
    "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin:/usr/local/games:/usr/games";

pub struct Identity {
    pub user: String,
    pub groups: Vec<(String, u32)>,
}

fn lookup_name<T>(
    lookup: impl Fn(&mut T, &mut [libc::c_char], &mut *mut T) -> libc::c_int,
    name_of: impl Fn(&T) -> *const libc::c_char,
) -> Option<String> {
    use std::ffi::CStr;
    let mut entry: T = unsafe { std::mem::zeroed() };
    let mut buf = vec![0 as libc::c_char; 4096];
    loop {
        let mut result: *mut T = std::ptr::null_mut();
        let ret = lookup(&mut entry, &mut buf, &mut result);
        if ret == libc::ERANGE && buf.len() < 1 << 20 {
            buf.resize(buf.len() * 2, 0);
            continue;
        }
        if ret != 0 || result.is_null() {
            return None;
        }
        let name = unsafe { CStr::from_ptr(name_of(&entry)) };
        return Some(name.to_string_lossy().into_owned());
    }
}

pub fn current_identity() -> Identity {
    let uid = unsafe { libc::getuid() };
    let user = lookup_name(
        |pw: &mut libc::passwd, buf, result| unsafe {
            libc::getpwuid_r(uid, pw, buf.as_mut_ptr(), buf.len(), result)
        },
        |pw| pw.pw_name,
    )
    .unwrap_or_else(|| uid.to_string());

    let mut gids = vec![unsafe { libc::getgid() }];
    let count = unsafe { libc::getgroups(0, std::ptr::null_mut()) };
    if count > 0 {
        let mut buf = vec![0 as libc::gid_t; count as usize];
        let got = unsafe { libc::getgroups(count, buf.as_mut_ptr()) };
        buf.truncate(got.max(0) as usize);
        for gid in buf {
            if !gids.contains(&gid) {
                gids.push(gid);
            }
        }
    }
    let groups = gids
        .into_iter()
        .map(|gid| {
            let name = lookup_name(
                |gr: &mut libc::group, buf, result| unsafe {
                    libc::getgrgid_r(gid, gr, buf.as_mut_ptr(), buf.len(), result)
                },
                |gr| gr.gr_name,
            )
            .unwrap_or_else(|| gid.to_string());
            (name, gid)
        })
        .collect();
    Identity { user, groups }
}

pub fn global_test_env_lock() -> &'static std::sync::Mutex<()> {
    use std::sync::{Mutex, OnceLock};
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstalledSourceType {
    Legacy,
    Oci,
}

pub fn get_prefix() -> String {
    let prefix = std::env::var("APP_PREFIX")
        .unwrap_or_else(|_| "/data/data/id.or.oo.pr/files/usr".to_string());
    std::fs::canonicalize(&prefix)
        .ok()
        .and_then(|path| path.into_os_string().into_string().ok())
        .unwrap_or(prefix)
}

/// The other path of the same primary-user app data directory. L2S links store absolute host
/// paths, so links made from the app (`/data/user/0/<pkg>`) and from `adb run-as`
/// (`/data/data/<pkg>`) only resolve when both paths are bound.
pub fn path_alias(path: &std::path::Path) -> Option<std::path::PathBuf> {
    let (from, to) = if path.starts_with("/data/data") {
        ("/data/data", "/data/user/0")
    } else if path.starts_with("/data/user/0") {
        ("/data/user/0", "/data/data")
    } else {
        return None;
    };
    Some(std::path::Path::new(to).join(path.strip_prefix(from).ok()?))
}

pub fn app_dir_alias(app_dir: &std::path::Path) -> Option<std::path::PathBuf> {
    let pkg = app_dir.file_name()?;
    let parent = app_dir.parent()?;
    if parent == std::path::Path::new("/data/data") {
        Some(std::path::Path::new("/data/user/0").join(pkg))
    } else if parent == std::path::Path::new("/data/user/0") {
        Some(std::path::Path::new("/data/data").join(pkg))
    } else {
        None
    }
}

pub fn get_bin_dir() -> String {
    format!("{}/bin", get_prefix())
}

pub fn get_plugins_dir() -> String {
    format!("{}/etc/pr", get_prefix())
}

pub fn get_installed_rootfs_dir() -> String {
    format!("{}/var/lib/pr/installed-rootfs", get_prefix())
}

fn get_oci_containers_dir_for_prefix(prefix: &str) -> String {
    format!("{}/var/lib/pr/containers", prefix)
}

fn get_oci_container_dir_for_prefix(prefix: &str, name: &str) -> String {
    format!("{}/{}", get_oci_containers_dir_for_prefix(prefix), name)
}

fn get_oci_container_rootfs_dir_for_prefix(prefix: &str, name: &str) -> String {
    format!("{}/rootfs", get_oci_container_dir_for_prefix(prefix, name))
}

fn get_oci_container_manifest_path_for_prefix(prefix: &str, name: &str) -> String {
    format!(
        "{}/manifest.json",
        get_oci_container_dir_for_prefix(prefix, name)
    )
}

pub fn get_oci_containers_dir() -> String {
    get_oci_containers_dir_for_prefix(&get_prefix())
}

pub fn get_oci_container_dir(name: &str) -> String {
    get_oci_container_dir_for_prefix(&get_prefix(), name)
}

pub fn get_oci_container_rootfs_dir(name: &str) -> String {
    get_oci_container_rootfs_dir_for_prefix(&get_prefix(), name)
}

pub fn get_oci_container_manifest_path(name: &str) -> String {
    get_oci_container_manifest_path_for_prefix(&get_prefix(), name)
}

pub fn get_oci_container_config_path(name: &str) -> String {
    format!("{}/config.json", get_oci_container_dir(name))
}

pub fn is_valid_container_name(name: &str) -> bool {
    name.chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric())
        && !name.contains("..")
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '+' | '-'))
}

pub fn resolve_installed_rootfs(name: &str) -> Option<(String, InstalledSourceType)> {
    if !is_valid_container_name(name) {
        return None;
    }
    let legacy_parent = get_installed_rootfs_dir();
    let legacy_rootfs = format!("{}/{}", legacy_parent, name);
    if std::path::Path::new(&legacy_rootfs).is_dir()
        && !has_marker(std::path::Path::new(&legacy_parent), name)
    {
        return Some((legacy_rootfs, InstalledSourceType::Legacy));
    }

    let oci_rootfs = get_oci_container_rootfs_dir(name);
    if std::path::Path::new(&oci_rootfs).is_dir()
        && !has_marker(std::path::Path::new(&get_oci_containers_dir()), name)
    {
        return Some((oci_rootfs, InstalledSourceType::Oci));
    }

    None
}

pub fn container_parent_dir(source: InstalledSourceType) -> String {
    match source {
        InstalledSourceType::Legacy => get_installed_rootfs_dir(),
        InstalledSourceType::Oci => get_oci_containers_dir(),
    }
}

pub fn pending_container(name: &str) -> Option<(String, InstalledSourceType, PendingInstall)> {
    if !is_valid_container_name(name) {
        return None;
    }
    [InstalledSourceType::Legacy, InstalledSourceType::Oci]
        .into_iter()
        .find_map(|source| {
            let parent = container_parent_dir(source);
            pending_install(std::path::Path::new(&parent), name)
                .map(|state| (format!("{}/{}", parent, name), source, state))
        })
}

pub fn get_download_cache_dir() -> String {
    format!("{}/var/lib/pr/dlcache", get_prefix())
}

pub fn get_default_path_env() -> String {
    DEFAULT_PATH_ENV_SUFFIX.to_string()
}

pub fn get_native_lib_dir() -> String {
    std::fs::read_link("/proc/self/exe")
        .ok()
        .and_then(|p| p.parent().map(|p| p.display().to_string()))
        .unwrap_or_else(get_bin_dir)
}

pub fn get_native_proot() -> String {
    format!("{}/libproot.so", get_native_lib_dir())
}

pub fn get_native_loader() -> String {
    format!("{}/libproot-loader.so", get_native_lib_dir())
}

pub fn msg_status(text: &str) {
    println!("\x1b[1;34m[\x1b[32m*\x1b[1;34m\x1b[36m {}\x1b[0m", text);
}

pub fn msg_error(text: &str) {
    println!("\x1b[1;34m[\x1b[31m!\x1b[1;34m\x1b[36m {}\x1b[0m", text);
}

pub fn msg_warning(text: &str) {
    eprintln!("\x1b[1;34m[\x1b[31m!\x1b[1;34m\x1b[36m {}\x1b[0m", text);
}

pub fn can_read_dir(path: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    let mode = meta.permissions().mode();
    (mode & 0o5) != 0
}

pub fn can_read_file(path: &str) -> bool {
    std::fs::read(path).is_ok()
}

pub fn can_list_dir(path: &str) -> bool {
    std::fs::read_dir(path).is_ok()
}

pub fn android_system_binds() -> Vec<String> {
    use std::path::Path;
    [
        "/apex",
        "/odm",
        "/product",
        "/system",
        "/system_ext",
        "/vendor",
        "/linkerconfig/ld.config.txt",
        "/linkerconfig/com.android.art/ld.config.txt",
        "/plat_property_contexts",
        "/property_contexts",
    ]
    .iter()
    .filter_map(|system_mnt| {
        let p = Path::new(system_mnt);
        if !p.exists() {
            return None;
        }
        let real = p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
        let real_str = real.to_string_lossy().to_string();
        let readable = if real.is_dir() {
            can_read_dir(&real_str)
        } else {
            real.is_file() && can_read_file(&real_str)
        };
        readable.then_some(real_str)
    })
    .collect()
}

pub fn build_proot_args(
    rootfs: &str,
    isolated: bool,
    no_link2symlink: bool,
    custom_bind: &[String],
) -> Vec<String> {
    use std::path::Path;

    let prefix = get_prefix();

    let l2s_dir = format!("{}/.l2s", rootfs);
    match lstat_in_rootfs(Path::new(rootfs), ".l2s") {
        Some(metadata) if metadata.is_dir() => std::env::set_var("PROOT_L2S_DIR", &l2s_dir),
        found => {
            std::env::remove_var("PROOT_L2S_DIR");
            if found.is_some() {
                msg_warning(&format!(
                    "not using {} for hard links: it is not a directory (links are kept beside their files)",
                    l2s_dir
                ));
            }
        }
    }

    let mut args: Vec<String> = Vec::new();

    for bnd in custom_bind {
        args.push(format!("--bind={}", bnd));
    }

    if !isolated {
        for data_dir in &[
            "/data/app",
            "/data/dalvik-cache",
            "/data/misc/apexdata/com.android.art/dalvik-cache",
        ] {
            if Path::new(data_dir).is_dir() && can_read_dir(data_dir) {
                args.push(format!("--bind={}", data_dir));
            }
        }

        if let Some(app_dir) = Path::new(&prefix).parent().and_then(Path::parent) {
            let apps_dir = app_dir.join("files/apps");
            if apps_dir.is_dir() {
                args.push(format!("--bind={}", apps_dir.display()));
            }

            args.push(format!("--bind={}/cache", app_dir.display()));
            args.push(format!("--bind={}", app_dir.display()));
            if let Some(alias) = app_dir_alias(app_dir).filter(|a| a.is_dir()) {
                args.push(format!("--bind={}", alias.display()));
            }
        }

        if can_list_dir("/storage") {
            args.push("--bind=/storage".to_string());
            args.push("--bind=/storage/emulated/0:/sdcard".to_string());
        } else {
            let storage_path = if can_list_dir("/storage/self/primary/") {
                Some("/storage/self/primary")
            } else if can_list_dir("/storage/emulated/0/") {
                Some("/storage/emulated/0")
            } else if can_list_dir("/sdcard/") {
                Some("/sdcard")
            } else {
                None
            };

            if let Some(sp) = storage_path {
                args.push(format!("--bind={}:/sdcard", sp));
                args.push(format!("--bind={}:/storage/emulated/0", sp));
                args.push(format!("--bind={}:/storage/self/primary", sp));
            }
        }

        for system_mnt in android_system_binds() {
            args.push(format!("--bind={}", system_mnt));
        }

        args.push(format!("--bind={}", prefix));
    }

    if ensure_rootfs_tmp(rootfs) {
        args.extend(rootfs_bind(rootfs, "tmp", "/dev/shm", true));
    } else {
        msg_warning(&format!(
            "{}/tmp is not a directory: /dev/shm is not mounted and /tmp may not be usable",
            rootfs
        ));
    }

    args.push("--bind=/dev".to_string());
    args.push("--bind=/proc".to_string());
    args.push("--bind=/sys".to_string());

    args.push("--bind=/proc/self/fd:/dev/fd".to_string());
    args.push("--bind=/dev/urandom:/dev/random".to_string());

    for (fake, real) in &[
        ("proc/.loadavg", "/proc/loadavg"),
        ("proc/.stat", "/proc/stat"),
        ("proc/.uptime", "/proc/uptime"),
        ("proc/.version", "/proc/version"),
        ("proc/.vmstat", "/proc/vmstat"),
    ] {
        if !can_read_file(real) {
            args.extend(rootfs_bind(rootfs, fake, real, false));
        }
    }

    if Path::new("/sys/fs/selinux").exists() {
        args.extend(rootfs_bind(rootfs, "sys/.empty", "/sys/fs/selinux", true));
    }

    args.push("-L".to_string());

    let kernel_release = std::env::var("PROOT_DISTRO_KERNEL_RELEASE")
        .unwrap_or_else(|_| DEFAULT_FAKE_KERNEL_RELEASE.to_string());
    args.push(format!("--kernel-release={}", kernel_release,));

    if !no_link2symlink {
        args.push("--link2symlink".to_string());
    }

    args.push("--kill-on-exit".to_string());

    args.push("--change-id=0:0".to_string());

    args.push(format!("--rootfs={}", rootfs));
    args.push("--cwd=/".to_string());

    args
}

pub fn ensure_rootfs_tmp(rootfs: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let root = std::path::Path::new(rootfs);
    let tmp_dir = root.join("tmp");
    if lstat_in_rootfs(root, "tmp").is_none() && std::fs::create_dir(&tmp_dir).is_ok() {
        let _ = std::fs::set_permissions(&tmp_dir, std::fs::Permissions::from_mode(0o1777));
    }
    lstat_in_rootfs(root, "tmp").is_some_and(|m| m.is_dir())
}

fn lstat_in_rootfs(rootfs: &std::path::Path, relative: &str) -> Option<std::fs::Metadata> {
    let mut path = rootfs.to_path_buf();
    let mut metadata: Option<std::fs::Metadata> = None;
    for part in std::path::Path::new(relative).components() {
        if metadata.as_ref().is_some_and(|m| !m.is_dir()) {
            return None;
        }
        path.push(part);
        metadata = Some(std::fs::symlink_metadata(&path).ok()?);
    }
    metadata
}

fn rootfs_bind(rootfs: &str, source: &str, guest: &str, directory: bool) -> Option<String> {
    let path = format!("{}/{}", rootfs, source);
    let fits = lstat_in_rootfs(std::path::Path::new(rootfs), source).is_some_and(|m| {
        if directory {
            m.is_dir()
        } else {
            m.is_file()
        }
    });
    if fits {
        return Some(format!("--bind={}:{}", path, guest));
    }
    let kind = if directory {
        "a directory"
    } else {
        "a regular file"
    };
    msg_warning(&format!(
        "not binding {} at {}: it is not {}",
        path, guest, kind
    ));
    None
}

pub fn build_proot_runtime_env() -> Vec<(&'static str, String)> {
    let cache_dir = std::env::var("PROOT_TMP_DIR")
        .or_else(|_| std::env::var("TMPDIR"))
        .unwrap_or_else(|_| format!("{}/tmp", get_prefix()));

    vec![
        ("PROOT_NO_SECCOMP", "1".to_string()),
        (
            "PROOT_L2S_DIR",
            std::env::var("PROOT_L2S_DIR").unwrap_or_default(),
        ),
        ("PROOT_TMP_DIR", cache_dir.clone()),
        ("TMPDIR", cache_dir),
        ("PROOT_LOADER", get_native_loader()),
    ]
}

pub fn build_proot_child_env() -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> = vec![
        ("PATH".to_string(), get_default_path_env()),
        ("HOME".to_string(), "/root".to_string()),
        ("USER".to_string(), "root".to_string()),
        (
            "TERM".to_string(),
            std::env::var("TERM").unwrap_or_else(|_| "xterm-256color".to_string()),
        ),
        ("LANG".to_string(), "en_US.UTF-8".to_string()),
        ("TMPDIR".to_string(), "/tmp".to_string()),
    ];

    for var in &[
        "ANDROID_ART_ROOT",
        "ANDROID_DATA",
        "ANDROID_I18N_ROOT",
        "ANDROID_ROOT",
        "ANDROID_RUNTIME_ROOT",
        "ANDROID_TZDATA_ROOT",
        "BOOTCLASSPATH",
        "DEX2OATBOOTCLASSPATH",
        "EXTERNAL_STORAGE",
    ] {
        if let Ok(val) = std::env::var(var) {
            if !val.is_empty() {
                env.push((var.to_string(), val));
            }
        }
    }

    env
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn rewriting_over_a_symlink_loop_replaces_it() {
        use std::os::unix::fs::PermissionsExt;
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let tmp = std::env::temp_dir().join(format!("pr-cli-link-loop-{}", nanos));
        let rootfs = tmp.join("rootfs");
        fs::create_dir_all(rootfs.join("etc")).expect("create etc");
        std::os::unix::fs::symlink("motd", rootfs.join("etc/motd")).expect("symlink loop");

        write_rootfs_file(&rootfs, "etc/motd", "hello\n", None).expect("write motd");

        let meta = fs::symlink_metadata(rootfs.join("etc/motd")).expect("stat motd");
        assert!(meta.is_file());
        assert_eq!(meta.permissions().mode() & 0o7777, 0o644);
        assert_eq!(fs::read(rootfs.join("etc/motd")).unwrap(), b"hello\n");
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn rewriting_a_link_to_a_directory_uses_the_default_mode() {
        use std::os::unix::fs::PermissionsExt;
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let tmp = std::env::temp_dir().join(format!("pr-cli-link-to-dir-mode-{}", nanos));
        let rootfs = tmp.join("rootfs");
        fs::create_dir_all(rootfs.join("etc")).expect("create etc");
        fs::create_dir_all(rootfs.join("srv")).expect("create srv");
        fs::set_permissions(rootfs.join("srv"), fs::Permissions::from_mode(0o750)).expect("chmod");
        std::os::unix::fs::symlink("/srv", rootfs.join("etc/motd")).expect("symlink motd");

        write_rootfs_file(&rootfs, "etc/motd", "hello\n", None).expect("write motd");

        let meta = fs::symlink_metadata(rootfs.join("etc/motd")).expect("stat motd");
        assert!(meta.is_file());
        assert_eq!(meta.permissions().mode() & 0o7777, 0o644);
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn rewriting_a_hard_linked_shadow_keeps_its_mode() {
        use std::os::unix::fs::PermissionsExt;
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let tmp = std::env::temp_dir().join(format!("pr-cli-l2s-shadow-mode-{}", nanos));
        let rootfs = tmp.join("rootfs");
        fs::create_dir_all(rootfs.join("etc")).expect("create etc");
        let shadow = rootfs.join("etc/shadow");
        fs::write(&shadow, "root:*:19000:0:99999:7:::\n").expect("seed shadow");
        fs::set_permissions(&shadow, fs::Permissions::from_mode(0o640)).expect("chmod");
        crate::oci::link_inside_root(
            &rootfs,
            Path::new("etc/shadow-"),
            Path::new("etc/shadow"),
            true,
        )
        .expect("link shadow-");
        assert!(fs::symlink_metadata(&shadow)
            .expect("stat shadow")
            .file_type()
            .is_symlink());

        write_rootfs_file(&rootfs, "etc/shadow", "root:*:19000::::::\n", None)
            .expect("write shadow");

        let meta = fs::symlink_metadata(&shadow).expect("stat shadow");
        assert!(meta.is_file());
        assert_eq!(meta.permissions().mode() & 0o7777, 0o640);
        assert_eq!(
            fs::read_to_string(&shadow).expect("read shadow"),
            "root:*:19000::::::\n"
        );
        let _ = fs::remove_dir_all(&tmp);
    }

    fn nameservers(contents: &str) -> Vec<&str> {
        contents
            .lines()
            .filter_map(|l| l.strip_prefix("nameserver "))
            .collect()
    }

    #[test]
    fn resolv_conf_puts_network_dns_first_then_public_fallback() {
        let contents = resolv_conf_contents(&["192.168.1.1".to_string()]);
        assert!(contents.starts_with(RESOLV_CONF_MARKER));
        assert_eq!(
            nameservers(&contents),
            ["192.168.1.1", "8.8.8.8", "8.8.4.4"]
        );
    }

    #[test]
    fn resolv_conf_skips_invalid_duplicate_and_scoped_servers_and_caps_at_three() {
        let network = [
            "2400:9800:2:2::245",
            "not-an-ip",
            "fe80::1%wlan0",
            "2400:9800:2:2::245",
            "2400:9800:2:2::246",
            "10.0.0.1",
        ]
        .map(String::from);
        let contents = resolv_conf_contents(&network);
        assert_eq!(
            nameservers(&contents),
            ["2400:9800:2:2::245", "2400:9800:2:2::246", "8.8.8.8"]
        );
    }

    #[test]
    fn resolv_conf_without_network_dns_uses_public_servers() {
        assert_eq!(
            nameservers(&resolv_conf_contents(&[])),
            ["8.8.8.8", "8.8.4.4"]
        );
    }

    #[test]
    fn unreadable_user_resolv_conf_is_left_alone() {
        // temp_dir() reads TMPDIR, which other tests change under this lock.
        let _guard = env_lock().lock().expect("lock env");
        let dir = std::env::temp_dir().join(format!("pr-cli-resolv-read-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create dir");
        let path = dir.join("resolv.conf");
        assert!(resolv_conf_is_managed(
            read_existing_resolv_conf(path.to_str().unwrap()).as_deref()
        ));
        fs::write(&path, b"# caf\xe9\nnameserver 9.9.9.9\n").expect("write latin-1");
        assert!(!resolv_conf_is_managed(
            read_existing_resolv_conf(path.to_str().unwrap()).as_deref()
        ));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn login_refreshes_only_pr_managed_resolv_conf() {
        assert!(resolv_conf_is_managed(None));
        assert!(resolv_conf_is_managed(Some(&resolv_conf_contents(&[]))));
        assert!(resolv_conf_is_managed(Some(
            "nameserver 8.8.8.8\nnameserver 8.8.4.4\n"
        )));
        assert!(resolv_conf_is_managed(Some(
            "nameserver 8.8.8.8\nnameserver 1.1.1.1\n"
        )));
        assert!(!resolv_conf_is_managed(Some("nameserver 9.9.9.9\n")));
    }

    #[test]
    fn app_dir_alias_maps_data_data_to_user_0() {
        assert_eq!(
            app_dir_alias(Path::new("/data/data/id.or.oo.pr")),
            Some(PathBuf::from("/data/user/0/id.or.oo.pr"))
        );
    }

    #[test]
    fn app_dir_alias_maps_user_0_to_data_data() {
        assert_eq!(
            app_dir_alias(Path::new("/data/user/0/id.or.oo.pr")),
            Some(PathBuf::from("/data/data/id.or.oo.pr"))
        );
    }

    #[test]
    fn app_dir_alias_is_none_for_secondary_users_and_other_paths() {
        assert_eq!(app_dir_alias(Path::new("/data/user/10/id.or.oo.pr")), None);
        assert_eq!(app_dir_alias(Path::new("/tmp/pr-test/app")), None);
    }

    fn env_lock() -> &'static std::sync::Mutex<()> {
        super::global_test_env_lock()
    }

    fn restore_var(name: &str, saved: Option<std::ffi::OsString>) {
        match saved {
            Some(value) => std::env::set_var(name, value),
            None => std::env::remove_var(name),
        }
    }

    fn unique_temp_dir(prefix: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time ok")
            .as_nanos();
        std::env::temp_dir().join(format!("{}-{}-{}", prefix, std::process::id(), nanos))
    }

    #[test]
    fn oci_container_paths_follow_expected_layout() {
        let prefix = "/data/data/id.or.oo.pr/files/usr";
        let name = "debian";

        assert_eq!(
            get_oci_containers_dir_for_prefix(prefix),
            "/data/data/id.or.oo.pr/files/usr/var/lib/pr/containers"
        );
        assert_eq!(
            get_oci_container_dir_for_prefix(prefix, name),
            "/data/data/id.or.oo.pr/files/usr/var/lib/pr/containers/debian"
        );
        assert_eq!(
            get_oci_container_rootfs_dir_for_prefix(prefix, name),
            "/data/data/id.or.oo.pr/files/usr/var/lib/pr/containers/debian/rootfs"
        );
        assert_eq!(
            get_oci_container_manifest_path_for_prefix(prefix, name),
            "/data/data/id.or.oo.pr/files/usr/var/lib/pr/containers/debian/manifest.json"
        );
    }

    #[test]
    fn resolve_installed_rootfs_prefers_legacy_when_both_exist() {
        let _guard = env_lock().lock().expect("lock env");
        let base = unique_temp_dir("pr-cli-shared-rootfs");
        let prefix = base.join("usr");
        let legacy = prefix.join("var/lib/pr/installed-rootfs/debian");
        let oci_rootfs = prefix.join("var/lib/pr/containers/debian/rootfs");
        fs::create_dir_all(&legacy).expect("create legacy rootfs");
        fs::create_dir_all(&oci_rootfs).expect("create oci rootfs");

        std::env::set_var("APP_PREFIX", prefix.to_string_lossy().to_string());
        let resolved = resolve_installed_rootfs("debian").expect("resolve installed rootfs");
        assert_eq!(resolved.1, InstalledSourceType::Legacy);
        assert_eq!(resolved.0, legacy.to_string_lossy());

        std::env::remove_var("APP_PREFIX");
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn build_proot_runtime_env_prefers_tmpdir_when_set() {
        let _guard = env_lock().lock().expect("lock env");
        let saved_tmpdir = std::env::var_os("TMPDIR");
        let tmpdir = std::env::temp_dir().to_string_lossy().to_string();
        std::env::set_var("TMPDIR", &tmpdir);
        std::env::set_var("PROOT_L2S_DIR", "/tmp/custom-l2s");

        let env = build_proot_runtime_env();
        let map: std::collections::BTreeMap<&str, String> = env.into_iter().collect();
        assert_eq!(
            map.get("PROOT_TMP_DIR").map(String::as_str),
            Some(tmpdir.as_str())
        );
        assert_eq!(map.get("TMPDIR").map(String::as_str), Some(tmpdir.as_str()));
        assert_eq!(
            map.get("PROOT_L2S_DIR").map(String::as_str),
            Some("/tmp/custom-l2s")
        );

        restore_var("TMPDIR", saved_tmpdir);
        std::env::remove_var("PROOT_L2S_DIR");
    }

    #[test]
    fn build_proot_child_env_includes_non_empty_android_vars() {
        let _guard = env_lock().lock().expect("lock env");
        std::env::set_var("ANDROID_ROOT", "/system");
        std::env::set_var("EXTERNAL_STORAGE", "/sdcard");

        let env = build_proot_child_env();
        let map: std::collections::BTreeMap<String, String> = env.into_iter().collect();
        assert_eq!(map.get("ANDROID_ROOT").map(String::as_str), Some("/system"));
        assert_eq!(
            map.get("EXTERNAL_STORAGE").map(String::as_str),
            Some("/sdcard")
        );
        assert_eq!(map.get("LANG").map(String::as_str), Some("en_US.UTF-8"));

        std::env::remove_var("ANDROID_ROOT");
        std::env::remove_var("EXTERNAL_STORAGE");
    }

    #[test]
    fn build_proot_args_includes_custom_bind_and_rootfs_flags() {
        let _guard = env_lock().lock().expect("lock env");
        let base = unique_temp_dir("pr-cli-shared-proot-args");
        let rootfs = base.join("rootfs");
        fs::create_dir_all(rootfs.join(".l2s")).expect("create .l2s");

        let args = build_proot_args(
            rootfs.to_str().expect("rootfs path"),
            true,
            false,
            &[String::from("/host:/guest")],
        );

        assert!(args.contains(&String::from("--bind=/host:/guest")));
        assert!(args.contains(&format!("--rootfs={}", rootfs.to_string_lossy())));
        assert!(args.contains(&String::from("--change-id=0:0")));
        assert!(args.contains(&String::from("--link2symlink")));
        assert!(args.iter().any(|a| a.starts_with("--kernel-release=")));

        let _ = fs::remove_dir_all(base);
        std::env::remove_var("PROOT_L2S_DIR");
    }

    #[test]
    fn proot_args_drop_a_stale_store_setting() {
        let _guard = env_lock().lock().expect("lock env");
        let saved_l2s = std::env::var_os("PROOT_L2S_DIR");
        let base = unique_temp_dir("pr-cli-shared-proot-stale-l2s");
        let linked = base.join("linked");
        let missing = base.join("missing");
        let outside = base.join("outside");
        fs::create_dir_all(&linked).expect("create linked rootfs");
        fs::create_dir_all(&missing).expect("create missing rootfs");
        fs::create_dir_all(&outside).expect("create outside");
        std::os::unix::fs::symlink(&outside, linked.join(".l2s")).expect("symlink .l2s");

        std::env::set_var("PROOT_L2S_DIR", "/stale");
        build_proot_args(linked.to_str().expect("path"), true, false, &[]);
        let after_symlink = std::env::var_os("PROOT_L2S_DIR");
        std::env::set_var("PROOT_L2S_DIR", "/stale");
        build_proot_args(missing.to_str().expect("path"), true, false, &[]);
        let after_missing = std::env::var_os("PROOT_L2S_DIR");
        restore_var("PROOT_L2S_DIR", saved_l2s);

        assert_eq!(after_symlink, None);
        assert_eq!(after_missing, None);
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn proot_args_bind_real_sources() {
        use std::os::unix::fs::PermissionsExt;
        let _guard = env_lock().lock().expect("lock env");
        let saved_l2s = std::env::var_os("PROOT_L2S_DIR");
        std::env::remove_var("PROOT_L2S_DIR");
        let base = unique_temp_dir("pr-cli-shared-proot-real");
        let real = base.join("real");
        let fresh = base.join("fresh");
        fs::create_dir_all(real.join("tmp")).expect("create tmp");
        fs::create_dir_all(real.join(".l2s")).expect("create .l2s");
        fs::create_dir_all(real.join("proc")).expect("create proc");
        fs::create_dir_all(real.join("sys/.empty")).expect("create sys/.empty");
        fs::write(real.join("proc/.stat"), "cpu 0\n").expect("write proc/.stat");
        fs::create_dir_all(&fresh).expect("create fresh rootfs");
        let real_str = real.to_str().expect("path");
        let fresh_str = fresh.to_str().expect("path");

        let real_args = build_proot_args(real_str, true, false, &[]);
        let l2s = std::env::var_os("PROOT_L2S_DIR");
        std::env::remove_var("PROOT_L2S_DIR");
        let fresh_args = build_proot_args(fresh_str, true, false, &[]);
        restore_var("PROOT_L2S_DIR", saved_l2s);

        assert!(
            real_args.contains(&format!("--bind={}/tmp:/dev/shm", real_str)),
            "{:?}",
            real_args
        );
        assert_eq!(l2s, Some(format!("{}/.l2s", real_str).into()));
        assert!(
            fresh_args.contains(&format!("--bind={}/tmp:/dev/shm", fresh_str)),
            "{:?}",
            fresh_args
        );
        let tmp_meta = fs::symlink_metadata(fresh.join("tmp")).expect("stat fresh tmp");
        assert!(tmp_meta.is_dir());
        assert_eq!(tmp_meta.permissions().mode() & 0o7777, 0o1777);
        assert_eq!(
            rootfs_bind(real_str, "proc/.stat", "/proc/stat", false),
            Some(format!("--bind={}/proc/.stat:/proc/stat", real_str))
        );
        assert_eq!(
            rootfs_bind(real_str, "sys/.empty", "/sys/fs/selinux", true),
            Some(format!("--bind={}/sys/.empty:/sys/fs/selinux", real_str))
        );
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn proot_args_do_not_bind_the_app_cache_at_tmp() {
        let _guard = env_lock().lock().expect("lock env");
        let saved = std::env::var_os("PROOT_TMP_DIR");
        let base = unique_temp_dir("pr-cli-shared-proot-no-cache-bind");
        let cache = base.join("cache");
        let rootfs = base.join("rootfs");
        fs::create_dir_all(&cache).expect("create cache");
        fs::create_dir_all(&rootfs).expect("create rootfs");
        std::env::set_var("PROOT_TMP_DIR", &cache);

        let args = build_proot_args(rootfs.to_str().expect("path"), true, false, &[]);
        restore_var("PROOT_TMP_DIR", saved);

        let cache_str = cache.to_str().expect("path");
        assert!(!args.iter().any(|a| a.contains(cache_str)), "{:?}", args);
        assert!(!args.iter().any(|a| a.ends_with(":/tmp")), "{:?}", args);
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn the_rootfs_tmp_is_created_sticky_when_missing() {
        use std::os::unix::fs::PermissionsExt;
        let _guard = env_lock().lock().expect("lock env");
        let base = unique_temp_dir("pr-cli-shared-proot-tmp-sticky");
        let rootfs = base.join("rootfs");
        fs::create_dir_all(&rootfs).expect("create rootfs");

        build_proot_args(rootfs.to_str().expect("path"), true, false, &[]);

        let meta = fs::symlink_metadata(rootfs.join("tmp")).expect("stat tmp");
        assert!(meta.is_dir());
        assert_eq!(meta.permissions().mode() & 0o7777, 0o1777);
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn a_symlinked_rootfs_tmp_is_not_used() {
        let _guard = env_lock().lock().expect("lock env");
        let base = unique_temp_dir("pr-cli-shared-proot-tmp-symlink");
        let rootfs = base.join("rootfs");
        let outside = base.join("outside");
        fs::create_dir_all(&rootfs).expect("create rootfs");
        fs::create_dir_all(&outside).expect("create outside");
        std::os::unix::fs::symlink(&outside, rootfs.join("tmp")).expect("symlink tmp");
        let rootfs_str = rootfs.to_str().expect("path");

        let args = build_proot_args(rootfs_str, true, false, &[]);

        assert!(
            !args
                .iter()
                .any(|a| a.contains(&format!("{}/tmp", rootfs_str))),
            "{:?}",
            args
        );
        assert!(!args.iter().any(|a| a.ends_with(":/tmp")), "{:?}", args);
        assert!(fs::symlink_metadata(rootfs.join("tmp"))
            .expect("stat tmp")
            .file_type()
            .is_symlink());
        assert_eq!(fs::read_dir(&outside).expect("read outside").count(), 0);
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn proot_args_skip_bind_sources_that_are_symlinks() {
        let _guard = env_lock().lock().expect("lock env");
        let saved_l2s = std::env::var_os("PROOT_L2S_DIR");
        std::env::remove_var("PROOT_L2S_DIR");
        let base = unique_temp_dir("pr-cli-shared-proot-symlinks");
        let rootfs = base.join("rootfs");
        let outside = base.join("outside");
        fs::create_dir_all(rootfs.join("proc")).expect("create proc");
        fs::create_dir_all(rootfs.join("sys")).expect("create sys");
        fs::create_dir_all(&outside).expect("create outside");
        fs::write(outside.join("stat"), "outside").expect("write outside stat");
        std::os::unix::fs::symlink(&outside, rootfs.join("tmp")).expect("symlink tmp");
        std::os::unix::fs::symlink(&outside, rootfs.join(".l2s")).expect("symlink .l2s");
        std::os::unix::fs::symlink(outside.join("stat"), rootfs.join("proc/.stat"))
            .expect("symlink proc/.stat");
        std::os::unix::fs::symlink(&outside, rootfs.join("sys/.empty"))
            .expect("symlink sys/.empty");
        let rootfs_str = rootfs.to_str().expect("rootfs path");

        let args = build_proot_args(rootfs_str, true, false, &[]);
        let l2s = std::env::var_os("PROOT_L2S_DIR");
        restore_var("PROOT_L2S_DIR", saved_l2s);

        assert!(
            !args.contains(&format!("--bind={}/tmp:/dev/shm", rootfs_str)),
            "{:?}",
            args
        );
        assert!(!args.iter().any(|a| a.contains("proc/.stat")), "{:?}", args);
        assert_eq!(l2s, None);
        assert_eq!(
            rootfs_bind(rootfs_str, "proc/.stat", "/proc/stat", false),
            None
        );
        assert_eq!(
            rootfs_bind(rootfs_str, "sys/.empty", "/sys/fs/selinux", true),
            None
        );
        assert_eq!(fs::read_dir(&outside).expect("read outside").count(), 1);
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn a_shallow_app_prefix_skips_the_app_binds_instead_of_panicking() {
        let _guard = env_lock().lock().expect("lock env");
        std::env::set_var("APP_PREFIX", "/usr");
        let args =
            std::panic::catch_unwind(|| build_proot_args("/nonexistent-rootfs", false, false, &[]));
        std::env::remove_var("APP_PREFIX");
        std::env::remove_var("PROOT_L2S_DIR");
        let args = args.expect("build_proot_args panicked");
        assert!(!args.iter().any(|a| a.ends_with("/cache")), "{:?}", args);
    }

    #[test]
    fn the_prefix_is_canonical_when_app_prefix_goes_through_a_symlink() {
        let _guard = env_lock().lock().expect("lock env");
        let base = unique_temp_dir("pr-cli-canonical-prefix");
        let real = base.join("data/data/pkg");
        fs::create_dir_all(real.join("files/usr")).expect("create prefix");
        fs::create_dir_all(base.join("data/user")).expect("create user dir");
        std::os::unix::fs::symlink(base.join("data/data"), base.join("data/user/0"))
            .expect("symlink");

        std::env::set_var(
            "APP_PREFIX",
            base.join("data/user/0/pkg/files/usr")
                .to_string_lossy()
                .to_string(),
        );
        let prefix = get_prefix();
        let rootfs = get_oci_container_rootfs_dir("busybox");
        std::env::remove_var("APP_PREFIX");

        let canonical = fs::canonicalize(real.join("files/usr")).expect("canonicalize");
        assert_eq!(prefix, canonical.to_string_lossy());
        assert_eq!(
            rootfs,
            canonical
                .join("var/lib/pr/containers/busybox/rootfs")
                .to_string_lossy()
        );
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn a_prefix_that_does_not_exist_is_kept_as_given() {
        let _guard = env_lock().lock().expect("lock env");
        std::env::set_var("APP_PREFIX", "/nonexistent-pr-cli-prefix/files/usr");
        let prefix = get_prefix();
        std::env::remove_var("APP_PREFIX");
        assert_eq!(prefix, "/nonexistent-pr-cli-prefix/files/usr");
    }

    #[test]
    fn prefix_helpers_follow_app_prefix() {
        let _guard = env_lock().lock().expect("lock env");
        let base = unique_temp_dir("pr-cli-shared-prefix");
        let prefix = base.join("usr");
        fs::create_dir_all(&prefix).expect("create prefix");
        std::env::set_var("APP_PREFIX", prefix.to_string_lossy().to_string());

        let prefix_str = prefix.to_string_lossy().to_string();
        assert_eq!(get_prefix(), prefix_str);
        assert_eq!(get_bin_dir(), format!("{}/bin", prefix_str));
        assert_eq!(get_plugins_dir(), format!("{}/etc/pr", prefix_str));
        assert_eq!(
            get_installed_rootfs_dir(),
            format!("{}/var/lib/pr/installed-rootfs", prefix_str)
        );
        assert_eq!(
            get_download_cache_dir(),
            format!("{}/var/lib/pr/dlcache", prefix_str)
        );
        assert_eq!(get_default_path_env(), DEFAULT_PATH_ENV_SUFFIX);
        assert_eq!(
            get_oci_containers_dir(),
            format!("{}/var/lib/pr/containers", prefix_str)
        );
        assert_eq!(
            get_oci_container_dir("debian"),
            format!("{}/var/lib/pr/containers/debian", prefix_str)
        );
        assert_eq!(
            get_oci_container_rootfs_dir("debian"),
            format!("{}/var/lib/pr/containers/debian/rootfs", prefix_str)
        );
        assert_eq!(
            get_oci_container_manifest_path("debian"),
            format!("{}/var/lib/pr/containers/debian/manifest.json", prefix_str)
        );

        std::env::remove_var("APP_PREFIX");
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn native_binary_paths_are_based_on_native_lib_dir() {
        let native_lib_dir = get_native_lib_dir();
        assert_eq!(
            get_native_proot(),
            format!("{}/libproot.so", native_lib_dir)
        );
        assert_eq!(
            get_native_loader(),
            format!("{}/libproot-loader.so", native_lib_dir)
        );
    }

    #[test]
    fn resolve_installed_rootfs_prefers_oci_when_legacy_missing() {
        let _guard = env_lock().lock().expect("lock env");
        let base = unique_temp_dir("pr-cli-shared-rootfs-oci");
        let prefix = base.join("usr");
        let oci_rootfs = prefix.join("var/lib/pr/containers/debian/rootfs");
        fs::create_dir_all(&oci_rootfs).expect("create oci rootfs");

        std::env::set_var("APP_PREFIX", prefix.to_string_lossy().to_string());
        let resolved = resolve_installed_rootfs("debian").expect("resolve installed rootfs");
        assert_eq!(resolved.1, InstalledSourceType::Oci);
        assert_eq!(resolved.0, oci_rootfs.to_string_lossy());

        std::env::remove_var("APP_PREFIX");
        let _ = fs::remove_dir_all(base);
    }

    fn id_output(args: &[&str]) -> String {
        let out = std::process::Command::new("id")
            .args(args)
            .output()
            .expect("run id");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    #[test]
    fn current_identity_matches_the_id_command() {
        let identity = current_identity();
        assert_eq!(identity.user, id_output(&["-un"]));
        let mut ids: Vec<u32> = identity.groups.iter().map(|(_, gid)| *gid).collect();
        let mut expected: Vec<u32> = id_output(&["-G"])
            .split_whitespace()
            .map(|g| g.parse().unwrap())
            .collect();
        ids.sort();
        ids.dedup();
        expected.sort();
        expected.dedup();
        assert_eq!(ids, expected);
        let mut names: Vec<String> = identity.groups.iter().map(|(n, _)| n.clone()).collect();
        let mut expected_names: Vec<String> = id_output(&["-Gn"])
            .split_whitespace()
            .map(str::to_string)
            .collect();
        names.sort();
        names.dedup();
        expected_names.sort();
        expected_names.dedup();
        assert_eq!(names, expected_names);
        assert_eq!(identity.groups[0].1, unsafe { libc::getgid() });
    }

    #[test]
    fn resolve_installed_rootfs_refuses_names_that_are_paths() {
        let _guard = env_lock().lock().expect("lock env");
        let base = unique_temp_dir("pr-cli-shared-rootfs-path-name");
        let prefix = base.join("usr");
        fs::create_dir_all(prefix.join("var/lib/pr/installed-rootfs")).expect("create legacy");
        fs::create_dir_all(prefix.join("var/lib/pr/containers/debian/rootfs"))
            .expect("create oci rootfs");

        std::env::set_var("APP_PREFIX", prefix.to_string_lossy().to_string());
        for name in ["../containers", "debian/../debian", "..", ".", "", "a b"] {
            assert!(resolve_installed_rootfs(name).is_none(), "{:?}", name);
        }
        assert!(resolve_installed_rootfs("debian").is_some());

        std::env::remove_var("APP_PREFIX");
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn a_container_with_an_install_marker_is_pending_not_installed() {
        use crate::install_marker::{InstallMarker, PendingInstall};
        let _guard = env_lock().lock().expect("lock env");
        let base = unique_temp_dir("pr-cli-shared-pending");
        let prefix = base.join("usr");
        let legacy = prefix.join("var/lib/pr/installed-rootfs");
        let containers = prefix.join("var/lib/pr/containers");
        fs::create_dir_all(legacy.join("deb/etc")).expect("create legacy rootfs");
        fs::create_dir_all(containers.join("box/rootfs")).expect("create oci rootfs");
        drop(InstallMarker::claim(&legacy, "deb").expect("mark legacy"));
        let running = InstallMarker::claim(&containers, "box").expect("mark oci");
        drop(InstallMarker::claim(&containers, "early").expect("mark early"));

        std::env::set_var("APP_PREFIX", prefix.to_string_lossy().to_string());
        assert!(resolve_installed_rootfs("deb").is_none());
        assert!(resolve_installed_rootfs("box").is_none());
        assert_eq!(
            pending_container("deb"),
            Some((
                legacy.join("deb").to_string_lossy().to_string(),
                InstalledSourceType::Legacy,
                PendingInstall::Interrupted
            ))
        );
        assert_eq!(
            pending_container("box"),
            Some((
                containers.join("box").to_string_lossy().to_string(),
                InstalledSourceType::Oci,
                PendingInstall::InProgress
            ))
        );
        assert_eq!(
            pending_container("early").map(|p| p.2),
            Some(PendingInstall::Interrupted)
        );
        assert_eq!(pending_container("../containers/box"), None);
        assert_eq!(pending_container("missing"), None);

        drop(running);
        std::env::remove_var("APP_PREFIX");
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn resolve_installed_rootfs_returns_none_when_missing() {
        let _guard = env_lock().lock().expect("lock env");
        let base = unique_temp_dir("pr-cli-shared-rootfs-none");
        let prefix = base.join("usr");
        fs::create_dir_all(&prefix).expect("create prefix");

        std::env::set_var("APP_PREFIX", prefix.to_string_lossy().to_string());
        assert!(resolve_installed_rootfs("debian").is_none());

        std::env::remove_var("APP_PREFIX");
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn read_helpers_report_expected_access() {
        use std::os::unix::fs::PermissionsExt;

        let base = unique_temp_dir("pr-cli-shared-read-access");
        let dir = base.join("readable-dir");
        let restricted_dir = base.join("restricted-dir");
        let file = base.join("readable.txt");
        fs::create_dir_all(&dir).expect("create dir");
        fs::create_dir_all(&restricted_dir).expect("create restricted dir");
        fs::write(&file, "hello").expect("write file");
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).expect("chmod dir");
        fs::set_permissions(&restricted_dir, fs::Permissions::from_mode(0o700))
            .expect("chmod restricted dir");

        assert!(can_read_dir(dir.to_str().expect("dir path")));
        assert!(!can_read_dir(
            restricted_dir.to_str().expect("restricted dir path")
        ));
        assert!(can_list_dir(dir.to_str().expect("dir path")));
        assert!(can_read_file(file.to_str().expect("file path")));
        assert!(!can_list_dir(
            base.join("missing").to_str().expect("missing path")
        ));
        assert!(!can_read_file(
            base.join("missing.txt")
                .to_str()
                .expect("missing file path")
        ));

        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn build_proot_args_non_isolated_includes_prefix_and_mounts() {
        let _guard = env_lock().lock().expect("lock env");
        let base = unique_temp_dir("pr-cli-shared-proot-args-nonisolated");
        let prefix = base.join("usr");
        let rootfs = base.join("rootfs");
        fs::create_dir_all(&prefix).expect("create prefix");
        fs::create_dir_all(rootfs.join("tmp")).expect("create rootfs tmp");
        std::env::set_var("APP_PREFIX", prefix.to_string_lossy().to_string());
        let saved_tmpdir = std::env::var_os("TMPDIR");
        let tmpdir = std::env::temp_dir().to_string_lossy().to_string();
        std::env::set_var("TMPDIR", &tmpdir);

        let args = build_proot_args(rootfs.to_str().expect("rootfs path"), false, true, &[]);
        let prefix_str = prefix.to_string_lossy().to_string();

        assert!(args.contains(&format!("--bind={}", prefix_str)));
        assert!(args.contains(&String::from("--bind=/dev")));
        assert!(args.contains(&String::from("--bind=/proc")));
        assert!(args.contains(&String::from("--bind=/sys")));
        assert!(args.contains(&String::from("--bind=/proc/self/fd:/dev/fd")));
        assert!(args.contains(&String::from("--bind=/dev/urandom:/dev/random")));
        assert!(!args.contains(&String::from("--link2symlink")));

        std::env::remove_var("APP_PREFIX");
        restore_var("TMPDIR", saved_tmpdir);
        let _ = fs::remove_dir_all(base);
    }
}
