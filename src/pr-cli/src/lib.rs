pub mod backup;
pub mod catalog;
pub mod cmd_test;
pub mod color;
pub mod commands_extra;
pub mod guest_path;
pub mod inspect_install;
pub mod install;
pub mod install_marker;
pub mod install_model;
pub mod launch;
pub mod lease;
pub mod login;
pub mod oci;
pub mod plugin;
pub mod shared;
pub mod source_parse;
#[cfg(test)]
pub(crate) mod test_http;

pub use install_model::{InstallDescriptor, InstallSource, InstallSourceKind};
pub use oci::{
    normalize_architecture, oci_architecture_name, project_architecture_name,
    select_manifest_descriptor, NormalizedArchitecture, OciDescriptor, OciImageIndex, OciManifest,
    OciPlatform,
};
pub use source_parse::{InstallSourceInput, InstallSourceInputKind};
