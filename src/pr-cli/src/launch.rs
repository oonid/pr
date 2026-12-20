use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::guest_path::{self, ProgramError, ResolveError, Resolved};

const SCHEMA: u32 = 1;
const MAX_CONFIG_BYTES: u64 = 1024 * 1024;
const MAX_ENV_BYTES: usize = 128 * 1024;
const MAX_ARGV_BYTES: usize = 128 * 1024;
const DEFAULT_PATH: &str = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, clap::ValueEnum)]
#[serde(rename_all = "kebab-case")]
pub enum BindKind {
    DevBasic,
    Dev,
    Proc,
    Shm,
    Sys,
}

#[derive(Debug, Clone, Default)]
pub struct LaunchOptions {
    pub alias: String,
    pub entrypoint: Option<String>,
    pub env: Vec<String>,
    pub unset_env: Vec<String>,
    pub cwd: Option<String>,
    pub binds: Vec<BindKind>,
    pub sysvipc: bool,
    pub user_root: bool,
    pub args: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchError {
    pub code: &'static str,
    pub message: String,
    pub exit: i32,
}

impl LaunchError {
    fn new(code: &'static str, exit: i32, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            exit,
        }
    }

    fn launch(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(code, 125, message)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct ContainerConfig {
    pub entrypoint: Option<Vec<String>>,
    pub cmd: Option<Vec<String>>,
    pub env: Option<Vec<String>>,
    pub working_dir: Option<String>,
    pub user: Option<String>,
    pub stop_signal: Option<String>,
    pub exposed_ports: Option<BTreeMap<String, serde_json::Value>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UserPlan {
    pub mode: &'static str,
    pub replaced: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LaunchPlan {
    pub alias: String,
    pub rootfs: String,
    pub program: String,
    pub argv: Vec<String>,
    pub cwd: String,
    pub env: Vec<String>,
    pub user: UserPlan,
    pub binds: Vec<BindKind>,
    pub sysvipc: bool,
    pub stop_signal: Option<String>,
    pub exposed_ports: Vec<String>,
    pub proot_args: Vec<String>,
}

pub struct PlanContext<'a> {
    pub rootfs: &'a Path,
    pub config: Option<&'a [u8]>,
    pub term: Option<String>,
    pub machine: u16,
    pub kernel_release: &'a str,
}

#[derive(Deserialize)]
struct ConfigFile {
    #[serde(default)]
    config: Option<ContainerConfig>,
}

pub fn parse_config(bytes: &[u8]) -> Result<ContainerConfig, LaunchError> {
    let file: ConfigFile = serde_json::from_slice(bytes).map_err(|error| {
        LaunchError::launch(
            "CONFIG_INVALID",
            format!("the kept image config cannot be read: {}", error),
        )
    })?;
    Ok(file.config.unwrap_or_default())
}

pub fn compose_argv(
    config: &ContainerConfig,
    entrypoint: Option<&str>,
    args: &[String],
) -> Result<Vec<String>, LaunchError> {
    let mut argv: Vec<String> = match entrypoint {
        Some("") => Vec::new(),
        Some(program) => vec![program.to_string()],
        None => config.entrypoint.clone().unwrap_or_default(),
    };
    if !args.is_empty() {
        argv.extend(args.iter().cloned());
    } else if entrypoint.is_none() {
        argv.extend(config.cmd.clone().unwrap_or_default());
    }
    if argv.first().is_none_or(|program| program.is_empty()) {
        return Err(LaunchError::launch(
            "NO_COMMAND",
            "no program to start: the image has no Entrypoint or Cmd, and none was given",
        ));
    }
    if argv.iter().any(|arg| arg.contains('\0')) {
        return Err(LaunchError::launch(
            "CONFIG_INVALID",
            "an argument contains a NUL byte",
        ));
    }
    if argv.iter().map(|arg| arg.len() + 1).sum::<usize>() > MAX_ARGV_BYTES {
        return Err(LaunchError::launch(
            "CONFIG_INVALID",
            format!("the arguments are longer than {} bytes", MAX_ARGV_BYTES),
        ));
    }
    Ok(argv)
}

fn is_reserved(key: &str) -> bool {
    key.starts_with("PROOT_")
        || key == "APP_PREFIX"
        || key == "APP_DNS_SERVERS"
        || (key.starts_with("LD_") && key != "LD_LIBRARY_PATH")
}

fn check_key(key: &str) -> Result<(), LaunchError> {
    if key.is_empty() || key.contains('=') || key.contains('\0') {
        return Err(LaunchError::launch(
            "ENV_INVALID",
            format!("'{}' is not a valid variable name", key.escape_debug()),
        ));
    }
    Ok(())
}

fn reserved(key: &str) -> LaunchError {
    LaunchError::launch(
        "ENV_RESERVED",
        format!(
            "{} is set by the launcher and cannot be set or removed",
            key
        ),
    )
}

fn entry(text: &str, from_image: bool) -> Result<(String, String), LaunchError> {
    let Some((key, value)) = text.split_once('=') else {
        return Err(if from_image {
            LaunchError::launch(
                "CONFIG_INVALID",
                format!("image Env entry '{}' has no '='", text.escape_debug()),
            )
        } else {
            LaunchError::launch(
                "ENV_INVALID",
                format!("--env '{}' needs KEY=VALUE", text.escape_debug()),
            )
        });
    };
    check_key(key)?;
    if value.contains('\0') {
        return Err(LaunchError::launch(
            "ENV_INVALID",
            format!("the value of {} contains a NUL byte", key),
        ));
    }
    if is_reserved(key) {
        return Err(reserved(key));
    }
    Ok((key.to_string(), value.to_string()))
}

fn set(env: &mut Vec<(String, String)>, key: String, value: String) {
    match env.iter_mut().find(|(existing, _)| *existing == key) {
        Some(slot) => slot.1 = value,
        None => env.push((key, value)),
    }
}

pub fn build_env(
    defaults: &[(&str, String)],
    image: &[String],
    overrides: &[String],
    unset: &[String],
    cwd: &str,
) -> Result<Vec<(String, String)>, LaunchError> {
    let mut env: Vec<(String, String)> = Vec::new();
    for (key, value) in defaults {
        set(&mut env, key.to_string(), value.clone());
    }
    for text in image {
        let (key, value) = entry(text, true)?;
        set(&mut env, key, value);
    }
    for text in overrides {
        let (key, value) = entry(text, false)?;
        if key == "PWD" {
            return Err(reserved(&key));
        }
        set(&mut env, key, value);
    }
    for key in unset {
        check_key(key)?;
        if key == "PWD" || is_reserved(key) {
            return Err(reserved(key));
        }
        env.retain(|(existing, _)| existing != key);
    }
    set(&mut env, "PWD".to_string(), cwd.to_string());
    let size: usize = env
        .iter()
        .map(|(key, value)| key.len() + value.len() + 2)
        .sum();
    if size > MAX_ENV_BYTES {
        return Err(LaunchError::launch(
            "ENV_INVALID",
            format!("the environment is larger than {} bytes", MAX_ENV_BYTES),
        ));
    }
    Ok(env)
}

pub fn map_user(user: Option<&str>, user_root: bool) -> Result<UserPlan, LaunchError> {
    let user = user.map(str::trim).unwrap_or_default();
    let is_root = |part: &str| part == "0" || part == "root";
    let root = user.is_empty()
        || match user.split_once(':') {
            Some((uid, gid)) => is_root(uid) && is_root(gid),
            None => is_root(user),
        };
    if root {
        return Ok(UserPlan {
            mode: "fake_root",
            replaced: None,
        });
    }
    if user_root {
        return Ok(UserPlan {
            mode: "fake_root",
            replaced: Some(user.to_string()),
        });
    }
    Err(LaunchError::launch(
        "USER_UNSUPPORTED",
        format!(
            "the image runs as user '{}'; launch runs programs as fake root only (pass --user root to run it as root)",
            user
        ),
    ))
}

pub fn bind_rows(rootfs: &Path, kinds: &[BindKind]) -> (Vec<BindKind>, Vec<String>) {
    let mut kinds: Vec<BindKind> = kinds.to_vec();
    kinds.sort();
    kinds.dedup();
    if kinds.contains(&BindKind::Dev) {
        kinds.retain(|kind| *kind != BindKind::DevBasic);
    }
    let rows = kinds
        .iter()
        .flat_map(|kind| match kind {
            BindKind::DevBasic => vec![
                "/dev/null".to_string(),
                "/dev/zero".to_string(),
                "/dev/urandom".to_string(),
                "/dev/urandom:/dev/random".to_string(),
            ],
            BindKind::Dev => vec!["/dev".to_string()],
            BindKind::Proc => vec!["/proc".to_string(), "/proc/self/fd:/dev/fd".to_string()],
            BindKind::Shm => vec![format!("{}/tmp:/dev/shm", rootfs.display())],
            BindKind::Sys => vec!["/sys".to_string()],
        })
        .map(|row| format!("--bind={}", row))
        .collect();
    (kinds, rows)
}

fn absolute(path: &str) -> String {
    if path.starts_with('/') {
        path.to_string()
    } else {
        format!("/{}", path)
    }
}

fn resolve_cwd(rootfs: &Path, cwd: &str) -> Result<(), LaunchError> {
    match guest_path::resolve(rootfs, cwd) {
        Ok(found) if found.host.is_dir() => Ok(()),
        _ => Err(LaunchError::launch(
            "CWD_NOT_FOUND",
            format!(
                "the working directory {} is not a directory in the container",
                cwd
            ),
        )),
    }
}

fn resolve_error(error: ResolveError, path: &str, what: &str) -> LaunchError {
    match error {
        ResolveError::NotFound => LaunchError::new(
            "EXECUTABLE_NOT_FOUND",
            127,
            format!("{} {} is not in the container", what, path),
        ),
        ResolveError::Loop => LaunchError::new(
            "PATH_LOOP",
            127,
            format!("{} {} goes through too many symbolic links", what, path),
        ),
        ResolveError::LinkSpelling { target } => LaunchError::new(
            "LINK_SPELLING",
            127,
            format!(
                "{} {} is a hard link stored as {}, a path proot cannot start; reinstall the container",
                what, path, target
            ),
        ),
    }
}

fn is_executable_file(found: &Resolved) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(&found.host).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

fn find_program(
    rootfs: &Path,
    name: &str,
    path: &str,
    cwd: &str,
) -> Result<(String, Resolved), LaunchError> {
    if name.contains('/') {
        let guest = if name.starts_with('/') {
            name.to_string()
        } else {
            let mut relative = name;
            while let Some(rest) = relative.strip_prefix("./") {
                relative = rest;
            }
            format!("{}/{}", cwd.trim_end_matches('/'), relative)
        };
        let found = guest_path::resolve(rootfs, &guest)
            .map_err(|error| resolve_error(error, &guest, "the program"))?;
        return Ok((guest, found));
    }
    for dir in path.split(':').filter(|dir| dir.starts_with('/')) {
        let guest = format!("{}/{}", dir.trim_end_matches('/'), name);
        match guest_path::resolve(rootfs, &guest) {
            Ok(found) if is_executable_file(&found) => return Ok((guest, found)),
            Err(error @ ResolveError::LinkSpelling { .. }) => {
                return Err(resolve_error(error, &guest, "the program"))
            }
            _ => {}
        }
    }
    Err(LaunchError::new(
        "EXECUTABLE_NOT_FOUND",
        127,
        format!("{} is not found in the container's PATH ({})", name, path),
    ))
}

fn program_error(error: ProgramError) -> LaunchError {
    match error {
        ProgramError::NotExecutable(message) => LaunchError::new("NOT_EXECUTABLE", 126, message),
        ProgramError::WrongArchitecture(message) => {
            LaunchError::new("WRONG_ARCHITECTURE", 126, message)
        }
        ProgramError::InterpreterNotFound(path) => LaunchError::new(
            "INTERPRETER_NOT_FOUND",
            127,
            format!("the program's interpreter {} is not in the container", path),
        ),
        ProgramError::Interpreter(ResolveError::NotFound, path) => LaunchError::new(
            "INTERPRETER_NOT_FOUND",
            127,
            format!("the program's interpreter {} is not in the container", path),
        ),
        ProgramError::Interpreter(error, path) => resolve_error(error, &path, "the interpreter"),
    }
}

fn root_home(rootfs: &Path) -> String {
    guest_path::resolve(rootfs, "/etc/passwd")
        .ok()
        .and_then(|found| std::fs::read_to_string(found.host).ok())
        .and_then(|passwd| {
            passwd.lines().find_map(|line| {
                let fields: Vec<&str> = line.split(':').collect();
                (fields.len() >= 7 && fields[0] == "root" && !fields[5].is_empty())
                    .then(|| fields[5].to_string())
            })
        })
        .unwrap_or_else(|| "/".to_string())
}

pub fn build_plan(
    options: &LaunchOptions,
    context: &PlanContext<'_>,
) -> Result<LaunchPlan, LaunchError> {
    let explicit = options.entrypoint.is_some() || !options.args.is_empty();
    let config = match context.config {
        Some(bytes) => parse_config(bytes)?,
        None if explicit => ContainerConfig::default(),
        None => {
            return Err(LaunchError::launch(
                "IMAGE_CONFIG_UNAVAILABLE",
                "this container was installed before image configs were kept; give --entrypoint or arguments after --, or reinstall it",
            ))
        }
    };
    let argv = compose_argv(&config, options.entrypoint.as_deref(), &options.args)?;
    let user = map_user(config.user.as_deref(), options.user_root)?;
    let cwd = absolute(
        options
            .cwd
            .as_deref()
            .or(config.working_dir.as_deref())
            .filter(|cwd| !cwd.is_empty())
            .unwrap_or("/"),
    );
    let mut defaults = vec![
        ("PATH", DEFAULT_PATH.to_string()),
        ("HOME", root_home(context.rootfs)),
    ];
    if let Some(term) = &context.term {
        defaults.push(("TERM", term.clone()));
    }
    let env = build_env(
        &defaults,
        config.env.as_deref().unwrap_or_default(),
        &options.env,
        &options.unset_env,
        &cwd,
    )?;
    resolve_cwd(context.rootfs, &cwd)?;
    let path = env
        .iter()
        .find(|(key, _)| key == "PATH")
        .map(|(_, value)| value.as_str())
        .unwrap_or_default();
    let (program, found) = find_program(context.rootfs, &argv[0], path, &cwd)?;
    guest_path::check_program(context.rootfs, &found, context.machine).map_err(program_error)?;
    let (binds, rows) = bind_rows(context.rootfs, &options.binds);
    let rootfs = context.rootfs.to_string_lossy().into_owned();

    let mut proot_args = vec![
        format!("--rootfs={}", rootfs),
        format!("--cwd={}", cwd),
        "--change-id=0:0".to_string(),
        format!("--kernel-release={}", context.kernel_release),
        "--link2symlink".to_string(),
        "--kill-on-exit".to_string(),
        "-L".to_string(),
    ];
    proot_args.extend(rows);
    if options.sysvipc {
        proot_args.push("--sysvipc".to_string());
    }
    proot_args.push(program.clone());
    proot_args.extend(argv[1..].iter().cloned());

    Ok(LaunchPlan {
        alias: options.alias.clone(),
        rootfs,
        program,
        argv,
        cwd,
        env: env
            .into_iter()
            .map(|(key, value)| format!("{}={}", key, value))
            .collect(),
        user,
        binds,
        sysvipc: options.sysvipc,
        stop_signal: config.stop_signal,
        exposed_ports: config
            .exposed_ports
            .map(|ports| ports.into_keys().collect())
            .unwrap_or_default(),
        proot_args,
    })
}

pub fn prepare(options: &LaunchOptions) -> Result<LaunchPlan, LaunchError> {
    use crate::inspect_install::{inspect_alias, Source, State};
    use std::io::{IsTerminal, Read};

    let alias = options.alias.as_str();
    if !crate::shared::is_valid_container_name(alias) {
        return Err(LaunchError::launch(
            "INVALID_ALIAS",
            format!("'{}' is not a valid container name", alias.escape_debug()),
        ));
    }
    let inspection = inspect_alias(alias).map_err(|error| {
        LaunchError::launch(
            "INSTALL_INSPECTION_FAILED",
            format!("cannot inspect {}: {}", alias, error),
        )
    })?;
    match (inspection.state, inspection.source) {
        (State::Absent, _) => {
            return Err(LaunchError::launch(
                "CONTAINER_NOT_FOUND",
                format!("{} is not installed", alias),
            ))
        }
        (State::Busy | State::Interrupted, _) => {
            return Err(LaunchError::launch(
                "CONTAINER_NOT_READY",
                format!(
                    "{} is being installed or its install was interrupted",
                    alias
                ),
            ))
        }
        (State::Ready, Some(Source::Legacy)) => {
            return Err(LaunchError::launch(
                "NOT_AN_OCI_CONTAINER",
                format!(
                    "{} is a distribution install, not an OCI container; use login",
                    alias
                ),
            ))
        }
        (State::Ready, _) => {}
    }

    let rootfs = crate::shared::get_oci_container_rootfs_dir(alias);
    let config_path = crate::shared::get_oci_container_config_path(alias);
    let config = match std::fs::File::open(&config_path) {
        Ok(file) => {
            let mut bytes = Vec::new();
            file.take(MAX_CONFIG_BYTES + 1)
                .read_to_end(&mut bytes)
                .map_err(|error| {
                    LaunchError::launch(
                        "IMAGE_CONFIG_UNAVAILABLE",
                        format!("cannot read {}: {}", config_path, error),
                    )
                })?;
            if bytes.len() as u64 > MAX_CONFIG_BYTES {
                return Err(LaunchError::launch(
                    "CONFIG_INVALID",
                    format!("{} is larger than {} bytes", config_path, MAX_CONFIG_BYTES),
                ));
            }
            Some(bytes)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            return Err(LaunchError::launch(
                "IMAGE_CONFIG_UNAVAILABLE",
                format!("cannot read {}: {}", config_path, error),
            ))
        }
    };
    let term = std::io::stdin()
        .is_terminal()
        .then(|| std::env::var("TERM").unwrap_or_else(|_| "xterm-256color".to_string()));
    let kernel_release = std::env::var("PROOT_DISTRO_KERNEL_RELEASE")
        .unwrap_or_else(|_| crate::shared::DEFAULT_FAKE_KERNEL_RELEASE.to_string());
    build_plan(
        options,
        &PlanContext {
            rootfs: Path::new(&rootfs),
            config: config.as_deref(),
            term,
            machine: guest_path::host_machine(),
            kernel_release: &kernel_release,
        },
    )
}

fn proot_env(rootfs: &Path) -> Vec<(String, String)> {
    let tmp = std::env::var("PROOT_TMP_DIR")
        .or_else(|_| std::env::var("TMPDIR"))
        .unwrap_or_else(|_| format!("{}/tmp", crate::shared::get_prefix()));
    let mut env = vec![
        ("PROOT_NO_SECCOMP".to_string(), "1".to_string()),
        (
            "PROOT_LOADER".to_string(),
            crate::shared::get_native_loader(),
        ),
        ("PROOT_TMP_DIR".to_string(), tmp.clone()),
        ("TMPDIR".to_string(), tmp),
    ];
    let store = rootfs.join(".l2s");
    if std::fs::symlink_metadata(&store).is_ok_and(|metadata| metadata.is_dir()) {
        env.push((
            "PROOT_L2S_DIR".to_string(),
            store.to_string_lossy().into_owned(),
        ));
    }
    env
}

fn guest_env_bytes(env: &[String]) -> Vec<u8> {
    env.iter()
        .flat_map(|entry| entry.bytes().chain(std::iter::once(0)))
        .collect()
}

fn env_descriptor(bytes: &[u8]) -> std::io::Result<std::os::fd::OwnedFd> {
    use std::io::Write;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

    let mut fds = [0; 2];
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    let (read, write) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
    let capacity = unsafe { libc::fcntl(write.as_raw_fd(), libc::F_GETPIPE_SZ) };
    if capacity < 0 || (capacity as usize) < bytes.len() {
        let wanted = libc::c_int::try_from(bytes.len()).unwrap_or(libc::c_int::MAX);
        let set = unsafe { libc::fcntl(write.as_raw_fd(), libc::F_SETPIPE_SZ, wanted) };
        if set < 0 || (set as usize) < bytes.len() {
            return Err(std::io::Error::other(
                "the guest environment does not fit in a pipe",
            ));
        }
    }
    std::fs::File::from(write).write_all(bytes)?;
    if unsafe { libc::fcntl(read.as_raw_fd(), libc::F_SETFD, 0) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(read)
}

pub fn lease_for(plan: &LaunchPlan) -> Result<crate::lease::Lease, LaunchError> {
    use crate::lease::{Lease, LeaseError};
    let lease = Lease::take(&plan.alias).map_err(|error| match error {
        LeaseError::Busy => LaunchError::launch(
            "CONTAINER_BUSY",
            format!(
                "{} is being installed, removed, renamed or restored",
                plan.alias
            ),
        ),
        LeaseError::Gone => LaunchError::launch(
            "CONTAINER_NOT_FOUND",
            format!("{} is not installed", plan.alias),
        ),
        LeaseError::Failed(message) => LaunchError::launch(
            "PROOT_START_FAILED",
            format!("cannot lock {}: {}", plan.alias, message),
        ),
    })?;
    if lease.source() != crate::shared::InstalledSourceType::Oci || lease.rootfs() != plan.rootfs {
        return Err(LaunchError::launch(
            "CONTAINER_NOT_FOUND",
            format!("{} changed while it was being started", plan.alias),
        ));
    }
    Ok(lease)
}

pub fn start(plan: &LaunchPlan) -> LaunchError {
    use std::os::fd::AsRawFd;
    use std::os::unix::process::CommandExt;

    let lease = match lease_for(plan) {
        Ok(lease) => lease,
        Err(error) => return error,
    };
    let lease_args = match lease.proot_args() {
        Ok(args) => args,
        Err(error) => {
            return LaunchError::launch(
                "PROOT_START_FAILED",
                format!("cannot pass the lease to proot: {}", error),
            )
        }
    };
    let rootfs = Path::new(&plan.rootfs);
    if plan.binds.contains(&BindKind::Shm) && !crate::shared::ensure_rootfs_tmp(&plan.rootfs) {
        return LaunchError::launch(
            "PROOT_START_FAILED",
            format!("cannot create {}/tmp for the shm bind", plan.rootfs),
        );
    }
    crate::login::refresh_resolv_conf(rootfs);
    let descriptor = match env_descriptor(&guest_env_bytes(&plan.env)) {
        Ok(descriptor) => descriptor,
        Err(error) => {
            return LaunchError::launch(
                "PROOT_START_FAILED",
                format!("cannot pass the guest environment to proot: {}", error),
            )
        }
    };
    let error = std::process::Command::new(crate::shared::get_native_proot())
        .args(&lease_args)
        .arg(format!("--guest-env-fd={}", descriptor.as_raw_fd()))
        .args(&plan.proot_args)
        .env_clear()
        .envs(proot_env(rootfs))
        .exec();
    LaunchError::launch(
        "PROOT_START_FAILED",
        format!("cannot start proot: {}", error),
    )
}

pub fn command_launch(options: &LaunchOptions, plan_only: bool, json: bool) -> i32 {
    let result = prepare(options).and_then(|plan| {
        if plan_only {
            Ok(plan)
        } else {
            Err(start(&plan))
        }
    });
    match result {
        Ok(plan) => {
            println!("{}", serde_json::json!({"schema": SCHEMA, "plan": plan}));
            0
        }
        Err(error) => {
            eprintln!("pr-cli: launch: {}: {}", error.code, error.message);
            if json {
                println!(
                    "{}",
                    serde_json::json!({
                        "schema": SCHEMA,
                        "error": {"code": error.code, "message": error.message},
                    })
                );
            }
            error.exit
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guest_path::tests::{elf, link, put, temp_rootfs};
    use std::fs;

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    fn code<T: std::fmt::Debug>(result: Result<T, LaunchError>) -> (&'static str, i32) {
        let error = result.expect_err("expected a launch error");
        (error.code, error.exit)
    }

    fn cleanup(rootfs: &Path) {
        let _ = fs::remove_dir_all(rootfs.ancestors().nth(3).expect("base"));
    }

    #[test]
    fn a_config_reads_the_launch_fields_and_accepts_nulls() {
        let config = parse_config(
            br#"{"architecture":"arm64","config":{"Entrypoint":null,"Cmd":["sh"],
            "Env":["PATH=/bin"],"WorkingDir":"","User":"","StopSignal":"SIGQUIT",
            "ExposedPorts":{"80/tcp":{}},"Labels":{"a":"b"}}}"#,
        )
        .expect("config");
        assert_eq!(config.entrypoint, None);
        assert_eq!(config.cmd, Some(strings(&["sh"])));
        assert_eq!(config.env, Some(strings(&["PATH=/bin"])));
        assert_eq!(config.stop_signal.as_deref(), Some("SIGQUIT"));
        assert!(config.exposed_ports.expect("ports").contains_key("80/tcp"));
    }

    #[test]
    fn a_config_without_a_config_section_has_no_defaults() {
        assert_eq!(
            parse_config(br#"{"architecture":"arm64"}"#),
            Ok(ContainerConfig::default())
        );
    }

    #[test]
    fn a_config_with_a_wrong_type_is_invalid() {
        assert_eq!(
            code(parse_config(br#"{"config":{"Cmd":"sh"}}"#)),
            ("CONFIG_INVALID", 125)
        );
        assert_eq!(code(parse_config(b"not json")), ("CONFIG_INVALID", 125));
    }

    fn image(entrypoint: Option<&[&str]>, cmd: Option<&[&str]>) -> ContainerConfig {
        ContainerConfig {
            entrypoint: entrypoint.map(strings),
            cmd: cmd.map(strings),
            ..ContainerConfig::default()
        }
    }

    #[test]
    fn argv_is_entrypoint_then_cmd() {
        let config = image(Some(&["/entry", "-x"]), Some(&["serve"]));
        assert_eq!(
            compose_argv(&config, None, &[]),
            Ok(strings(&["/entry", "-x", "serve"]))
        );
    }

    #[test]
    fn args_replace_cmd_and_keep_the_entrypoint() {
        let config = image(Some(&["/entry"]), Some(&["serve"]));
        assert_eq!(
            compose_argv(&config, None, &strings(&["check", "now"])),
            Ok(strings(&["/entry", "check", "now"]))
        );
    }

    #[test]
    fn a_new_entrypoint_drops_cmd_unless_args_follow() {
        let config = image(Some(&["/entry"]), Some(&["serve"]));
        assert_eq!(
            compose_argv(&config, Some("/bin/sh"), &[]),
            Ok(strings(&["/bin/sh"]))
        );
        assert_eq!(
            compose_argv(&config, Some("/bin/sh"), &strings(&["-c", "id"])),
            Ok(strings(&["/bin/sh", "-c", "id"]))
        );
        assert_eq!(
            compose_argv(&config, Some(""), &strings(&["/bin/true"])),
            Ok(strings(&["/bin/true"]))
        );
    }

    #[test]
    fn no_program_is_no_command() {
        assert_eq!(
            code(compose_argv(&image(None, None), None, &[])),
            ("NO_COMMAND", 125)
        );
        assert_eq!(
            code(compose_argv(&image(None, Some(&[""])), None, &[])),
            ("NO_COMMAND", 125)
        );
        let config = image(Some(&["/entry"]), Some(&["serve"]));
        assert_eq!(
            code(compose_argv(&config, Some(""), &[])),
            ("NO_COMMAND", 125)
        );
    }

    #[test]
    fn an_argument_with_a_nul_or_too_many_bytes_is_invalid() {
        let config = image(None, Some(&["/bin/echo", "a\0b"]));
        assert_eq!(
            code(compose_argv(&config, None, &[])),
            ("CONFIG_INVALID", 125)
        );
        let long = "x".repeat(MAX_ARGV_BYTES);
        assert_eq!(
            code(compose_argv(&image(None, None), Some("/bin/echo"), &[long])),
            ("CONFIG_INVALID", 125)
        );
    }

    fn env_of(
        defaults: &[(&str, &str)],
        image: &[&str],
        overrides: &[&str],
        unset: &[&str],
    ) -> Result<Vec<(String, String)>, LaunchError> {
        let defaults: Vec<(&str, String)> = defaults
            .iter()
            .map(|(key, value)| (*key, value.to_string()))
            .collect();
        build_env(
            &defaults,
            &strings(image),
            &strings(overrides),
            &strings(unset),
            "/srv",
        )
    }

    fn pairs(items: &[(&str, &str)]) -> Vec<(String, String)> {
        items
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect()
    }

    #[test]
    fn env_precedence_is_defaults_then_image_then_overrides_then_unset() {
        let env = env_of(
            &[("PATH", "/default"), ("HOME", "/root")],
            &["PATH=/image", "A=1", "B=2", "A=3"],
            &["B=", "C=x=y"],
            &["HOME"],
        );
        assert_eq!(
            env,
            Ok(pairs(&[
                ("PATH", "/image"),
                ("A", "3"),
                ("B", ""),
                ("C", "x=y"),
                ("PWD", "/srv"),
            ]))
        );
    }

    #[test]
    fn pwd_comes_from_the_cwd() {
        assert_eq!(
            env_of(&[], &["PWD=/elsewhere"], &[], &[]),
            Ok(pairs(&[("PWD", "/srv")]))
        );
        assert_eq!(
            code(env_of(&[], &[], &["PWD=/x"], &[])),
            ("ENV_RESERVED", 125)
        );
        assert_eq!(code(env_of(&[], &[], &[], &["PWD"])), ("ENV_RESERVED", 125));
    }

    #[test]
    fn reserved_keys_are_refused_from_the_image_and_the_caller() {
        for key in [
            "PROOT_LOADER",
            "PROOT_X",
            "LD_PRELOAD",
            "LD_AUDIT",
            "APP_PREFIX",
            "APP_DNS_SERVERS",
        ] {
            let entry = format!("{}=x", key);
            assert_eq!(
                code(env_of(&[], &[&entry], &[], &[])),
                ("ENV_RESERVED", 125),
                "{}",
                key
            );
            assert_eq!(
                code(env_of(&[], &[], &[&entry], &[])),
                ("ENV_RESERVED", 125),
                "{}",
                key
            );
        }
        assert_eq!(
            env_of(&[], &["LD_LIBRARY_PATH=/opt/lib"], &[], &[]),
            Ok(pairs(&[("LD_LIBRARY_PATH", "/opt/lib"), ("PWD", "/srv")]))
        );
    }

    #[test]
    fn malformed_env_entries_are_refused() {
        assert_eq!(
            code(env_of(&[], &["NOVALUE"], &[], &[])),
            ("CONFIG_INVALID", 125)
        );
        assert_eq!(
            code(env_of(&[], &[], &["NOVALUE"], &[])),
            ("ENV_INVALID", 125)
        );
        assert_eq!(code(env_of(&[], &[], &["=x"], &[])), ("ENV_INVALID", 125));
        assert_eq!(
            code(env_of(&[], &[], &["A=x\0y"], &[])),
            ("ENV_INVALID", 125)
        );
        assert_eq!(code(env_of(&[], &[], &[], &["A=B"])), ("ENV_INVALID", 125));
        assert_eq!(code(env_of(&[], &[], &[], &[""])), ("ENV_INVALID", 125));
        let big = format!("BIG={}", "x".repeat(MAX_ENV_BYTES));
        assert_eq!(code(env_of(&[], &[], &[&big], &[])), ("ENV_INVALID", 125));
    }

    #[test]
    fn root_users_run_as_fake_root() {
        for user in [
            None,
            Some(""),
            Some("0"),
            Some("0:0"),
            Some("root"),
            Some("root:root"),
        ] {
            assert_eq!(
                map_user(user, false),
                Ok(UserPlan {
                    mode: "fake_root",
                    replaced: None
                }),
                "{:?}",
                user
            );
        }
    }

    #[test]
    fn another_user_is_unsupported_unless_replaced() {
        assert_eq!(
            code(map_user(Some("1000"), false)),
            ("USER_UNSUPPORTED", 125)
        );
        assert_eq!(
            code(map_user(Some("nonroot"), false)),
            ("USER_UNSUPPORTED", 125)
        );
        for user in ["0:1000", "1000:0", "root:staff"] {
            assert_eq!(
                code(map_user(Some(user), false)),
                ("USER_UNSUPPORTED", 125),
                "{}",
                user
            );
        }
        assert_eq!(
            map_user(Some("1000:1000"), true),
            Ok(UserPlan {
                mode: "fake_root",
                replaced: Some("1000:1000".to_string())
            })
        );
    }

    #[test]
    fn bind_kinds_become_rows_in_a_fixed_order_without_repeats() {
        let rootfs = Path::new("/r");
        assert_eq!(bind_rows(rootfs, &[]), (vec![], vec![]));
        assert_eq!(
            bind_rows(
                rootfs,
                &[
                    BindKind::Sys,
                    BindKind::Proc,
                    BindKind::DevBasic,
                    BindKind::Shm,
                    BindKind::Proc
                ]
            ),
            (
                vec![
                    BindKind::DevBasic,
                    BindKind::Proc,
                    BindKind::Shm,
                    BindKind::Sys
                ],
                strings(&[
                    "--bind=/dev/null",
                    "--bind=/dev/zero",
                    "--bind=/dev/urandom",
                    "--bind=/dev/urandom:/dev/random",
                    "--bind=/proc",
                    "--bind=/proc/self/fd:/dev/fd",
                    "--bind=/r/tmp:/dev/shm",
                    "--bind=/sys",
                ])
            )
        );
        assert_eq!(
            bind_rows(rootfs, &[BindKind::DevBasic, BindKind::Dev]),
            (vec![BindKind::Dev], strings(&["--bind=/dev"]))
        );
    }

    fn context<'a>(rootfs: &'a Path, config: Option<&'a [u8]>) -> PlanContext<'a> {
        PlanContext {
            rootfs,
            config,
            term: None,
            machine: 183,
            kernel_release: "6.17.0-pr",
        }
    }

    fn options(args: &[&str]) -> LaunchOptions {
        LaunchOptions {
            alias: "box".to_string(),
            args: strings(args),
            ..LaunchOptions::default()
        }
    }

    fn busybox_rootfs(name: &str) -> std::path::PathBuf {
        let rootfs = temp_rootfs(name);
        put(&rootfs, "/.l2s/.l2s.busybox0001", &elf(183, None), 0o755);
        let store = rootfs.join(".l2s/.l2s.busybox0001");
        for program in ["/bin/busybox", "/bin/sh", "/bin/echo"] {
            link(&rootfs, program, store.to_str().expect("utf-8"));
        }
        put(
            &rootfs,
            "/etc/passwd",
            b"root:x:0:0:root:/root:/bin/sh\n",
            0o644,
        );
        fs::create_dir_all(rootfs.join("root")).expect("home");
        rootfs
    }

    #[test]
    fn the_image_default_becomes_a_plan_with_a_resolved_program() {
        let rootfs = busybox_rootfs("plan-default");
        let config = br#"{"config":{"Cmd":["sh"],"Env":["PATH=/usr/sbin:/usr/bin:/sbin:/bin"]}}"#;
        let plan = build_plan(&options(&[]), &context(&rootfs, Some(config)));
        cleanup(&rootfs);
        let plan = plan.expect("plan");
        let root = rootfs.to_str().expect("utf-8");
        assert_eq!(plan.program, "/bin/sh");
        assert_eq!(plan.argv, strings(&["sh"]));
        assert_eq!(plan.cwd, "/");
        assert_eq!(
            plan.env,
            strings(&["PATH=/usr/sbin:/usr/bin:/sbin:/bin", "HOME=/root", "PWD=/"])
        );
        assert_eq!(
            plan.user,
            UserPlan {
                mode: "fake_root",
                replaced: None
            }
        );
        assert_eq!(
            plan.proot_args,
            vec![
                format!("--rootfs={}", root),
                "--cwd=/".to_string(),
                "--change-id=0:0".to_string(),
                "--kernel-release=6.17.0-pr".to_string(),
                "--link2symlink".to_string(),
                "--kill-on-exit".to_string(),
                "-L".to_string(),
                "/bin/sh".to_string(),
            ]
        );
    }

    #[test]
    fn a_plan_carries_binds_sysvipc_overrides_and_reported_fields() {
        let rootfs = busybox_rootfs("plan-options");
        fs::create_dir_all(rootfs.join("srv")).expect("srv");
        let config = br#"{"config":{"Entrypoint":["/bin/busybox"],"Cmd":["sh"],"WorkingDir":"/srv",
            "StopSignal":"SIGQUIT","ExposedPorts":{"8080/tcp":{},"53/udp":{}}}}"#;
        let mut options = options(&["echo", "hi"]);
        options.binds = vec![BindKind::Proc];
        options.sysvipc = true;
        options.env = strings(&["A=1"]);
        let mut context = context(&rootfs, Some(config));
        context.term = Some("xterm-256color".to_string());
        let plan = build_plan(&options, &context);
        cleanup(&rootfs);
        let plan = plan.expect("plan");
        assert_eq!(plan.argv, strings(&["/bin/busybox", "echo", "hi"]));
        assert_eq!(plan.cwd, "/srv");
        assert_eq!(
            plan.env,
            strings(&[
                &format!("PATH={}", DEFAULT_PATH),
                "HOME=/root",
                "TERM=xterm-256color",
                "A=1",
                "PWD=/srv"
            ])
        );
        assert_eq!(plan.binds, vec![BindKind::Proc]);
        assert_eq!(plan.stop_signal.as_deref(), Some("SIGQUIT"));
        assert_eq!(plan.exposed_ports, strings(&["53/udp", "8080/tcp"]));
        let tail: Vec<&str> = plan.proot_args[6..].iter().map(String::as_str).collect();
        assert_eq!(
            tail,
            [
                "-L",
                "--bind=/proc",
                "--bind=/proc/self/fd:/dev/fd",
                "--sysvipc",
                "/bin/busybox",
                "echo",
                "hi"
            ]
        );
        assert_eq!(plan.proot_args[1], "--cwd=/srv");
    }

    #[test]
    fn a_bare_command_is_found_through_the_guest_path() {
        let rootfs = busybox_rootfs("plan-path");
        put(&rootfs, "/usr/local/bin/tool", b"#!/bin/sh\necho\n", 0o644);
        put(&rootfs, "/usr/bin/tool", b"#!/bin/sh\necho\n", 0o755);
        put(&rootfs, "/relative/tool", b"#!/bin/sh\necho\n", 0o755);
        let config =
            br#"{"config":{"Cmd":["tool","x"],"Env":["PATH=relative:/usr/local/bin:/usr/bin"]}}"#;
        let plan = build_plan(&options(&[]), &context(&rootfs, Some(config)));
        let missing = br#"{"config":{"Cmd":["nothing"]}}"#;
        let missing = build_plan(&options(&[]), &context(&rootfs, Some(missing)));
        cleanup(&rootfs);
        let plan = plan.expect("plan");
        assert_eq!(plan.program, "/usr/bin/tool");
        assert_eq!(plan.argv, strings(&["tool", "x"]));
        assert_eq!(plan.proot_args.last().map(String::as_str), Some("x"));
        assert_eq!(code(missing), ("EXECUTABLE_NOT_FOUND", 127));
    }

    #[test]
    fn a_relative_program_is_found_from_the_cwd() {
        let rootfs = busybox_rootfs("plan-relative");
        put(&rootfs, "/app/run", b"#!/bin/sh\n", 0o755);
        let config = br#"{"config":{"Cmd":["./run"],"WorkingDir":"/app"}}"#;
        let plan = build_plan(&options(&[]), &context(&rootfs, Some(config)));
        cleanup(&rootfs);
        assert_eq!(plan.expect("plan").program, "/app/run");
    }

    #[test]
    fn launch_failures_found_before_start_are_typed() {
        let rootfs = busybox_rootfs("plan-failures");
        put(&rootfs, "/bin/plain", b"#!/bin/sh\n", 0o644);
        put(
            &rootfs,
            "/bin/dyn",
            &elf(183, Some("/lib/ld-missing.so")),
            0o755,
        );
        put(&rootfs, "/bin/x86", &elf(62, None), 0o755);
        link(
            &rootfs,
            "/bin/old",
            "/data/user/0/pkg/files/usr/var/lib/pr/containers/box/rootfs/.l2s/.l2s.old0001",
        );
        link(&rootfs, "/bin/loop", "/bin/loop");
        let cases: Vec<(&[u8], &str, i32)> = vec![
            (
                br#"{"config":{"Cmd":["/bin/sh"],"WorkingDir":"/none"}}"#,
                "CWD_NOT_FOUND",
                125,
            ),
            (
                br#"{"config":{"Cmd":["/bin/sh"],"WorkingDir":"/bin/sh"}}"#,
                "CWD_NOT_FOUND",
                125,
            ),
            (
                br#"{"config":{"Cmd":["/bin/none"]}}"#,
                "EXECUTABLE_NOT_FOUND",
                127,
            ),
            (
                br#"{"config":{"Cmd":["/bin/plain"]}}"#,
                "NOT_EXECUTABLE",
                126,
            ),
            (
                br#"{"config":{"Cmd":["/bin/dyn"]}}"#,
                "INTERPRETER_NOT_FOUND",
                127,
            ),
            (
                br#"{"config":{"Cmd":["/bin/x86"]}}"#,
                "WRONG_ARCHITECTURE",
                126,
            ),
            (br#"{"config":{"Cmd":["/bin/old"]}}"#, "LINK_SPELLING", 127),
            (
                br#"{"config":{"Cmd":["old"],"Env":["PATH=/bin"]}}"#,
                "LINK_SPELLING",
                127,
            ),
            (br#"{"config":{"Cmd":["/bin/loop"]}}"#, "PATH_LOOP", 127),
            (
                br#"{"config":{"Cmd":["/bin/sh"],"User":"1000"}}"#,
                "USER_UNSUPPORTED",
                125,
            ),
            (
                br#"{"config":{"Cmd":["/bin/sh"],"Env":["LD_PRELOAD=/x.so"]}}"#,
                "ENV_RESERVED",
                125,
            ),
            (br#"{"config":{}}"#, "NO_COMMAND", 125),
            (br#"{"config":{"Cmd":7}}"#, "CONFIG_INVALID", 125),
        ];
        let results: Vec<_> = cases
            .iter()
            .map(|(config, _, _)| build_plan(&options(&[]), &context(&rootfs, Some(config))))
            .collect();
        cleanup(&rootfs);
        for ((config, expected, exit), result) in cases.iter().zip(results) {
            assert_eq!(
                code(result),
                (*expected, *exit),
                "{}",
                String::from_utf8_lossy(config)
            );
        }
    }

    #[test]
    fn the_env_descriptor_carries_more_than_a_default_pipe_and_survives_exec() {
        use std::io::Read;
        use std::os::fd::AsRawFd;

        let env = vec![format!("BIG={}", "x".repeat(100 * 1024)), "A=1".to_string()];
        let bytes = guest_env_bytes(&env);
        assert!(bytes.ends_with(b"\0A=1\0"));
        let descriptor = env_descriptor(&bytes).expect("descriptor");
        let flags = unsafe { libc::fcntl(descriptor.as_raw_fd(), libc::F_GETFD) };
        assert_eq!(flags & libc::FD_CLOEXEC, 0);
        let mut read = Vec::new();
        fs::File::from(descriptor)
            .read_to_end(&mut read)
            .expect("read descriptor");
        assert_eq!(read, bytes);
    }

    #[test]
    fn without_a_kept_config_an_explicit_command_is_needed() {
        let rootfs = busybox_rootfs("plan-noconfig");
        let missing = build_plan(&options(&[]), &context(&rootfs, None));
        let mut explicit = options(&["-c", "id"]);
        explicit.entrypoint = Some("/bin/sh".to_string());
        let plan = build_plan(&explicit, &context(&rootfs, None));
        cleanup(&rootfs);
        assert_eq!(code(missing), ("IMAGE_CONFIG_UNAVAILABLE", 125));
        let plan = plan.expect("plan");
        assert_eq!(plan.argv, strings(&["/bin/sh", "-c", "id"]));
        assert_eq!(
            plan.env,
            strings(&[&format!("PATH={}", DEFAULT_PATH), "HOME=/root", "PWD=/"])
        );
    }

    #[test]
    fn home_falls_back_to_the_root_directory() {
        let rootfs = busybox_rootfs("plan-home");
        fs::write(
            rootfs.join("etc/passwd"),
            b"daemon:x:1:1::/daemon:/bin/false\n",
        )
        .expect("passwd");
        let plan = build_plan(
            &options(&[]),
            &context(&rootfs, Some(br#"{"config":{"Cmd":["/bin/sh"]}}"#)),
        );
        cleanup(&rootfs);
        assert!(plan.expect("plan").env.contains(&"HOME=/".to_string()));
    }

    struct Prefix {
        base: std::path::PathBuf,
        _guard: std::sync::MutexGuard<'static, ()>,
    }

    impl Prefix {
        fn new(name: &str) -> Self {
            let guard = crate::shared::global_test_env_lock()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let rootfs = temp_rootfs(name);
            let base = rootfs.ancestors().nth(3).expect("base").to_path_buf();
            fs::remove_dir_all(base.join("containers")).expect("clear");
            std::env::set_var("APP_PREFIX", base.join("usr"));
            Self {
                base,
                _guard: guard,
            }
        }

        fn container(&self, alias: &str, config: Option<&[u8]>) -> std::path::PathBuf {
            let dir = self.base.join("usr/var/lib/pr/containers").join(alias);
            let rootfs = dir.join("rootfs");
            put(
                &rootfs,
                "/bin/tool",
                &elf(guest_path::host_machine(), None),
                0o755,
            );
            let record = crate::install_model::OciInstallMetadata::new(
                alias,
                "box:latest",
                "registry-1.docker.io/library/box:latest",
                "arm64",
                1,
            );
            crate::install_model::write_oci_install_metadata(&dir.join("manifest.json"), &record)
                .expect("record");
            if let Some(config) = config {
                fs::write(dir.join("config.json"), config).expect("config");
            }
            rootfs
        }
    }

    impl Drop for Prefix {
        fn drop(&mut self) {
            std::env::remove_var("APP_PREFIX");
            let _ = fs::remove_dir_all(&self.base);
        }
    }

    #[test]
    fn prepare_reads_the_container_and_its_kept_config() {
        let prefix = Prefix::new("prepare-ready");
        prefix.container("box", Some(br#"{"config":{"Cmd":["/bin/tool"]}}"#));
        let plan = prepare(&options(&[])).expect("plan");
        assert_eq!(plan.program, "/bin/tool");
        assert!(
            plan.rootfs.ends_with("/containers/box/rootfs"),
            "{}",
            plan.rootfs
        );
    }

    #[test]
    fn a_start_leases_the_container_or_types_why_it_cannot() {
        let prefix = Prefix::new("lease");
        let dir = prefix
            .container("box", Some(br#"{"config":{"Cmd":["/bin/tool"]}}"#))
            .parent()
            .expect("container")
            .to_path_buf();
        let plan = prepare(&options(&[])).expect("plan");
        let lease = lease_for(&plan).expect("lease");
        assert_eq!(lease.rootfs(), plan.rootfs);
        drop(lease);
        let held = crate::install_marker::ContainerLock::exclusive(&dir, "box")
            .expect("exclusive")
            .expect("held");
        assert_eq!(code(lease_for(&plan).map(|_| ())), ("CONTAINER_BUSY", 125));
        drop(held);
        let mut moved = plan.clone();
        moved.rootfs = format!("{}-other", plan.rootfs);
        assert_eq!(
            code(lease_for(&moved).map(|_| ())),
            ("CONTAINER_NOT_FOUND", 125)
        );
        fs::remove_dir_all(&dir).expect("remove");
        assert_eq!(
            code(lease_for(&plan).map(|_| ())),
            ("CONTAINER_NOT_FOUND", 125)
        );
    }

    #[test]
    fn prepare_types_what_is_wrong_with_the_container() {
        let prefix = Prefix::new("prepare-states");
        let legacy = prefix.base.join("usr/var/lib/pr/installed-rootfs/old/etc");
        fs::create_dir_all(legacy).expect("legacy");
        fs::create_dir_all(prefix.base.join("usr/var/lib/pr/containers/half")).expect("half");
        prefix.container("noconfig", None);
        let big = vec![b' '; MAX_CONFIG_BYTES as usize + 1];
        prefix.container("big", Some(&big));
        let run = |alias: &str| {
            let mut options = options(&[]);
            options.alias = alias.to_string();
            code(prepare(&options))
        };
        assert_eq!(run("../x"), ("INVALID_ALIAS", 125));
        assert_eq!(run("none"), ("CONTAINER_NOT_FOUND", 125));
        assert_eq!(run("old"), ("NOT_AN_OCI_CONTAINER", 125));
        assert_eq!(run("half"), ("CONTAINER_NOT_READY", 125));
        assert_eq!(run("noconfig"), ("IMAGE_CONFIG_UNAVAILABLE", 125));
        assert_eq!(run("big"), ("CONFIG_INVALID", 125));
    }
}
