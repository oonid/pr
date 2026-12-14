use std::ffi::CString;
use std::fs::{self, File};
use std::io::{self, BufReader, ErrorKind};
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use serde::Serialize;

use crate::install_marker::{inspect_pending_install, open_at, open_directory, PendingInstall};
use crate::install_model::{OciInstallMetadata, OciInstallProvenance};
use crate::shared::{get_installed_rootfs_dir, get_oci_containers_dir, is_valid_container_name};

const SCHEMA: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Source {
    Legacy,
    Oci,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum State {
    Ready,
    Busy,
    Interrupted,
    Absent,
}

impl From<PendingInstall> for State {
    fn from(pending: PendingInstall) -> Self {
        match pending {
            PendingInstall::InProgress => Self::Busy,
            PendingInstall::Interrupted => Self::Interrupted,
        }
    }
}

#[derive(Serialize)]
pub(crate) struct Inspection<'a> {
    schema: u32,
    alias: &'a str,
    pub(crate) state: State,
    pub(crate) source: Option<Source>,
    reference: Option<String>,
    architecture: Option<String>,
    provenance: Option<OciInstallProvenance>,
}

impl<'a> Inspection<'a> {
    fn new(alias: &'a str, state: State, source: Option<Source>) -> Self {
        Self {
            schema: SCHEMA,
            alias,
            state,
            source,
            reference: None,
            architecture: None,
            provenance: None,
        }
    }
}

pub fn command_inspect_install(alias: &str) -> bool {
    let result = if !is_valid_container_name(alias) {
        Err("INVALID_ALIAS")
    } else {
        inspect_alias(alias).map_err(|_| "INSTALL_INSPECTION_FAILED")
    };

    match result {
        Ok(inspection) => {
            println!("{}", serde_json::json!(inspection));
            true
        }
        Err(code) => {
            println!(
                "{}",
                serde_json::json!({"schema": SCHEMA, "error": {"code": code}})
            );
            false
        }
    }
}

pub(crate) fn inspect_alias(alias: &str) -> io::Result<Inspection<'_>> {
    let legacy = inspect_layout(
        alias,
        Path::new(&get_installed_rootfs_dir()),
        Source::Legacy,
    )?;
    let oci = inspect_layout(alias, Path::new(&get_oci_containers_dir()), Source::Oci)?;

    match (legacy, oci) {
        (Some(_), Some(_)) => Err(io::Error::new(
            ErrorKind::InvalidData,
            "alias is in both install layouts",
        )),
        (Some(inspection), None) | (None, Some(inspection)) => Ok(inspection),
        (None, None) => Ok(Inspection::new(alias, State::Absent, None)),
    }
}

fn inspect_layout<'a>(
    alias: &'a str,
    parent: &Path,
    source: Source,
) -> io::Result<Option<Inspection<'a>>> {
    let parent_dir = match open_directory(parent) {
        Ok(dir) => dir,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let observed = inspect_open_layout(alias, &parent_dir, source);
    let opened = parent_dir.metadata()?;
    let named = fs::symlink_metadata(parent)?;
    if opened.dev() != named.dev() || opened.ino() != named.ino() {
        return Err(io::Error::new(
            ErrorKind::WouldBlock,
            "install layout changed during inspection",
        ));
    }
    observed
}

fn inspect_open_layout<'a>(
    alias: &'a str,
    parent: &File,
    source: Source,
) -> io::Result<Option<Inspection<'a>>> {
    if let Some(pending) = inspect_pending_install(parent, alias)? {
        return Ok(Some(Inspection::new(alias, pending.into(), Some(source))));
    }
    let observed = inspect_materialized(alias, parent, source);
    if let Some(pending) = inspect_pending_install(parent, alias)? {
        return Ok(Some(Inspection::new(alias, pending.into(), Some(source))));
    }
    observed
}

fn inspect_materialized<'a>(
    alias: &'a str,
    parent: &File,
    source: Source,
) -> io::Result<Option<Inspection<'a>>> {
    let leaf =
        CString::new(alias).map_err(|error| io::Error::new(ErrorKind::InvalidInput, error))?;
    let Some(container) = open_at(parent, &leaf, libc::O_DIRECTORY)? else {
        return Ok(None);
    };
    let mut inspection = Inspection::new(alias, State::Ready, Some(source));
    if matches!(source, Source::Oci) {
        if open_at(&container, c"rootfs", libc::O_DIRECTORY)?.is_none() {
            inspection.state = State::Interrupted;
        } else if let Some(file) = open_at(&container, c"manifest.json", libc::O_NONBLOCK)? {
            if !file.metadata()?.is_file() {
                return Err(io::Error::new(
                    ErrorKind::InvalidData,
                    "invalid OCI install record",
                ));
            }
            let metadata: OciInstallMetadata = serde_json::from_reader(BufReader::new(file))?;
            inspection.reference = Some(metadata.normalized_source_reference);
            inspection.architecture = Some(metadata.selected_architecture);
            inspection.provenance = metadata.provenance;
        }
    }
    Ok(Some(inspection))
}
