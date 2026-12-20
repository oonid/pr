use serde_json::Value;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

const FAKE_PROOT: &str = r#"#!/bin/sh
d=${0%/*}
printf '%s\n' "$@" > "$d/args"
env > "$d/env"
for a; do
  case $a in
    --guest-env-fd=*) fd=${a#--guest-env-fd=} ;;
    --lease-fd=*) lease=${a#--lease-fd=} ;;
  esac
done
cat "/proc/self/fd/$fd" > "$d/guest"
[ -n "$lease" ] && readlink "/proc/self/fd/$lease" > "$d/lease"
exit 7
"#;

static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

struct Fixture {
    base: PathBuf,
    _serial: std::sync::MutexGuard<'static, ()>,
}

impl Fixture {
    fn new(name: &str) -> Self {
        let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time")
            .as_nanos();
        let base = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "pr-cli-launch-{}-{}-{}",
            name,
            std::process::id(),
            nanos
        ));
        let bin = base.join("bin");
        fs::create_dir_all(&bin).expect("bin dir");
        fs::copy(env!("CARGO_BIN_EXE_pr-cli"), bin.join("pr-cli")).expect("copy pr-cli");
        fs::write(bin.join("libproot.so"), FAKE_PROOT).expect("fake proot");
        fs::set_permissions(bin.join("libproot.so"), fs::Permissions::from_mode(0o755))
            .expect("chmod fake proot");
        fs::create_dir_all(base.join("cache")).expect("cache dir");
        let base = fs::canonicalize(base).expect("canonical base");
        Self {
            base,
            _serial: serial,
        }
    }

    fn bin(&self) -> PathBuf {
        self.base.join("bin")
    }

    fn rootfs(&self, alias: &str) -> PathBuf {
        self.base
            .join("usr/var/lib/pr/containers")
            .join(alias)
            .join("rootfs")
    }

    fn container(&self, alias: &str, config: &str) -> PathBuf {
        let dir = self.base.join("usr/var/lib/pr/containers").join(alias);
        let rootfs = self.rootfs(alias);
        fs::create_dir_all(rootfs.join("bin")).expect("rootfs bin");
        fs::create_dir_all(rootfs.join(".l2s")).expect("l2s store");
        fs::write(
            rootfs.join("bin/tool"),
            elf(pr_cli::guest_path::host_machine()),
        )
        .expect("program");
        fs::set_permissions(rootfs.join("bin/tool"), fs::Permissions::from_mode(0o755))
            .expect("chmod program");
        fs::write(
            dir.join("manifest.json"),
            r#"{"install_name":"box","source_kind":"oci-image","original_source_reference":"box",
            "normalized_source_reference":"registry-1.docker.io/library/box:latest",
            "selected_architecture":"arm64","created_at":1}"#,
        )
        .expect("record");
        fs::write(dir.join("config.json"), config).expect("config");
        rootfs
    }

    fn launch(&self, args: &[&str]) -> Output {
        Command::new(self.bin().join("pr-cli"))
            .arg("launch")
            .args(args)
            .env_clear()
            .env("APP_PREFIX", self.base.join("usr"))
            .env("PROOT_TMP_DIR", self.base.join("cache"))
            .env("PATH", "/usr/bin:/bin")
            .env("SECRET_FROM_THE_APP", "leak")
            .stdin(Stdio::null())
            .output()
            .expect("run pr-cli launch")
    }

    fn read(&self, name: &str) -> Option<Vec<u8>> {
        fs::read(self.bin().join(name)).ok()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn elf(machine: u16) -> Vec<u8> {
    let mut bytes = vec![0u8; 64];
    bytes[..4].copy_from_slice(b"\x7fELF");
    bytes[4] = 2;
    bytes[5] = 1;
    bytes[6] = 1;
    bytes[16..18].copy_from_slice(&2u16.to_le_bytes());
    bytes[18..20].copy_from_slice(&machine.to_le_bytes());
    bytes[54..56].copy_from_slice(&56u16.to_le_bytes());
    bytes
}

fn plan(fixture: &Fixture, args: &[&str]) -> Value {
    let mut all = args.to_vec();
    all.push("--plan");
    let output = fixture.launch(&all);
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: Value = serde_json::from_slice(&output.stdout).expect("plan JSON");
    value["plan"].clone()
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .expect("array")
        .iter()
        .map(|item| item.as_str().expect("string").to_string())
        .collect()
}

const CONFIG: &str = r#"{"config":{"Entrypoint":["/bin/tool"],"Cmd":["a b"],"Env":["A=1"]}}"#;

#[test]
fn launch_starts_proot_with_the_plan_and_only_the_guest_environment_on_a_descriptor() {
    let fixture = Fixture::new("start");
    let rootfs = fixture.container("box", CONFIG);
    let planned = plan(&fixture, &["box", "--env", "B=2"]);

    let output = fixture.launch(&["box", "--env", "B=2"]);

    assert_eq!(
        output.status.code(),
        Some(7),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let args = String::from_utf8(fixture.read("args").expect("proot ran")).expect("args");
    let args: Vec<&str> = args.lines().collect();
    assert!(args[0].starts_with("--lease-fd="), "{:?}", args);
    assert!(args[1].starts_with("--guest-env-fd="), "{:?}", args);
    assert_eq!(args[2..].to_vec(), strings(&planned["proot_args"]));
    let lease = String::from_utf8(fixture.read("lease").expect("lease passed")).expect("lease");
    assert_eq!(
        lease.trim_end(),
        rootfs.parent().expect("container").to_str().expect("path")
    );

    let guest = fixture.read("guest").expect("guest environment");
    let expected: Vec<u8> = strings(&planned["env"])
        .iter()
        .flat_map(|entry| [entry.as_bytes(), b"\0"].concat())
        .collect();
    assert_eq!(guest, expected);
    assert_eq!(
        strings(&planned["env"]),
        [
            "PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin",
            "HOME=/",
            "A=1",
            "B=2",
            "PWD=/"
        ]
    );

    let env = String::from_utf8(fixture.read("env").expect("proot env")).expect("env");
    let mut keys: Vec<&str> = env
        .lines()
        .filter_map(|line| line.split_once('=').map(|(key, _)| key))
        .filter(|key| !matches!(*key, "PWD" | "OLDPWD" | "SHLVL" | "_"))
        .collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "PROOT_L2S_DIR",
            "PROOT_LOADER",
            "PROOT_NO_SECCOMP",
            "PROOT_TMP_DIR",
            "TMPDIR"
        ]
    );
    assert!(env.contains(&format!(
        "PROOT_L2S_DIR={}\n",
        rootfs.join(".l2s").display()
    )));
    assert!(env.contains(&format!(
        "PROOT_LOADER={}\n",
        fixture.bin().join("libproot-loader.so").display()
    )));
    assert!(env.contains(&format!(
        "PROOT_TMP_DIR={}\n",
        fixture.base.join("cache").display()
    )));
    assert!(env.contains("PROOT_NO_SECCOMP=1\n"));
}

#[test]
fn without_an_l2s_store_proot_gets_no_store_setting() {
    let fixture = Fixture::new("nostore");
    let rootfs = fixture.container("box", CONFIG);
    fs::remove_dir(rootfs.join(".l2s")).expect("remove store");

    let output = fixture.launch(&["box"]);

    assert_eq!(output.status.code(), Some(7));
    let env = String::from_utf8(fixture.read("env").expect("proot env")).expect("env");
    assert!(!env.contains("PROOT_L2S_DIR"), "{}", env);
}

#[test]
fn the_shm_kind_creates_the_rootfs_tmp_when_starting_only() {
    let fixture = Fixture::new("shm");
    let rootfs = fixture.container("box", CONFIG);

    plan(&fixture, &["box", "--bind", "shm"]);
    assert!(!rootfs.join("tmp").exists());

    let output = fixture.launch(&["box", "--bind", "shm"]);

    assert_eq!(output.status.code(), Some(7));
    let tmp = fs::metadata(rootfs.join("tmp")).expect("rootfs tmp");
    assert!(tmp.is_dir());
    assert_eq!(tmp.permissions().mode() & 0o7777, 0o1777);
}

#[test]
fn a_failure_found_before_start_never_runs_proot() {
    let fixture = Fixture::new("nostart");
    fixture.container("box", r#"{"config":{"Cmd":["/bin/none"]}}"#);

    let output = fixture.launch(&["box"]);

    assert_eq!(output.status.code(), Some(127));
    assert!(String::from_utf8_lossy(&output.stderr).contains("EXECUTABLE_NOT_FOUND"));
    assert!(fixture.read("args").is_none());
}

#[test]
fn starting_refreshes_a_managed_resolv_conf_and_the_plan_does_not() {
    let fixture = Fixture::new("resolv");
    let rootfs = fixture.container("box", CONFIG);
    fs::create_dir_all(rootfs.join("etc")).expect("etc");
    let managed = "nameserver 8.8.8.8\nnameserver 8.8.4.4\n";
    fs::write(rootfs.join("etc/resolv.conf"), managed).expect("resolv.conf");
    let run = |plan: bool| {
        let mut command = Command::new(fixture.bin().join("pr-cli"));
        command
            .args(["launch", "box"])
            .env_clear()
            .env("APP_PREFIX", fixture.base.join("usr"))
            .env("PROOT_TMP_DIR", fixture.base.join("cache"))
            .env("APP_DNS_SERVERS", "192.0.2.53")
            .stdin(Stdio::null());
        if plan {
            command.arg("--plan");
        }
        command.output().expect("run pr-cli launch")
    };

    assert_eq!(run(true).status.code(), Some(0));
    assert_eq!(
        fs::read_to_string(rootfs.join("etc/resolv.conf")).expect("read"),
        managed
    );
    assert_eq!(run(false).status.code(), Some(7));
    let refreshed = fs::read_to_string(rootfs.join("etc/resolv.conf")).expect("read");
    assert!(refreshed.contains("nameserver 192.0.2.53"), "{}", refreshed);
}
