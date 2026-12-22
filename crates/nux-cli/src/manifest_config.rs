//! Disk loader for optional `nux.toml` project manifests, delegating strict
//! parsing to [`primer_folder::project_config`].

use std::fs;
use std::io::Read as _;
use std::path::Path;

pub(crate) use primer_folder::project_config::{
    DependencySpec, MANIFEST_FILE_NAME, MAX_BUNDLE_VERSION, MAX_CONFIG_BYTES, ProjectConfig,
    ProjectKind, TargetPlatform, parse_project_config,
};

use crate::said::{self, Said};

/// Loads and strictly parses `<folder>/nux.toml` if present.
/// Returns `Ok(None)` when `nux.toml` does not exist.
pub(crate) fn load_project_config(folder: &Path) -> Result<Option<ProjectConfig>, Said> {
    let path = folder.join(MANIFEST_FILE_NAME);
    let meta = match fs::symlink_metadata(&path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(Said::about(
                &said::UNREADABLE,
                MANIFEST_FILE_NAME.to_owned(),
                format!("cannot stat `{MANIFEST_FILE_NAME}`: {error}"),
            ));
        }
    };
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err(Said::about(
            &said::UNREADABLE,
            MANIFEST_FILE_NAME.to_owned(),
            format!("`{MANIFEST_FILE_NAME}` must be a regular file (not a symlink or directory)"),
        ));
    }
    if meta.len() > MAX_CONFIG_BYTES as u64 {
        return Err(Said::about(
            &said::BAD_VALUE,
            MANIFEST_FILE_NAME.to_owned(),
            format!("`{MANIFEST_FILE_NAME}` exceeds {MAX_CONFIG_BYTES} bytes"),
        ));
    }
    let file = fs::File::open(&path).map_err(|error| {
        Said::about(
            &said::UNREADABLE,
            MANIFEST_FILE_NAME.to_owned(),
            format!("cannot read `{MANIFEST_FILE_NAME}`: {error}"),
        )
    })?;
    let mut raw = Vec::new();
    let cap = (MAX_CONFIG_BYTES as u64).saturating_add(1);
    file.take(cap).read_to_end(&mut raw).map_err(|error| {
        Said::about(
            &said::UNREADABLE,
            MANIFEST_FILE_NAME.to_owned(),
            format!("cannot read `{MANIFEST_FILE_NAME}`: {error}"),
        )
    })?;
    if raw.len() > MAX_CONFIG_BYTES {
        return Err(Said::about(
            &said::BAD_VALUE,
            MANIFEST_FILE_NAME.to_owned(),
            format!("`{MANIFEST_FILE_NAME}` exceeds {MAX_CONFIG_BYTES} bytes"),
        ));
    }
    let text = std::str::from_utf8(&raw).map_err(|_| {
        Said::about(
            &said::NOT_TEXT,
            MANIFEST_FILE_NAME.to_owned(),
            format!("`{MANIFEST_FILE_NAME}` is not valid UTF-8"),
        )
    })?;
    parse_project_config(text)
        .map(Some)
        .map_err(|msg| Said::about(&said::BAD_VALUE, MANIFEST_FILE_NAME.to_owned(), msg))
}
