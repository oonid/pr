use pr_cli::install_marker::{marker_path, InstallMarker};
use serde_json::{json, Value};
use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::PathBuf;
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

struct InstallFixture {
    prefix: PathBuf,
}

impl InstallFixture {
    fn new() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time")
            .as_nanos();
        let prefix =
            std::env::temp_dir().join(format!("pr-cli-inspect-{}-{}", std::process::id(), nanos));
        fs::create_dir(&prefix).expect("create test prefix");
        Self { prefix }
    }

    fn containers(&self) -> PathBuf {
        self.prefix.join("var/lib/pr/containers")
    }

    fn legacy(&self) -> PathBuf {
        self.prefix.join("var/lib/pr/installed-rootfs")
    }

    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_pr-cli"));
        command.env("APP_PREFIX", &self.prefix);
        command
    }

    fn inspect(&self, alias: &str) -> Output {
        self.command()
            .args(["inspect-install", alias, "--json"])
            .output()
            .expect("inspect-install")
    }
}

impl Drop for InstallFixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.prefix);
    }
}

fn one_json_line(output: Output, code: i32) -> Value {
    assert_eq!(
        output.status.code(),
        Some(code),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty(), "{:?}", output.stderr);
    let stdout = String::from_utf8(output.stdout).expect("UTF-8 stdout");
    assert_eq!(stdout.lines().count(), 1, "{stdout:?}");
    serde_json::from_str(&stdout).expect("JSON")
}

fn expected_state(alias: &str, state: &str, source: Option<&str>) -> Value {
    json!({
        "schema": 1,
        "alias": alias,
        "state": state,
        "source": source,
        "reference": null,
        "architecture": null,
        "provenance": null,
    })
}

fn inspection_failed() -> Value {
    json!({"schema": 1, "error": {"code": "INSTALL_INSPECTION_FAILED"}})
}

#[test]
fn inspect_install_stdout_schema_v1() {
    let fixture = InstallFixture::new();
    assert_eq!(
        one_json_line(fixture.inspect("box"), 0),
        expected_state("box", "absent", None)
    );

    let container = fixture.containers().join("box");
    fs::create_dir_all(&container).expect("create container");
    assert_eq!(
        one_json_line(fixture.inspect("box"), 0),
        expected_state("box", "interrupted", Some("oci"))
    );

    fs::create_dir(container.join("rootfs")).expect("create rootfs");
    let provenance = json!({
        "manifest_digest": format!("sha256:{}", "a".repeat(64)),
        "index_digest": format!("sha256:{}", "b".repeat(64)),
        "os": "linux",
        "variant": "v8",
    });
    fs::write(
        container.join("manifest.json"),
        json!({
            "install_name": "original-alias",
            "source_kind": "oci-image",
            "original_source_reference": "box:latest",
            "normalized_source_reference": "registry-1.docker.io/library/box:latest",
            "selected_architecture": "arm64",
            "created_at": 1,
            "provenance": provenance,
        })
        .to_string(),
    )
    .expect("write OCI record");

    let mut ready = expected_state("box", "ready", Some("oci"));
    ready["reference"] = json!("registry-1.docker.io/library/box:latest");
    ready["architecture"] = json!("arm64");
    ready["provenance"] = provenance;
    assert_eq!(one_json_line(fixture.inspect("box"), 0), ready);
}

#[test]
fn inspect_install_rejects_invalid_alias_before_lookup() {
    let fixture = InstallFixture::new();
    fs::write(fixture.prefix.join("var"), "").expect("plant invalid store");
    assert_eq!(
        one_json_line(fixture.inspect("box"), 1),
        inspection_failed()
    );
    assert_eq!(
        one_json_line(fixture.inspect("../box"), 1),
        json!({"schema": 1, "error": {"code": "INVALID_ALIAS"}})
    );
}

#[test]
fn inspect_install_requires_json_flag() {
    let fixture = InstallFixture::new();
    let output = fixture
        .command()
        .args(["inspect-install", "box"])
        .output()
        .expect("inspect-install");
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("--json"));
}

#[test]
fn inspect_marker_only_distinguishes_active_and_stale() {
    let fixture = InstallFixture::new();
    let parent = fixture.containers();
    let marker = InstallMarker::claim(&parent, "box").expect("claim marker");
    assert_eq!(
        one_json_line(fixture.inspect("box"), 0),
        expected_state("box", "busy", Some("oci"))
    );
    drop(marker);
    assert_eq!(
        one_json_line(fixture.inspect("box"), 0),
        expected_state("box", "interrupted", Some("oci"))
    );
    assert!(marker_path(&parent, "box").is_file());
}

#[test]
fn inspect_legacy_root_without_provenance_is_ready() {
    let fixture = InstallFixture::new();
    fs::create_dir_all(fixture.legacy().join("box")).expect("create legacy root");
    assert_eq!(
        one_json_line(fixture.inspect("box"), 0),
        expected_state("box", "ready", Some("legacy"))
    );
}

#[test]
fn inspect_corrupt_record_is_error() {
    let fixture = InstallFixture::new();
    let container = fixture.containers().join("box");
    fs::create_dir_all(container.join("rootfs")).expect("create rootfs");
    fs::write(container.join("manifest.json"), "{").expect("write corrupt record");
    assert_eq!(
        one_json_line(fixture.inspect("box"), 1),
        inspection_failed()
    );
}

#[test]
fn inspect_alias_in_both_layouts_is_error() {
    let fixture = InstallFixture::new();
    fs::create_dir_all(fixture.legacy().join("box")).expect("create legacy root");
    fs::create_dir_all(fixture.containers().join("box/rootfs")).expect("create OCI rootfs");
    assert_eq!(
        one_json_line(fixture.inspect("box"), 1),
        inspection_failed()
    );
}

#[test]
fn inspect_unreadable_dir_preserves_mode() {
    let fixture = InstallFixture::new();
    let container = fixture.containers().join("box");
    fs::create_dir_all(container.join("rootfs")).expect("create rootfs");
    fs::set_permissions(&container, fs::Permissions::from_mode(0o100)).expect("chmod container");

    let output = fixture.inspect("box");
    let mode = fs::metadata(&container)
        .expect("stat container")
        .permissions()
        .mode();
    fs::set_permissions(&container, fs::Permissions::from_mode(0o700)).expect("restore mode");

    assert_eq!(mode & 0o777, 0o100);
    assert_eq!(one_json_line(output, 1), inspection_failed());
}

#[test]
fn inspect_does_not_follow_record_or_marker_symlinks() {
    let fixture = InstallFixture::new();
    let container = fixture.containers().join("box");
    fs::create_dir_all(container.join("rootfs")).expect("create rootfs");
    let path = container.join("manifest.json");
    symlink("missing", &path).expect("link record");
    assert_eq!(
        one_json_line(fixture.inspect("box"), 1),
        inspection_failed()
    );
    fs::remove_file(path).expect("remove record link");

    symlink("missing", marker_path(&fixture.containers(), "box")).expect("link marker");
    assert_eq!(
        one_json_line(fixture.inspect("box"), 1),
        inspection_failed()
    );
}
