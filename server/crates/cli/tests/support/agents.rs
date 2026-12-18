//! Reuse the same offline peers as the standalone adapter tests.
use std::path::{Path, PathBuf};

pub(super) fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .with_file_name("agents")
        .join("tests/fixtures")
        .join(name)
}
