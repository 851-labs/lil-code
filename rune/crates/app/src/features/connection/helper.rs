//! Find the `lil-code` program and check launch options before using them.

use lil_rune_core::{Failure, Helper, Launch, ServiceProblem};
use std::{
    ffi::OsString,
    fs::Metadata,
    net::SocketAddrV4,
    os::unix::fs::{MetadataExt, PermissionsExt},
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

/// The group of a Mac's administrators.
const ADMINISTRATORS: u32 = 80;

/// Where people keep the tools above. Apps opened from the Finder don't get
/// the terminal's `PATH`, so look in the usual folders too.
#[derive(Clone, Debug)]
pub struct Places {
    root: PathBuf,
    home: Option<PathBuf>,
    path: OsString,
}

impl Default for Places {
    fn default() -> Self {
        // Tests must not depend on what this computer has.
        if cfg!(test) {
            return Self::under("/var/empty");
        }
        Self {
            root: "/".into(),
            home: std::env::home_dir(),
            path: std::env::var_os("PATH").unwrap_or_default(),
        }
    }
}

impl Places {
    /// Everything below one folder, as if it were the whole disk.
    pub fn under(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        Self {
            home: Some(root.join("home")),
            path: OsString::new(),
            root,
        }
    }

    /// Look for each of [`tools`] without running anything. Blocks.
    pub fn installed(&self) -> [Option<PathBuf>; 6] {
        let home = |tail: &str| self.home.as_ref().map(|home| home.join(tail));
        let mut folders: Vec<PathBuf> = [
            home(".local/bin"),
            Some(self.root.join("opt/homebrew/bin")),
            Some(self.root.join("usr/local/bin")),
            home(".cargo/bin"),
        ]
        .into_iter()
        .flatten()
        .collect();
        let path = std::env::split_paths(&self.path);
        folders.extend(path.filter(|path| path.is_absolute() && !in_project(path)));
        let bundles = [
            "Applications/Codex.app/Contents/Resources/codex",
            "Applications/ChatGPT.app/Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS/codex",
        ];
        // What Antigravity calls its program isn't settled, so people pick it.
        ["codex", "claude", "opencode", "gemini", "", "gh"].map(|name| {
            if name.is_empty() {
                return None;
            }
            let more: Vec<PathBuf> = match name {
                "codex" => bundles
                    .iter()
                    .flat_map(|tail| [Some(self.root.join(tail)), home(tail)])
                    .flatten()
                    .collect(),
                "opencode" => home(".opencode/bin/opencode").into_iter().collect(),
                _ => vec![],
            };
            let all = folders.iter().map(|folder| folder.join(name)).chain(more);
            all.into_iter().find(|path| trustworthy(path))
        })
    }
}

/// Whether a folder is part of a project, where an agent may write. A hidden
/// folder that is itself a checkout, such as `~/.nvm`, holds tools.
fn in_project(folder: &Path) -> bool {
    let hidden = |path: &Path| {
        let name = path.file_name().unwrap_or_default();
        name.to_string_lossy().starts_with('.')
    };
    folder
        .ancestors()
        .any(|path| path.ends_with("node_modules") || (path.join(".git").exists() && !hidden(path)))
}

/// A program that only this person, an administrator or the system can change
/// or replace. The server asks the same of the file itself.
fn trustworthy(path: &Path) -> bool {
    let me = rustix::process::geteuid().as_raw();
    let ours = |meta: &Metadata| meta.uid() == me || meta.uid() == 0;
    let program = path.metadata().is_ok_and(|meta| {
        let mode = meta.permissions().mode();
        meta.is_file() && mode & 0o111 != 0 && mode & 0o022 == 0 && ours(&meta)
    });
    // Homebrew's folders are open to the Mac's administrators.
    let closed = |folder: &Path| {
        folder.metadata().is_ok_and(|meta| {
            let mode = meta.permissions().mode();
            let shared = mode & 0o002 != 0
                || (mode & 0o020 != 0 && ![0, ADMINISTRATORS].contains(&meta.gid()));
            // In a sticky folder people can only replace what's theirs.
            ours(&meta) && (!shared || mode & 0o1000 != 0)
        })
    };
    let safe = |path: &Path| path.ancestors().skip(1).all(closed);
    // Both the link and what it leads to.
    program && safe(path) && path.canonicalize().is_ok_and(|real| safe(&real))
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
        && !address.parse::<SocketAddrV4>().is_ok_and(|address| {
            let ip = address.ip();
            !ip.is_unspecified() && !ip.is_broadcast() && !ip.is_multicast()
        })
    {
        return Err(Failure::Invalid(
            "For paired devices, use one of this computer’s own network addresses and a port, such as 192.168.1.20:4433.".into(),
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
    fn a_tool_that_others_or_an_agent_could_replace_isnt_offered() {
        let dir = tempfile::tempdir().unwrap();
        let found = |tail: &str, mode: u32| {
            let folder = dir.path().join(tail);
            std::fs::create_dir_all(&folder).unwrap();
            let program = folder.join("codex");
            std::fs::write(&program, "").unwrap();
            std::fs::set_permissions(&program, PermissionsExt::from_mode(0o755)).unwrap();
            std::fs::set_permissions(&folder, PermissionsExt::from_mode(mode)).unwrap();
            let mut places = Places::under(dir.path());
            places.path = folder.into();
            places.installed()[0].is_some()
        };
        for checkout in ["repo", "home/.nvm"] {
            std::fs::create_dir_all(dir.path().join(checkout).join(".git")).unwrap();
        }
        assert!(found("tools", 0o755));
        assert!(!found("open", 0o777));
        assert!(!found("group", 0o775) || rustix::process::getegid().as_raw() == 0);
        assert!(found("home/.nvm/versions/bin", 0o755));
        assert!(!found("repo/bin", 0o755));
        assert!(!found("repo/.venv/bin", 0o755));
        assert!(!found("loose/node_modules/.bin", 0o755));

        // A link in a good place to a program in a bad one.
        let link = dir.path().join("home/.local/bin");
        std::fs::create_dir_all(&link).unwrap();
        std::os::unix::fs::symlink(dir.path().join("open/codex"), link.join("codex")).unwrap();
        assert_eq!(Places::under(dir.path()).installed()[0], None);
    }

    #[test]
    fn installed_tools_are_found_only_where_others_cant_change_them() {
        let dir = tempfile::tempdir().unwrap();
        let put = |tail: &str, mode: u32| {
            let path = dir.path().join(tail);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, "").unwrap();
            std::fs::set_permissions(&path, PermissionsExt::from_mode(mode)).unwrap();
            path
        };
        let mut places = Places::under(dir.path());
        assert_eq!(places.installed(), [const { None }; 6]);
        put("opt/homebrew/bin/codex", 0o777);
        put("home/.local/bin/claude", 0o644);
        let codex = put("Applications/Codex.app/Contents/Resources/codex", 0o755);
        let opencode = put("home/.opencode/bin/opencode", 0o700);
        let gh = put("tools/gh", 0o755);
        assert_eq!(
            places.installed(),
            [Some(codex), None, Some(opencode), None, None, None]
        );
        places.path = dir.path().join("tools").into();
        assert_eq!(places.installed()[5], Some(gh));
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
        let peer = |address: &str| Launch {
            peer_bind: Some(address.into()),
            ..Launch::default()
        };
        // The server refuses all of these without saying which option it was.
        for address in ["localhost", "0.0.0.0:4433", "224.0.0.1:4433", "[::1]:4433"] {
            assert!(words(peer(address)).contains("192.168.1.20:4433"));
        }
        assert_eq!(check(&peer("192.168.1.20:4433")), Ok(()));
        assert_eq!(check(&with("/bin/sh")), Ok(()));
    }
}
