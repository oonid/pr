use std::fs;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use libc;

use crate::shared::*;

const TEST_BINARY: &[u8] = include_bytes!(
    "../../proot-integration-test/target/aarch64-linux-android/release/proot-integration-test"
);

struct TapResult {
    passed: usize,
    failed: usize,
    skipped: usize,
    failures: Vec<String>,
}

fn container_path(rootfs: &str, guest: &str) -> Result<PathBuf, String> {
    crate::oci::resolve_in_root(Path::new(rootfs), Path::new(guest), false)
}

fn deploy_binary(rootfs: &str) -> Result<String, String> {
    if !ensure_rootfs_tmp(rootfs) {
        return Err(format!("{}/tmp is not a directory", rootfs));
    }
    sweep_dead_binaries(Path::new(rootfs).join("tmp"));
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let guest = format!("/tmp/pit-{}-{:x}", std::process::id(), nanos);
    deploy_binary_to(rootfs, &guest)
}

fn is_test_binary_name(name: &str) -> Option<u32> {
    let rest = name.strip_prefix("pit-")?;
    let (pid, hex) = rest.split_once('-')?;
    let digits = |s: &str, ok: fn(&u8) -> bool| !s.is_empty() && s.bytes().all(|b| ok(&b));
    if !digits(pid, u8::is_ascii_digit) {
        return None;
    }
    if !digits(hex, |b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return None;
    }
    pid.parse().ok()
}

fn sweep_dead_binaries(tmp: PathBuf) {
    let Ok(entries) = fs::read_dir(&tmp) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid) = name.to_str().and_then(is_test_binary_name) else {
            continue;
        };
        if Path::new(&format!("/proc/{}", pid)).exists() {
            continue;
        }
        let path = entry.path();
        let is_file = fs::symlink_metadata(&path)
            .map(|m| m.file_type().is_file())
            .unwrap_or(false);
        if is_file {
            let _ = fs::remove_file(&path);
        }
    }
}

fn deploy_binary_to(rootfs: &str, guest: &str) -> Result<String, String> {
    use std::io::Write as _;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let path = container_path(rootfs, guest)?;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .custom_flags(libc::O_NOFOLLOW)
        .mode(0o755)
        .open(&path)
        .map_err(|e| format!("create {}: {}", path.display(), e))?;
    let written = file
        .write_all(TEST_BINARY)
        .and_then(|()| file.set_permissions(fs::Permissions::from_mode(0o755)));
    if let Err(e) = written {
        let _ = fs::remove_file(&path);
        return Err(format!("write {}: {}", path.display(), e));
    }
    Ok(guest.to_string())
}

struct Deployed<'a> {
    rootfs: &'a str,
    guest: String,
}

impl Drop for Deployed<'_> {
    fn drop(&mut self) {
        if let Ok(path) = container_path(self.rootfs, &self.guest) {
            let _ = fs::remove_file(path);
        }
    }
}

fn proot_process(proot: &Path, args: Vec<String>) -> Command {
    let runtime = build_proot_runtime_env()
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
    let env = crate::login::login_process_env(std::env::vars(), runtime, build_proot_child_env());
    let mut command = Command::new(proot);
    command.arg0("proot");
    command.env_clear();
    command.envs(env);
    command.args(args);
    command
}

fn proot_command(rootfs: &str, cmd: &str, isolated: bool) -> Command {
    proot_command_with(rootfs, cmd, isolated, Vec::new())
}

fn proot_command_with(rootfs: &str, cmd: &str, isolated: bool, lead: Vec<String>) -> Command {
    let binds = if isolated {
        crate::shared::android_system_binds()
    } else {
        Vec::new()
    };
    let mut args = lead;
    args.extend(build_proot_args(rootfs, isolated, false, &binds));
    args.extend(["/bin/sh".to_string(), "-c".to_string(), cmd.to_string()]);
    proot_process(Path::new(&get_native_proot()), args)
}

fn run_proot_command(rootfs: &str, cmd: &str, isolated: bool) -> Result<String, String> {
    let output = proot_command(rootfs, cmd, isolated)
        .output()
        .map_err(|e| format!("proot exec: {}", e))?;

    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();

    if !output.status.success() {
        let stderr_trim = stderr.trim();
        let stdout_trim = stdout.trim();
        let detail = if stdout_trim.is_empty() {
            stderr_trim.to_string()
        } else {
            format!("{}\n{}", stderr_trim, stdout_trim)
        };
        return Err(format!(
            "exit={}: {}",
            output.status.code().unwrap_or(-1),
            detail
        ));
    }

    Ok(stdout)
}

const EXIT_CASES: [(&str, &str, i32); 4] = [
    ("a normal exit keeps its code", "exit 3", 3),
    ("a program killed by SIGKILL exits 137", "kill -9 $$", 137),
    (
        "a program killed by SIGTERM exits 143",
        "kill -TERM $$",
        143,
    ),
    (
        "processes left behind do not change a clean exit",
        "sleep 30 & exit 0",
        0,
    ),
];

fn exit_case_failure(name: &str, want: i32, got: Option<i32>) -> Option<String> {
    match got {
        Some(code) if code == want => None,
        Some(code) => Some(format!("{}: exit {}, want {}", name, code, want)),
        None => Some(format!("{}: no exit code, want {}", name, want)),
    }
}

const TRACER_KILL_CASE: &str = "a killed tracer takes its tracees with it";

fn tracer_of(status: &str) -> Option<u32> {
    status
        .lines()
        .find_map(|line| line.strip_prefix("TracerPid:"))
        .and_then(|value| value.trim().parse().ok())
}

fn proc_identity(stat: &str) -> Option<(char, u64)> {
    let (_, after) = stat.rsplit_once(')')?;
    let fields: Vec<&str> = after.split_whitespace().collect();
    let state = fields.first()?.chars().next()?;
    let start = fields.get(19)?.parse().ok()?;
    Some((state, start))
}

fn survivors(recorded: &[(u32, u64)], current: impl Fn(u32) -> Option<String>) -> Vec<u32> {
    recorded
        .iter()
        .filter(|(pid, start)| {
            matches!(
                current(*pid).as_deref().and_then(proc_identity),
                Some((state, now)) if now == *start && state != 'Z' && state != 'X'
            )
        })
        .map(|(pid, _)| *pid)
        .collect()
}

fn wait_for<T>(limit: std::time::Duration, mut probe: impl FnMut() -> Option<T>) -> Option<T> {
    let deadline = std::time::Instant::now() + limit;
    loop {
        if let Some(value) = probe() {
            return Some(value);
        }
        if std::time::Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

fn proc_stat(pid: u32) -> Option<String> {
    fs::read_to_string(format!("/proc/{}/stat", pid)).ok()
}

fn tracees(tracer: u32) -> Vec<(u32, u64)> {
    let Ok(entries) = fs::read_dir("/proc") else {
        return Vec::new();
    };
    entries
        .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse::<u32>().ok())
        .filter(|pid| {
            fs::read_to_string(format!("/proc/{}/status", pid))
                .ok()
                .and_then(|status| tracer_of(&status))
                == Some(tracer)
        })
        .filter_map(|pid| Some((pid, proc_identity(&proc_stat(pid)?)?.1)))
        .collect()
}

fn tracer_kill_failure(rootfs: &str) -> Option<String> {
    let mut child = match proot_command(rootfs, "sleep 30 & exec sleep 31", false)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(child) => child,
        Err(error) => return Some(format!("{}: proot spawn: {}", TRACER_KILL_CASE, error)),
    };
    let tracer = child.id();
    let traced = wait_for(std::time::Duration::from_secs(10), || {
        let found = tracees(tracer);
        (found.len() >= 2).then_some(found)
    })
    .unwrap_or_else(|| tracees(tracer));
    let _ = child.kill();
    let _ = child.wait();
    if traced.is_empty() {
        return Some(format!("{}: proot traced no process", TRACER_KILL_CASE));
    }
    let gone = wait_for(std::time::Duration::from_secs(2), || {
        survivors(&traced, proc_stat).is_empty().then_some(())
    });
    if gone.is_some() {
        return None;
    }
    let left = survivors(&traced, proc_stat);
    for pid in &left {
        unsafe { libc::kill(*pid as libc::pid_t, libc::SIGKILL) };
    }
    Some(format!(
        "{}: {} of {} tracees still running 2 s after SIGKILL to proot",
        TRACER_KILL_CASE,
        left.len(),
        traced.len()
    ))
}

const LEASE_GUEST_CASE: &str = "the guest does not inherit the lease";
const LEASE_RELEASE_CASE: &str = "a killed tracer releases the lease";

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir(&self.0);
    }
}

fn try_exclusive(dir: &Path) -> bool {
    use std::os::unix::io::AsRawFd;
    crate::install_marker::open_directory(dir).is_ok_and(|file| unsafe {
        libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) == 0
    })
}

fn guest_lease_failure(tracer: u32, traced: &[(u32, u64)], dir: &Path) -> Option<String> {
    use crate::lease::holds_path;
    if traced.is_empty() {
        return Some(format!("{}: proot traced no process", LEASE_GUEST_CASE));
    }
    match holds_path(tracer, dir) {
        Ok(true) => {}
        Ok(false) => {
            return Some(format!(
                "{}: proot does not hold the lease",
                LEASE_GUEST_CASE
            ))
        }
        Err(error) => {
            return Some(format!(
                "{}: cannot read /proc/{}/fd: {}",
                LEASE_GUEST_CASE, tracer, error
            ))
        }
    }
    let mut holders = Vec::new();
    for (pid, _) in traced {
        match holds_path(*pid, dir) {
            Ok(false) => {}
            Ok(true) => holders.push(pid.to_string()),
            Err(error) => {
                return Some(format!(
                    "{}: cannot read /proc/{}/fd: {}",
                    LEASE_GUEST_CASE, pid, error
                ))
            }
        }
    }
    (!holders.is_empty()).then(|| {
        format!(
            "{}: guest processes {} hold the lease",
            LEASE_GUEST_CASE,
            holders.join(", ")
        )
    })
}

fn lease_failures(rootfs: &str, cache: &Path) -> [Option<String>; 2] {
    let both = |message: String| {
        [
            Some(format!("{}: {}", LEASE_GUEST_CASE, message)),
            Some(format!("{}: {}", LEASE_RELEASE_CASE, message)),
        ]
    };
    let scratch = Scratch(cache.join(format!("pr-lease-{}", std::process::id())));
    if let Err(error) = fs::create_dir_all(&scratch.0) {
        return both(format!("create {}: {}", scratch.0.display(), error));
    }
    let dir = match fs::canonicalize(&scratch.0) {
        Ok(dir) => dir,
        Err(error) => return both(format!("resolve {}: {}", scratch.0.display(), error)),
    };
    let lock = match crate::install_marker::ContainerLock::shared(&dir) {
        Ok(Some(lock)) => lock,
        Ok(None) => return both(format!("{} vanished", dir.display())),
        Err(error) => return both(format!("lock {}: {}", dir.display(), error)),
    };
    let lead = match crate::lease::proot_lease_args(&lock) {
        Ok(lead) => lead,
        Err(error) => return both(format!("pass the lease: {}", error)),
    };
    let spawned = proot_command_with(rootfs, "sleep 30 & exec sleep 31", false, lead)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    drop(lock);
    let mut child = match spawned {
        Ok(child) => child,
        Err(error) => return both(format!("proot spawn: {}", error)),
    };
    let tracer = child.id();
    let traced = wait_for(std::time::Duration::from_secs(10), || {
        let found = tracees(tracer);
        (found.len() >= 2).then_some(found)
    })
    .unwrap_or_else(|| tracees(tracer));
    let guest = guest_lease_failure(tracer, &traced, &dir);
    let held = !try_exclusive(&dir);
    let _ = child.kill();
    let _ = child.wait();
    let released = wait_for(std::time::Duration::from_secs(2), || {
        try_exclusive(&dir).then_some(())
    });
    for pid in survivors(&traced, proc_stat) {
        unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
    }
    let release = if traced.is_empty() {
        Some("proot traced no process")
    } else if !held {
        Some("nothing held the lease while proot ran")
    } else if released.is_none() {
        Some("the lease was still held 2 s after SIGKILL to proot")
    } else {
        None
    };
    [
        guest,
        release.map(|reason| format!("{}: {}", LEASE_RELEASE_CASE, reason)),
    ]
}

fn run_exit_suite(rootfs: &str, cache: &Path) -> TapResult {
    msg_status("Running test suite: exit...");
    let mut result = TapResult {
        passed: 0,
        failed: 0,
        skipped: 0,
        failures: Vec::new(),
    };
    let mut record = |name: &str, failure: Option<String>| match failure {
        None => {
            result.passed += 1;
            println!("  \x1b[32m✓\x1b[0m {}", name);
        }
        Some(failure) => {
            result.failed += 1;
            println!("  \x1b[31m✗\x1b[0m {}", failure);
            result.failures.push(format!("exit: {}", failure));
        }
    };
    for (name, cmd, want) in EXIT_CASES {
        let got = proot_command(rootfs, cmd, false)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .ok()
            .and_then(|status| status.code());
        record(name, exit_case_failure(name, want, got));
    }
    record(TRACER_KILL_CASE, tracer_kill_failure(rootfs));
    let [guest, release] = lease_failures(rootfs, cache);
    record(LEASE_GUEST_CASE, guest);
    record(LEASE_RELEASE_CASE, release);
    println!(
        "{} passed, {} failed, {} skipped",
        result.passed, result.failed, result.skipped
    );
    result
}

fn parse_tap(tap_output: &str) -> TapResult {
    let mut result = TapResult {
        passed: 0,
        failed: 0,
        skipped: 0,
        failures: Vec::new(),
    };

    for line in tap_output.lines() {
        if line.is_empty() {
            continue;
        }
        if line.starts_with("ok ") {
            if line.contains("# SKIP") {
                result.skipped += 1;
            } else {
                result.passed += 1;
            }
            let name = line
                .trim_start_matches("ok ")
                .split_once(' ')
                .map(|(_, n)| n.to_string())
                .unwrap_or_default();
            println!(
                "  \x1b[32m✓\x1b[0m {}{}",
                name,
                if line.contains("# SKIP") {
                    " \x1b[33m(SKIP)\x1b[0m".to_string()
                } else {
                    "".to_string()
                }
            );
        } else if line.starts_with("not ok ") {
            result.failed += 1;
            let name = line
                .trim_start_matches("not ok ")
                .split_once(' ')
                .map(|(_, n)| n.to_string())
                .unwrap_or_default();
            result.failures.push(name.clone());
            println!("  \x1b[31m✗\x1b[0m {}", name);
        } else {
            println!("    {}", line);
        }
    }

    result
}

fn run_proot_streaming(rootfs: &str, cmd: &str) -> Result<(), String> {
    // --link2symlink MUST remain enabled: Android's SELinux (untrusted_app domain)
    // blocks the link() syscall outright (EPERM), so every hard-link dpkg tries to
    // create fails without proot's interception.  The earlier lchown-ENOENT issue
    // was NOT caused by link2symlink itself but by L2S metadata landing in the
    // Android cache dir (a different filesystem), leaving dangling symlinks.
    // That is fixed by pre-creating .l2s inside the rootfs in install_tools().
    let mut args = build_proot_args(rootfs, true, false, &[]);
    args.extend(["/bin/sh".to_string(), "-c".to_string(), cmd.to_string()]);
    stream_output(proot_process(Path::new(&get_native_proot()), args))
}

fn stream_output(mut command: Command) -> Result<(), String> {
    use std::io::{BufRead, BufReader};
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("proot spawn: {}", e))?;

    let stdout = child.stdout.take().ok_or("no stdout")?;
    let stderr = child.stderr.take().ok_or("no stderr")?;

    fn print_lines(reader: impl std::io::Read) {
        for line in BufReader::new(reader).lines() {
            let line = line.unwrap_or_default();
            if !line.is_empty() {
                println!("  {}", line);
            }
        }
    }

    let stderr_reader = std::thread::spawn(move || print_lines(stderr));
    print_lines(stdout);
    let _ = stderr_reader.join();

    let status = child.wait().map_err(|e| format!("proot wait: {}", e))?;
    if !status.success() {
        return Err(format!("exit={}", status.code().unwrap_or(-1)));
    }

    Ok(())
}

fn detect_package_manager(rootfs: &str) -> Result<&'static str, String> {
    let mut checked = Vec::new();
    for name in &["sbin/apk", "usr/sbin/apk", "usr/bin/apk"] {
        let path = format!("{}/{}", rootfs, name);
        checked.push(path.clone());
        if Path::new(&path).exists() {
            return Ok("apk");
        }
    }
    for name in &["usr/bin/apt", "usr/bin/apt-get"] {
        let path = format!("{}/{}", rootfs, name);
        checked.push(path.clone());
        if Path::new(&path).exists() {
            return Ok("apt");
        }
    }
    Err(format!(
        "no supported package manager found (apk or apt)\n  rootfs={}\n  checked={:?}",
        rootfs, checked
    ))
}

fn install_tools(rootfs: &str, pkg_mgr: &str) -> Result<(), String> {
    // Pre-create .l2s inside the rootfs before launching proot.
    // build_proot_args() sets PROOT_L2S_DIR to <rootfs>/.l2s when this directory
    // exists.  Without it, proot defaults L2S storage to the Android cache dir
    // (a different filesystem), so the content files for L2S symlinks cannot be
    // hard-linked from the rootfs — the symlinks become dangling and every
    // subsequent lchown on a .dpkg-new path fails with ENOENT.
    let _ = fs::create_dir_all(format!("{}/.l2s", rootfs));

    msg_status("Installing tools...");

    run_proot_streaming(rootfs, tools_command(pkg_mgr)?)
}

fn tools_command(pkg_mgr: &str) -> Result<&'static str, String> {
    let cmd = match pkg_mgr {
        "apk" => {
            // openssh-client provides ssh/scp/ssh-keygen so git can use SSH keys.
            "apk update 2>&1 && \
             apk add --no-progress vim gcc rust cargo git openssh-client 2>&1"
        }
        "apt" => {
            // LC_ALL=C LANG=C: proot child env sets LANG=en_US.UTF-8 but the
            // Debian rootfs has no locale generated yet — perl and dpkg post-install
            // scripts call `locale` and fail if LANG refers to a missing locale.
            // PERL_BADLANG=0: suppresses perl's own locale-failure abort.
            // DEBIAN_FRONTEND=noninteractive: prevents debconf from opening a TTY.
            // --no-install-recommends: avoids packages whose post-install scripts
            // require a full systemd/desktop environment.
            // --force-unsafe-io: skip dpkg's fsync+rename verification pass.
            // openssh-client provides ssh/scp/ssh-keygen so git can use SSH keys.
            "export LC_ALL=C LANG=C PERL_BADLANG=0 DEBIAN_FRONTEND=noninteractive && \
             apt-get update -q 2>&1 && \
             apt-get install -y -q \
             -o Dpkg::Options::=--force-unsafe-io \
             --no-install-recommends \
             vim gcc rustc cargo git openssh-client 2>&1"
        }
        _ => return Err(format!("unknown package manager: {}", pkg_mgr)),
    };
    Ok(cmd)
}

const ISOLATED_SUFFIX: &str = "-isolated";

fn binary_suite(suite: &str) -> (&str, bool) {
    match suite.strip_suffix(ISOLATED_SUFFIX) {
        Some(name) => (name, true),
        None => (suite, false),
    }
}

fn rootfs_alias(dir: &Path, distro: &str, rootfs: &str) -> Result<String, String> {
    let alias = dir.join(format!("pit-rootfs-{}", distro));
    let _ = fs::remove_file(&alias);
    std::os::unix::fs::symlink(rootfs, &alias)
        .map_err(|e| format!("link {}: {}", alias.display(), e))?;
    Ok(alias.to_string_lossy().into_owned())
}

fn run_test_binary(
    rootfs: &str,
    bin: &str,
    suite: &str,
    alias_dir: &Path,
    distro: &str,
) -> Result<TapResult, String> {
    msg_status(&format!("Running test suite: {}...", suite));

    let (name, isolated) = binary_suite(suite);
    let cmd = format!("{} {} 2>&1", bin, name);
    let output = if isolated {
        let alias = rootfs_alias(alias_dir, distro, rootfs)?;
        let output = run_proot_command(&alias, &cmd, true);
        let _ = fs::remove_file(&alias);
        output?
    } else {
        run_proot_command(rootfs, &cmd, false)?
    };

    let result = parse_tap(&output);
    Ok(result)
}

pub fn command_test(distro: &str, suite: Option<&str>, verbose: bool) -> Result<(), String> {
    let Some((rootfs, _source_type)) = resolve_installed_rootfs(distro) else {
        msg_error(&format!("distribution '{}' is not installed.", distro));
        return Err("not installed".to_string());
    };

    if !Path::new(&rootfs).is_dir() {
        msg_error(&format!("distribution '{}' is not installed.", distro));
        return Err("not installed".to_string());
    }

    let _lease = match crate::lease::Lease::take(distro) {
        Ok(lease) => lease,
        Err(crate::lease::LeaseError::Busy) => {
            msg_error(&crate::lease::busy_message(distro));
            return Err("busy".to_string());
        }
        Err(crate::lease::LeaseError::Gone) => {
            msg_error(&format!("distribution '{}' is not installed.", distro));
            return Err("not installed".to_string());
        }
        Err(crate::lease::LeaseError::Failed(error)) => return Err(error),
    };

    println!();
    msg_status(&format!("Testing distro: {}", distro));
    println!();

    if verbose {
        println!("  Rootfs: {}", rootfs);
        println!();
    }

    let suites = [
        "distro",
        "clone",
        "readlink",
        "readlink-isolated",
        "gcc",
        "rust",
        "git",
        "pipe",
        "general",
        "ssh",
        "chroot",
        "fakeroot",
        "syscalls",
        "hardlink",
        "exit",
    ];
    let target_suites: Vec<&str> = match suite {
        Some(s) => {
            if suites.contains(&s) {
                vec![s]
            } else {
                return Err(format!(
                    "unknown suite '{}'. Available: {}",
                    s,
                    suites.join(", ")
                ));
            }
        }
        None => suites.to_vec(),
    };

    // Auto-install toolchain when tool suites (gcc, rust, git) are targeted and
    // the toolchain is not yet present.  Uses the distro's native package manager
    // (apk for Alpine, apt for Debian-based).
    let tool_suites = ["gcc", "rust", "git", "ssh"];
    let needs_tools = target_suites.iter().any(|s| tool_suites.contains(s));
    if needs_tools {
        let has_tools = Path::new(&format!("{}/usr/bin/rustc", rootfs)).exists()
            || Path::new(&format!("{}/usr/local/bin/rustc", rootfs)).exists();
        if !has_tools {
            let pkg_mgr = detect_package_manager(&rootfs)?;
            install_tools(&rootfs, pkg_mgr)?;
            println!();
        }
    }

    let cache_dir = std::env::var("PROOT_TMP_DIR")
        .or_else(|_| std::env::var("TMPDIR"))
        .unwrap_or_else(|_| format!("{}/tmp", get_prefix()));

    msg_status("Deploying test binary...");
    let deployed = Deployed {
        rootfs: &rootfs,
        guest: deploy_binary(&rootfs)?,
    };

    let mut total_passed = 0;
    let mut total_failed = 0;
    let mut total_skipped = 0;
    let mut all_failures: Vec<String> = Vec::new();

    for suite_name in &target_suites {
        if *suite_name == "exit" {
            let result = run_exit_suite(&rootfs, Path::new(&cache_dir));
            total_passed += result.passed;
            total_failed += result.failed;
            all_failures.extend(result.failures);
            println!();
            continue;
        }
        match run_test_binary(
            &rootfs,
            &deployed.guest,
            suite_name,
            Path::new(&cache_dir),
            distro,
        ) {
            Ok(result) => {
                total_passed += result.passed;
                total_failed += result.failed;
                total_skipped += result.skipped;
                all_failures.extend(result.failures);
            }
            Err(e) => {
                total_failed += 1;
                all_failures.push(format!("{}: {}", suite_name, e));
                println!("  \x1b[31m✗\x1b[0m {} — {}", suite_name, e);
            }
        }
        println!();
    }

    let total = total_passed + total_failed + total_skipped;
    println!(
        "\x1b[1mResults: {}/{} passed, {} failed, {} skipped\x1b[0m",
        total_passed, total, total_failed, total_skipped
    );

    if !all_failures.is_empty() {
        println!("\x1b[31mFailed:\x1b[0m");
        for f in &all_failures {
            println!("  - {}", f);
        }
        println!();
        return Err("tests failed".to_string());
    }

    println!();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_cases_expect_the_shell_conventions() {
        assert_eq!(exit_case_failure("x", 137, Some(137)), None);
        assert_eq!(
            exit_case_failure("x", 137, Some(0)).as_deref(),
            Some("x: exit 0, want 137")
        );
        assert_eq!(
            exit_case_failure("x", 0, None).as_deref(),
            Some("x: no exit code, want 0")
        );
        let wants: Vec<i32> = EXIT_CASES.iter().map(|c| c.2).collect();
        assert_eq!(wants, vec![3, 128 + 9, 128 + 15, 0]);
    }

    fn stat_line(pid: u32, comm: &str, state: char, start: u64) -> String {
        let mut fields = vec![state.to_string(), "1".to_string()];
        fields.extend((2..19).map(|i| i.to_string()));
        fields.push(start.to_string());
        fields.extend(["0", "0"].map(String::from));
        format!("{} ({}) {}", pid, comm, fields.join(" "))
    }

    #[test]
    fn a_status_names_its_tracer() {
        assert_eq!(
            tracer_of("Name:\tsleep\nTracerPid:\t4321\nUid:\t1\n"),
            Some(4321)
        );
        assert_eq!(tracer_of("Name:\tsleep\nTracerPid:\t0\n"), Some(0));
        assert_eq!(tracer_of("Name:\tsleep\n"), None);
    }

    #[test]
    fn a_stat_line_gives_state_and_start_time() {
        assert_eq!(
            proc_identity(&stat_line(7, "sleep", 'S', 81099641)),
            Some(('S', 81099641))
        );
        assert_eq!(
            proc_identity(&stat_line(7, "a) Z (b", 'R', 5)),
            Some(('R', 5))
        );
        assert_eq!(proc_identity("7 (sleep) S 1 2"), None);
        assert_eq!(proc_identity("garbage"), None);
    }

    #[test]
    fn only_the_same_live_process_survives() {
        let recorded = [(10, 100), (11, 200), (12, 300), (13, 400), (14, 500)];
        let current = |pid: u32| match pid {
            10 => Some(stat_line(10, "sleep", 'S', 100)),
            12 => Some(stat_line(12, "sleep", 'S', 999)),
            13 => Some(stat_line(13, "sleep", 'Z', 400)),
            14 => Some(stat_line(14, "sleep", 'X', 500)),
            _ => None,
        };
        assert_eq!(survivors(&recorded, current), vec![10]);
    }

    #[test]
    fn waiting_stops_at_the_first_answer_or_the_limit() {
        let mut calls = 0;
        let got = wait_for(std::time::Duration::from_secs(5), || {
            calls += 1;
            (calls == 3).then_some(calls)
        });
        assert_eq!(got, Some(3));
        assert_eq!(wait_for(std::time::Duration::ZERO, || None::<()>), None);
    }

    #[test]
    fn apt_tools_leave_groupadd_and_groupdel_alone() {
        let cmd = tools_command("apt").unwrap();
        assert!(cmd.contains("openssh-client"));
        assert!(!cmd.contains("/usr/sbin/groupadd"), "{}", cmd);
        assert!(!cmd.contains("/usr/sbin/groupdel"), "{}", cmd);
        assert!(!cmd.contains("/etc/group"), "{}", cmd);
    }

    #[test]
    fn the_rootfs_alias_is_a_symlink_to_the_rootfs_replaced_on_each_run() {
        let tmp = unique_temp_dir("pr-cli-rootfs-alias");
        let first = tmp.join("first");
        let second = tmp.join("second");
        fs::create_dir_all(&first).expect("first rootfs");
        fs::create_dir_all(&second).expect("second rootfs");

        let alias = rootfs_alias(&tmp, "box", first.to_str().unwrap()).expect("alias");
        let again = rootfs_alias(&tmp, "box", second.to_str().unwrap()).expect("alias again");

        assert_eq!(alias, again);
        assert_eq!(fs::read_link(&again).expect("read alias"), second);
        assert_ne!(Path::new(&again), second.as_path());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn the_guest_lease_check_wants_the_tracer_to_hold_it_and_no_tracee() {
        let dir = std::env::temp_dir().join(format!("pr-cli-guest-lease-{}", std::process::id()));
        fs::create_dir_all(&dir).expect("dir");
        let dir = fs::canonicalize(&dir).expect("canonical");
        let me = std::process::id();
        let other = std::process::Command::new("sleep")
            .arg("5")
            .spawn()
            .expect("sleep");
        let tracee = [(other.id(), 0)];
        let failure =
            |traced: &[(u32, u64)]| guest_lease_failure(me, traced, &dir).unwrap_or_default();
        assert!(failure(&[]).ends_with("proot traced no process"));
        assert!(failure(&tracee).ends_with("proot does not hold the lease"));
        let open = crate::install_marker::open_directory(&dir).expect("open");
        assert_eq!(guest_lease_failure(me, &tracee, &dir), None);
        assert!(failure(&[(me, 0)]).ends_with(&format!("guest processes {} hold the lease", me)));
        assert!(failure(&[(u32::MAX, 0)]).contains("cannot read /proc/"));
        drop(open);
        let mut other = other;
        let _ = other.kill();
        let _ = other.wait();
        let _ = fs::remove_dir(&dir);
    }

    #[test]
    fn an_isolated_suite_runs_the_binary_suite_of_its_name_under_isolation() {
        assert_eq!(binary_suite("readlink-isolated"), ("readlink", true));
        assert_eq!(binary_suite("readlink"), ("readlink", false));
    }
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn env_lock() -> &'static std::sync::Mutex<()> {
        crate::shared::global_test_env_lock()
    }

    fn unique_temp_dir(prefix: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time went backwards")
            .as_nanos();
        std::env::temp_dir().join(format!("{}-{}-{}", prefix, std::process::id(), nanos))
    }

    #[test]
    fn parse_tap_counts_pass_fail_and_skip() {
        let tap =
            "ok 1 distro basics\nok 2 rust compile # SKIP missing rustc\nnot ok 3 git clone\n";
        let result = parse_tap(tap);
        assert_eq!(result.passed, 1);
        assert_eq!(result.failed, 1);
        assert_eq!(result.skipped, 1);
        assert_eq!(result.failures, vec!["git clone".to_string()]);
    }

    #[test]
    fn parse_tap_ignores_non_tap_lines_and_empty_input() {
        let tap = "\nTAP version 13\n1..2\n# comment\n";
        let result = parse_tap(tap);
        assert_eq!(result.passed, 0);
        assert_eq!(result.failed, 0);
        assert_eq!(result.skipped, 0);
        assert!(result.failures.is_empty());
    }

    #[test]
    fn detect_package_manager_finds_apk_then_apt() {
        let tmp_dir = unique_temp_dir("pr-cli-cmd-test-pkg");
        let rootfs = tmp_dir.join("rootfs");
        fs::create_dir_all(rootfs.join("usr/bin")).expect("create rootfs dirs");

        fs::write(rootfs.join("usr/bin/apk"), b"").expect("write apk");
        assert_eq!(
            detect_package_manager(rootfs.to_str().expect("rootfs path")).expect("find apk"),
            "apk"
        );

        fs::remove_file(rootfs.join("usr/bin/apk")).expect("remove apk");
        fs::write(rootfs.join("usr/bin/apt-get"), b"").expect("write apt-get");
        assert_eq!(
            detect_package_manager(rootfs.to_str().expect("rootfs path")).expect("find apt"),
            "apt"
        );

        let _ = fs::remove_dir_all(tmp_dir);
    }

    #[test]
    fn detect_package_manager_returns_helpful_error_when_missing() {
        let tmp_dir = unique_temp_dir("pr-cli-cmd-test-pkg-missing");
        let rootfs = tmp_dir.join("rootfs");
        fs::create_dir_all(&rootfs).expect("create rootfs");

        let err = detect_package_manager(rootfs.to_str().expect("rootfs path"))
            .expect_err("must fail without apk/apt");
        assert!(err.contains("no supported package manager found"));
        assert!(err.contains("checked="));

        let _ = fs::remove_dir_all(tmp_dir);
    }

    fn container(prefix: &Path, distro: &str) -> PathBuf {
        let rootfs = prefix.join("var/lib/pr/installed-rootfs").join(distro);
        fs::create_dir_all(rootfs.join("tmp")).expect("create rootfs tmp");
        fs::create_dir_all(rootfs.join("usr/bin")).expect("create rootfs bin");
        fs::write(rootfs.join("usr/bin/rustc"), b"").expect("write rustc");
        rootfs
    }

    fn age(dir: &Path) {
        let old = UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
        fs::File::open(dir)
            .and_then(|f| f.set_modified(old))
            .expect("set mtime");
    }

    fn untouched(dir: &Path) -> bool {
        let mtime = fs::metadata(dir).expect("stat").modified().expect("mtime");
        mtime == UNIX_EPOCH + std::time::Duration::from_secs(1_000_000)
    }

    fn entries(dir: &Path) -> Vec<String> {
        fs::read_dir(dir)
            .expect("read dir")
            .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn deploy_binary_never_writes_through_a_symlink() {
        let tmp_dir = unique_temp_dir("pr-cli-cmd-test-deploy-symlink");
        let rootfs = tmp_dir.join("rootfs");
        fs::create_dir_all(rootfs.join("tmp")).expect("create rootfs tmp");
        let victim = tmp_dir.join("victim");
        fs::write(&victim, b"keep").expect("write victim");
        let planted = rootfs.join("tmp/pit-planted");
        std::os::unix::fs::symlink(&victim, &planted).expect("plant symlink");

        let result = deploy_binary_to(rootfs.to_str().expect("rootfs path"), "/tmp/pit-planted");

        assert!(result.is_err(), "{:?}", result);
        assert_eq!(fs::read(&victim).expect("read victim"), b"keep");
        assert_eq!(fs::read_link(&planted).expect("still a symlink"), victim);
        let _ = fs::remove_dir_all(tmp_dir);
    }

    #[test]
    fn deploy_binary_writes_inside_the_container_and_test_removes_it() {
        let _guard = env_lock().lock().expect("lock env");
        let tmp_dir = unique_temp_dir("pr-cli-cmd-test-deploy");
        let prefix = tmp_dir.join("usr");
        let cache = tmp_dir.join("cache");
        fs::create_dir_all(&cache).expect("create cache");
        let rootfs = container(&prefix, "box");

        let guest = deploy_binary(rootfs.to_str().expect("rootfs path")).expect("deploy");
        assert!(
            guest.starts_with(&format!("/tmp/pit-{}-", std::process::id())),
            "{}",
            guest
        );
        let deployed = rootfs.join(guest.trim_start_matches('/'));
        assert_eq!(fs::read(&deployed).expect("read binary"), TEST_BINARY);
        let mode = fs::metadata(&deployed)
            .expect("metadata")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o755);
        fs::remove_file(&deployed).expect("remove binary");

        age(&rootfs.join("tmp"));
        age(&cache);
        let saved_tmp = std::env::var_os("PROOT_TMP_DIR");
        std::env::set_var("APP_PREFIX", &prefix);
        std::env::set_var("PROOT_TMP_DIR", &cache);
        let result = command_test("box", None, false);
        std::env::remove_var("APP_PREFIX");
        match saved_tmp {
            Some(v) => std::env::set_var("PROOT_TMP_DIR", v),
            None => std::env::remove_var("PROOT_TMP_DIR"),
        }

        assert_eq!(result, Err("tests failed".to_string()));
        assert!(
            !untouched(&rootfs.join("tmp")),
            "the binary was never deployed"
        );
        assert_eq!(entries(&rootfs.join("tmp")), Vec::<String>::new());
        assert!(!untouched(&cache), "the isolated pass made no alias");
        assert_eq!(entries(&cache), Vec::<String>::new());
        let _ = fs::remove_dir_all(tmp_dir);
    }

    #[test]
    fn deploy_binary_creates_tmp_in_a_container_never_started() {
        let tmp_dir = unique_temp_dir("pr-cli-cmd-test-deploy-no-tmp");
        let rootfs = tmp_dir.join("rootfs");
        fs::create_dir_all(&rootfs).expect("create rootfs");

        let guest = deploy_binary(rootfs.to_str().expect("rootfs path")).expect("deploy");

        let tmp = fs::symlink_metadata(rootfs.join("tmp")).expect("stat tmp");
        assert!(tmp.is_dir());
        assert_eq!(tmp.permissions().mode() & 0o7777, 0o1777);
        assert!(rootfs.join(guest.trim_start_matches('/')).is_file());
        let _ = fs::remove_dir_all(tmp_dir);
    }

    #[test]
    fn deploy_binary_refuses_a_symlinked_tmp() {
        let tmp_dir = unique_temp_dir("pr-cli-cmd-test-deploy-tmp-link");
        let rootfs = tmp_dir.join("rootfs");
        fs::create_dir_all(rootfs.join("var/tmp")).expect("create var/tmp");
        std::os::unix::fs::symlink("/var/tmp", rootfs.join("tmp")).expect("link tmp");

        let result = deploy_binary(rootfs.to_str().expect("rootfs path"));

        assert!(result.is_err(), "{:?}", result);
        assert_eq!(entries(&rootfs.join("var/tmp")), Vec::<String>::new());
        let _ = fs::remove_dir_all(tmp_dir);
    }

    fn dead_pid() -> u32 {
        (1..4_000_000u32)
            .rev()
            .find(|n| !Path::new(&format!("/proc/{}", n)).exists())
            .expect("a pid that is not alive")
    }

    #[test]
    fn deploy_removes_a_binary_left_by_a_dead_test() {
        let tmp_dir = unique_temp_dir("pr-cli-cmd-test-sweep");
        let rootfs = tmp_dir.join("rootfs");
        fs::create_dir_all(rootfs.join("tmp")).expect("create rootfs tmp");
        let stale = rootfs.join(format!("tmp/pit-{}-ab12", dead_pid()));
        fs::write(&stale, b"old").expect("plant stale binary");

        let guest = deploy_binary(rootfs.to_str().expect("rootfs path")).expect("deploy");

        assert!(fs::symlink_metadata(&stale).is_err(), "stale binary left");
        assert!(rootfs.join(guest.trim_start_matches('/')).is_file());
        let _ = fs::remove_dir_all(tmp_dir);
    }

    #[test]
    fn deploy_keeps_files_it_does_not_own() {
        let tmp_dir = unique_temp_dir("pr-cli-cmd-test-sweep-keep");
        let rootfs = tmp_dir.join("rootfs");
        let tmp = rootfs.join("tmp");
        fs::create_dir_all(&tmp).expect("create rootfs tmp");
        let dead = dead_pid();
        let live = tmp.join(format!("pit-{}-ab12", std::process::id()));
        let git_home = tmp.join("pit-git-home-1");
        let odd = tmp.join("pit-12-xyz");
        let upper = tmp.join(format!("pit-{}-AB", dead));
        let dir = tmp.join(format!("pit-{}-cd", dead));
        for file in [&live, &git_home, &odd, &upper] {
            fs::write(file, b"keep").expect("plant file");
        }
        fs::create_dir(&dir).expect("plant dir");
        let victim = tmp_dir.join("victim");
        fs::write(&victim, b"keep").expect("write victim");
        let link = tmp.join(format!("pit-{}-ab", dead));
        std::os::unix::fs::symlink(&victim, &link).expect("plant symlink");

        deploy_binary(rootfs.to_str().expect("rootfs path")).expect("deploy");

        for kept in [&live, &git_home, &odd, &upper, &dir] {
            assert!(fs::symlink_metadata(kept).is_ok(), "{}", kept.display());
        }
        assert_eq!(fs::read_link(&link).expect("still a symlink"), victim);
        assert_eq!(fs::read(&victim).expect("read victim"), b"keep");
        let _ = fs::remove_dir_all(tmp_dir);
    }

    #[test]
    fn deploy_binary_picks_a_new_name_each_time() {
        let tmp_dir = unique_temp_dir("pr-cli-cmd-test-deploy-names");
        let rootfs = tmp_dir.join("rootfs");
        fs::create_dir_all(rootfs.join("tmp")).expect("create rootfs tmp");
        let rootfs = rootfs.to_str().expect("rootfs path");

        let first = deploy_binary(rootfs);
        let second = deploy_binary(rootfs);

        let _ = fs::remove_dir_all(&tmp_dir);
        let (first, second) = (first.expect("first"), second.expect("second"));
        assert_ne!(first, second);
        let prefix = format!("/tmp/pit-{}-", std::process::id());
        assert!(first.starts_with(&prefix), "{}", first);
        assert!(second.starts_with(&prefix), "{}", second);
    }

    #[test]
    fn test_processes_start_from_a_clean_environment() {
        let _guard = env_lock().lock().expect("lock env");
        std::env::set_var("PR_CLI_TEST_LEAK", "leaked");
        let output = proot_process(Path::new("/usr/bin/env"), Vec::new()).output();
        std::env::remove_var("PR_CLI_TEST_LEAK");
        let printed = String::from_utf8_lossy(&output.expect("run env").stdout).into_owned();
        let lines: Vec<&str> = printed.lines().collect();
        assert!(!printed.contains("PR_CLI_TEST_LEAK"), "{}", printed);
        assert!(lines.contains(&"PROOT_NO_SECCOMP=1"), "{}", printed);
        assert!(lines.contains(&"HOME=/root"), "{}", printed);
    }

    #[test]
    fn streaming_reads_stderr_while_stdout_is_open() {
        let mut command = Command::new("/bin/sh");
        command.args([
            "-c",
            "yes 0123456789abcdef0123456789abcdef | head -c 204800 >&2; echo done",
        ]);
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(stream_output(command));
        });
        let result = rx
            .recv_timeout(std::time::Duration::from_secs(20))
            .expect("streaming blocked on a full stderr pipe");
        assert_eq!(result, Ok(()));
    }

    #[test]
    fn command_test_rejects_unknown_suite_early() {
        let _guard = env_lock().lock().expect("lock env");
        let tmp_dir = unique_temp_dir("pr-cli-cmd-test-unknown-suite");
        let prefix = tmp_dir.join("usr");
        let legacy_rootfs = prefix.join("var/lib/pr/installed-rootfs/debian");
        fs::create_dir_all(&legacy_rootfs).expect("create installed rootfs");
        std::env::set_var("APP_PREFIX", prefix.to_string_lossy().to_string());

        let err = command_test("debian", Some("unknown-suite"), false)
            .expect_err("must reject unknown suite");
        assert!(err.contains("unknown suite"));

        std::env::remove_var("APP_PREFIX");
        let _ = fs::remove_dir_all(tmp_dir);
    }

    #[test]
    fn command_test_refuses_a_container_held_exclusive() {
        let _guard = env_lock().lock().expect("lock env");
        let tmp_dir = unique_temp_dir("pr-cli-cmd-test-busy");
        let prefix = tmp_dir.join("usr");
        let legacy_rootfs = prefix.join("var/lib/pr/installed-rootfs/debian");
        fs::create_dir_all(&legacy_rootfs).expect("create installed rootfs");
        std::env::set_var("APP_PREFIX", prefix.to_string_lossy().to_string());

        let held = crate::install_marker::ContainerLock::exclusive(&legacy_rootfs, "debian")
            .expect("exclusive")
            .expect("held");
        assert_eq!(
            command_test("debian", Some("unknown-suite"), false),
            Err("busy".to_string())
        );
        drop(held);

        std::env::remove_var("APP_PREFIX");
        let _ = fs::remove_dir_all(tmp_dir);
    }

    #[test]
    fn parse_tap_handles_entries_without_test_name() {
        let tap = "ok 1\nnot ok 2\n";
        let result = parse_tap(tap);
        assert_eq!(result.passed, 1);
        assert_eq!(result.failed, 1);
        assert_eq!(result.failures, vec!["".to_string()]);
    }

    #[test]
    fn detect_package_manager_prefers_sbin_locations_for_apk() {
        let tmp_dir = unique_temp_dir("pr-cli-cmd-test-apk-sbin");
        let rootfs = tmp_dir.join("rootfs");
        fs::create_dir_all(rootfs.join("usr/sbin")).expect("create usr/sbin");

        fs::write(rootfs.join("usr/sbin/apk"), b"").expect("write usr/sbin/apk");
        assert_eq!(
            detect_package_manager(rootfs.to_str().expect("rootfs path")).expect("find apk"),
            "apk"
        );

        let _ = fs::remove_dir_all(tmp_dir);
    }

    #[test]
    fn install_tools_rejects_unknown_package_manager() {
        let err = install_tools("/tmp/irrelevant", "unknown").expect_err("must fail");
        assert!(err.contains("unknown package manager"));
    }

    #[test]
    fn run_proot_command_and_streaming_report_spawn_failures() {
        let err = run_proot_command("/", "echo hi", false).expect_err("spawn should fail");
        assert!(err.contains("proot exec"));

        let err = run_proot_streaming("/", "echo hi").expect_err("spawn should fail");
        assert!(err.contains("proot spawn"));
    }

    #[test]
    fn command_test_returns_not_installed_when_rootfs_missing() {
        let _guard = env_lock().lock().expect("lock env");
        let tmp_dir = unique_temp_dir("pr-cli-cmd-test-not-installed");
        let prefix = tmp_dir.join("usr");
        fs::create_dir_all(&prefix).expect("create prefix");
        std::env::set_var("APP_PREFIX", prefix.to_string_lossy().to_string());

        let err = command_test("debian", None, false).expect_err("must fail");
        assert_eq!(err, "not installed");

        std::env::remove_var("APP_PREFIX");
        let _ = fs::remove_dir_all(tmp_dir);
    }

    #[test]
    fn command_test_returns_not_installed_when_rootfs_path_is_file() {
        let _guard = env_lock().lock().expect("lock env");
        let tmp_dir = unique_temp_dir("pr-cli-cmd-test-rootfs-file");
        let prefix = tmp_dir.join("usr");
        let rootfs_file = prefix.join("var/lib/pr/installed-rootfs/debian");
        fs::create_dir_all(rootfs_file.parent().expect("parent")).expect("create parent");
        fs::write(&rootfs_file, b"not a directory").expect("write file");
        std::env::set_var("APP_PREFIX", prefix.to_string_lossy().to_string());

        let err = command_test("debian", None, false).expect_err("must fail");
        assert_eq!(err, "not installed");

        std::env::remove_var("APP_PREFIX");
        let _ = fs::remove_dir_all(tmp_dir);
    }
}
