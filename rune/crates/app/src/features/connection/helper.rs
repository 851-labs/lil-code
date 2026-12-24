//! Find the `lil-code` program and check launch options before using them.

use lil_rune_core::{Failure, Helper, Launch, ServiceProblem};
use std::{
    ffi::OsString,
    net::SocketAddr,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

/// Where the program came from, in the order they're preferred.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Picked,
    Included,
    Environment,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub path: PathBuf,
    pub source: Source,
}

/// An explicit choice wins. Otherwise use the program shipped beside this app.
fn search(
    picked: Option<&Path>,
    beside: Option<&Path>,
    variable: Option<OsString>,
) -> Option<Found> {
    let found = |path: PathBuf, source| Some(Found { path, source });
    if let Some(path) = picked {
        return found(path.into(), Source::Picked);
    }
    if let Some(path) = beside.map(|dir| dir.join("lil-code"))
        && path.is_file()
    {
        return found(path, Source::Included);
    }
    let path = variable.map(PathBuf::from).filter(|p| p.is_file())?;
    found(path, Source::Environment)
}

/// Blocks. Call it from background work.
pub fn locate(picked: Option<&Path>) -> Result<Found, Failure> {
    let app = std::env::current_exe().and_then(|path| path.canonicalize());
    let beside = app.as_ref().ok().and_then(|path| path.parent());
    search(picked, beside, std::env::var_os("LIL_CODE_HELPER"))
        .ok_or_else(|| ServiceProblem::Helper.into())
}

impl Found {
    pub fn helper(&self) -> Helper {
        Helper(self.path.clone())
    }
}

/// Each tool with its name in the interface.
pub fn tools(launch: &Launch) -> [(&'static str, &Option<PathBuf>); 6] {
    [
        ("Codex", &launch.codex),
        ("Claude Code", &launch.claude),
        ("OpenCode", &launch.opencode),
        ("Gemini", &launch.gemini),
        ("Antigravity", &launch.antigravity),
        ("GitHub CLI", &launch.gh),
    ]
}

/// The server only says that it didn't start, so name the wrong option here.
/// Blocks. Call it from background work.
pub fn check(launch: &Launch) -> Result<(), Failure> {
    for (name, path) in tools(launch) {
        let Some(path) = path else { continue };
        if !path.is_absolute() {
            return Err(Failure::Invalid(format!(
                "Use the full path for {name}, starting with a slash."
            )));
        }
        let runs = path
            .metadata()
            .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0);
        if !runs {
            return Err(Failure::Invalid(format!(
                "There’s no program at the {name} path."
            )));
        }
    }
    if let Some(address) = &launch.peer_bind
        && address.parse::<SocketAddr>().is_err()
    {
        return Err(Failure::Invalid(
            "Use a number address and a port for paired devices, such as 0.0.0.0:4433.".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_included_program_is_used_unless_the_person_picks_one() {
        let dir = tempfile::tempdir().unwrap();
        let (beside, other) = (dir.path().join("lil-code"), dir.path().join("other"));
        std::fs::write(&other, "").unwrap();
        let variable = || Some(other.clone().into_os_string());
        let source =
            |picked, variable| search(picked, Some(dir.path()), variable).map(|found| found.source);
        assert_eq!(source(None, None), None);
        assert_eq!(source(None, variable()), Some(Source::Environment));
        std::fs::write(&beside, "").unwrap();
        assert_eq!(source(None, variable()), Some(Source::Included));
        assert_eq!(source(Some(&*other), variable()), Some(Source::Picked));
    }

    #[test]
    fn a_wrong_option_is_named() {
        let with = |codex: &str| Launch {
            codex: Some(codex.into()),
            ..Launch::default()
        };
        let words = |launch| check(&launch).unwrap_err().to_string();
        assert!(words(with("codex")).contains("full path for Codex"));
        assert!(words(with("/no/such/codex")).contains("no program at the Codex path"));
        assert!(
            words(Launch {
                peer_bind: Some("localhost".into()),
                ..Launch::default()
            })
            .contains("0.0.0.0:4433")
        );
        assert_eq!(check(&with("/bin/sh")), Ok(()));
    }
}
