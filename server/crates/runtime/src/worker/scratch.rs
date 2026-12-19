//! Offline command copies live only as long as their approval and execution.
//! A hard stop skips TempDir's destructor. Mark the private parent before
//! copying anything so the next owner can recognize an incomplete copy too.
use anyhow::Result;
use std::{
    fs::{self, File, Permissions},
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::Path,
};
use tempfile::TempDir;

const PREFIX: &str = "command-";
const MARKER: &str = ".lil-code-command";

pub(super) fn create(profile: &Path) -> Result<TempDir> {
    let name = format!("{PREFIX}{}", crate::uid());
    let root = tempfile::Builder::new()
        .prefix(&name)
        .rand_bytes(0)
        .permissions(Permissions::from_mode(0o700))
        .tempdir_in(profile)?;
    File::create_new(root.path().join(MARKER))?;
    Ok(root)
}

// Called only with the exclusive profile lock. The worker can write to
// project/ and home/, never to their parent or the marker itself.
pub(crate) fn recover(profile: &Path) -> Result<()> {
    for entry in fs::read_dir(profile)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(id) = name.to_str().and_then(|s| s.strip_prefix(PREFIX)) else {
            continue;
        };
        if !uuid::Uuid::parse_str(id).is_ok_and(|u| u.to_string() == id) {
            continue;
        }
        let root = entry.path();
        if lil_code_sandbox::private_dir(&root).is_err() {
            continue;
        }
        let Ok(marker) = root.join(MARKER).symlink_metadata() else {
            continue;
        };
        if !marker.is_file() || marker.len() != 0 || marker.nlink() != 1 {
            continue;
        }
        // std removes interior symlinks without following them. A damaged
        // test copy should never prevent the rest of a profile from opening.
        if fs::remove_dir_all(root).is_err() {
            eprintln!("Could not remove an abandoned test copy from the profile");
        }
    }
    Ok(())
}
