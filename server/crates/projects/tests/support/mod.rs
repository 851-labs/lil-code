//! A synthetic history without user configuration, hooks, signing or network.
use lil_code_projects::{Checkout, identity};
use std::{
    fs,
    path::PathBuf,
    process::{Command, Stdio},
};
use tempfile::TempDir;

pub(super) struct Repo {
    _temp: TempDir,
    pub(super) path: PathBuf,
    pub(super) root: Checkout,
}

impl Repo {
    pub(super) fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().canonicalize().unwrap().join("source");
        fs::create_dir(&path).unwrap();
        let root = Checkout::open(path.clone(), identity(&path).unwrap()).unwrap();
        let repo = Self {
            _temp: temp,
            path,
            root,
        };
        repo.git(&["init", "-q", "--template=", "--initial-branch=main"]);
        fs::write(repo.path.join("draft.txt"), "base\n").unwrap();
        fs::write(repo.path.join(".gitignore"), "ignored\n").unwrap();
        repo.git(&["add", "--", "draft.txt", ".gitignore"]);
        repo.git(&["commit", "-qm", "fixture"]);
        repo
    }

    pub(super) fn git(&self, args: &[&str]) -> String {
        let output = Command::new("/usr/bin/git")
            .current_dir(&self.path)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_ALLOW_PROTOCOL", "")
            .env("GIT_TERMINAL_PROMPT", "0")
            .args([
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "commit.gpgSign=false",
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.invalid",
            ])
            .args(args)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?}");
        String::from_utf8(output.stdout)
            .unwrap()
            .trim_end()
            .to_owned()
    }
}
