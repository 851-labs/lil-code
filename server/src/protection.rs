//! Common exclusions for project files, Git selections and durable reviews.
//! This classifies names and filesystem aliases. It cannot detect a credential
//! pasted into arbitrary source text.
use crate::{
    db::Db,
    error::{Error, Result},
};
use lil_code_protocol::Patch;
use rustix::fs::{AtFlags, FileType, Mode, OFlags, Stat, fstat, open, openat, readlinkat, statat};
use rustix::io::Errno;
use std::{fs::File, io::Read, os::unix::fs::MetadataExt, path::Path};
use zeroize::Zeroizing;

/// Pure path policy, including paths received in historical or signed patches.
/// Git still supports ordinary project dotfiles such as .gitignore and .github.
pub(crate) fn sensitive(path: &str) -> bool {
    path.len() > 4096
        || path.split('/').any(|component| {
            if component.is_empty() || component.len() > 255 || component.contains(['\0', '\\']) {
                return true;
            }
            // Include common case/ignorable-character aliases on Apple volumes.
            let folded = component
                .trim()
                .chars()
                .filter(|c| c.is_ascii() || c.is_alphanumeric())
                .collect::<String>()
                .to_lowercase();
            let name = folded.trim_start_matches('.');
            if name.is_empty()
                || folded.ends_with(".git")
                || [
                    ".lil-code-",
                    ".lil-restore-",
                    ".lil-save-",
                    ".env",
                    ".auth",
                    ".session",
                ]
                .iter()
                .any(|p| folded.starts_with(p))
                || matches!(
                    folded.as_str(),
                    ".git"
                        | ".svn"
                        | ".hg"
                        | ".ssh"
                        | ".aws"
                        | ".kube"
                        | ".docker"
                        | ".azure"
                        | ".config"
                        | ".gnupg"
                        | ".codex"
                        | ".claude"
                        | ".opencode"
                        | ".lil-code"
                        | ".pypirc"
                        | ".npmrc"
                        | ".netrc"
                        | ".gitconfig"
                )
                || ["id_rsa", "id_dsa", "id_ecdsa", "id_ed25519"]
                    .iter()
                    .any(|p| name.starts_with(p))
            {
                return true;
            }
            // Ordinary source (auth.rs, token.ts) is common in coding
            // projects. A source extension never exempts a hidden store.
            if !folded.starts_with('.')
                && name.rsplit_once('.').is_some_and(|(_, ext)| {
                    matches!(
                        ext,
                        "rs" | "go"
                            | "py"
                            | "swift"
                            | "m"
                            | "ts"
                            | "tsx"
                            | "js"
                            | "jsx"
                            | "c"
                            | "cc"
                            | "cpp"
                            | "h"
                            | "hpp"
                            | "java"
                            | "kt"
                            | "rb"
                            | "cs"
                            | "ex"
                            | "exs"
                            | "scala"
                            | "php"
                            | "zig"
                            | "sh"
                            | "lua"
                            | "html"
                            | "css"
                            | "vue"
                            | "svelte"
                    )
                })
            {
                return false;
            }
            let stem = name.split('.').next().unwrap_or_default();
            matches!(
                stem,
                "authorized_keys"
                    | "auth"
                    | "oauth"
                    | "session"
                    | "sessions"
                    | "kubeconfig"
                    | "service_account"
                    | "service-account"
                    | "netrc"
                    | "npmrc"
                    | "git-credentials"
                    | "passwd"
                    | "shadow"
                    | "keychain"
                    | "keyring"
                    | "cookies"
            ) || name.split(['.', '-', '_']).any(|word| {
                matches!(
                    word,
                    "env"
                        | "auth"
                        | "oauth"
                        | "session"
                        | "sessions"
                        | "accesstoken"
                        | "refreshtoken"
                        | "passphrase"
                        | "credential"
                        | "credentials"
                        | "secret"
                        | "secrets"
                        | "password"
                        | "passwords"
                        | "apikey"
                        | "privatekey"
                        | "token"
                        | "tokens"
                        | "key"
                        | "pem"
                        | "p12"
                        | "pfx"
                        | "p8"
                        | "jks"
                        | "keychain"
                        | "kdbx"
                        | "sqlite"
                        | "sqlite3"
                        | "keystore"
                        | "ovpn"
                )
            }) || name
                .split('.')
                .skip(1)
                .any(|ext| matches!(ext, "db" | "db-wal" | "db-shm"))
        })
}

fn refused() -> Error {
    Error::conflict("protected_file", "Review protected paths locally")
}

fn same(a: &Stat, b: &Stat) -> bool {
    a.st_dev == b.st_dev
        && a.st_ino == b.st_ino
        && a.st_mode == b.st_mode
        && a.st_size == b.st_size
        && a.st_nlink == b.st_nlink
        && a.st_ctime == b.st_ctime
        && a.st_ctime_nsec == b.st_ctime_nsec
}

/// A deleted file can appear in a diff. A final symlink is always treated as
/// link text. Never open any link or use a symlinked directory for traversal.
pub(crate) struct Checked<'a> {
    root: &'a Path,
    path: &'a str,
    parent: File,
    directories: Vec<Stat>,
    stat: Option<Stat>,
}

const READ: OFlags = OFlags::RDONLY
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC)
    .union(OFlags::NONBLOCK)
    .union(OFlags::NOCTTY);

impl<'a> Checked<'a> {
    pub(crate) fn new(root: &'a Path, path: &'a str) -> Result<Self> {
        if sensitive(path) {
            return Err(refused());
        }
        let flags = READ | OFlags::DIRECTORY;
        let mut parent = File::from(open(root, flags, Mode::empty()).map_err(|_| refused())?);
        let root_stat = fstat(&parent).map_err(|_| refused())?;
        let device = root_stat.st_dev;
        let mut directories = vec![root_stat];
        let mut parts = path.split('/').peekable();
        let mut stat = None;
        while let Some(part) = parts.next() {
            let current = match statat(&parent, part, AtFlags::SYMLINK_NOFOLLOW) {
                Err(Errno::NOENT) => break,
                Ok(s) if s.st_dev == device => s,
                _ => return Err(refused()),
            };
            let kind = FileType::from_raw_mode(current.st_mode);
            if parts.peek().is_some() {
                if kind != FileType::Directory {
                    return Err(refused());
                }
                parent =
                    File::from(openat(&parent, part, flags, Mode::empty()).map_err(|_| refused())?);
                if !same(&current, &fstat(&parent).map_err(|_| refused())?) {
                    return Err(refused());
                }
                directories.push(current);
            } else if matches!(kind, FileType::RegularFile | FileType::Symlink)
                && current.st_nlink == 1
            {
                stat = Some(current);
            } else {
                return Err(refused());
            }
        }
        Ok(Self {
            root,
            path,
            parent,
            directories,
            stat,
        })
    }

    pub(crate) fn recheck(&self) -> Result<()> {
        let now = Self::new(self.root, self.path)?;
        // Replacing and restoring a parent can leave the final inode intact.
        // Check directory change times as well before releasing a Git diff.
        if self.directories.len() != now.directories.len()
            || self
                .directories
                .iter()
                .zip(&now.directories)
                .any(|(a, b)| !same(a, b))
        {
            return Err(refused());
        }
        match (&self.stat, &now.stat) {
            (None, None) => Ok(()),
            (Some(a), Some(b)) if same(a, b) => Ok(()),
            _ => Err(refused()),
        }
    }

    pub(crate) fn length(&self) -> u64 {
        self.stat.as_ref().map_or(0, |s| s.st_size as u64)
    }

    /// Snapshot the exact bytes through a no-follow descriptor. Staging passes
    /// these bytes to Git over stdin instead of letting it reopen a mutable path.
    pub(crate) fn read(&self, limit: u64) -> Result<Option<Contents>> {
        let Some(stat) = &self.stat else {
            return Ok(None);
        };
        if self.length() > limit {
            return Err(refused());
        }
        let name = self.path.rsplit('/').next().ok_or_else(refused)?;
        let mut bytes = Zeroizing::new(Vec::new());
        let mode = if FileType::from_raw_mode(stat.st_mode) == FileType::Symlink {
            let link = readlinkat(&self.parent, name, Vec::new()).map_err(|_| refused())?;
            bytes.extend_from_slice(link.to_bytes());
            "120000"
        } else {
            let file =
                File::from(openat(&self.parent, name, READ, Mode::empty()).map_err(|_| refused())?);
            if !same(stat, &fstat(&file).map_err(|_| refused())?) {
                return Err(refused());
            }
            (&file)
                .take(self.length() + 1)
                .read_to_end(&mut bytes)
                .map_err(|_| refused())?;
            if !same(stat, &fstat(&file).map_err(|_| refused())?) {
                return Err(refused());
            }
            if stat.st_mode & 0o100 != 0 {
                "100755"
            } else {
                "100644"
            }
        };
        if bytes.len() as u64 != self.length() {
            return Err(refused());
        }
        self.recheck()?;
        Ok(Some(Contents { mode, bytes }))
    }
}

pub(crate) struct Contents {
    pub(crate) mode: &'static str,
    pub(crate) bytes: Zeroizing<Vec<u8>>,
}

pub(crate) fn safe_patch(db: &Db, patch: &Patch) -> Result<bool> {
    // Signed history can outlive a checkout or be forwarded by a device
    // that never had it. Do not resolve a remote author's paths locally.
    let mut root = None;
    if patch.owner_id == db.id()
        && let Some(path) = db.local::<String>("checkout", &patch.thread_id)?
    {
        match Path::new(&path).symlink_metadata() {
            Ok(m)
                if m.is_dir()
                    && db.local("checkoutIdentity", &patch.thread_id)?
                        == Some((m.dev(), m.ino())) =>
            {
                root = Some(path)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            _ => return Ok(false),
        }
    }
    let mut paths = patch
        .files
        .iter()
        .map(|f| &f.path)
        .chain(&patch.preexisting);
    Ok(paths.all(|p| match &root {
        Some(folder) => Checked::new(Path::new(folder), p).is_ok(),
        None => !sensitive(p),
    }))
}

pub(crate) fn unavailable(patch: &Patch) -> Patch {
    Patch {
        thread_id: patch.thread_id.clone(),
        turn_id: patch.turn_id.clone(),
        owner_id: patch.owner_id.clone(),
        files: vec![],
        preexisting: vec![],
        available: false,
        omitted: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn nested_sensitive_names_and_recovery_backups_are_private() {
        for path in [
            ".ENV.production",
            "a/.codex/auth.json",
            ".claude/sessions/a",
            ".aws/config",
            ".session.backup",
            "sub/access_token.json",
            "data/.lil-code-abcd",
            ".lil-restore-1234",
            "backup.ID.PEM",
            "private_key.txt",
            "service-account.json",
            ".git-credentials",
            "nested/.npmrc",
            "id_ed25519.bak",
            "login.keychain-db",
            "cache.sqlite-wal",
            "a/cr\u{200b}edentials.json",
            "../data",
            "/absolute",
            "nested/.git/config",
        ] {
            assert!(sensitive(path), "{path}");
        }
        for path in [
            ".gitignore",
            ".github/workflows/check.yml",
            "README.md",
            "src/db.rs",
            "src/auth.rs",
            "src/token.ts",
            "例.txt",
        ] {
            assert!(!sensitive(path), "{path}");
        }
    }
    #[test]
    fn changed_aliases_are_rejected_before_read_and_after_diff() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let path = root.join("source");
        let sibling = root.join("alias");
        fs::write(&path, "safe").unwrap();
        let before = Checked::new(root, "source").unwrap();
        fs::hard_link(&path, &sibling).unwrap();
        assert!(before.read(100).is_err());
        assert!(before.recheck().is_err());
        assert!(Checked::new(root, "source").is_err());
        fs::remove_file(&sibling).unwrap();
        let before = Checked::new(root, "source").unwrap();
        fs::rename(&path, &sibling).unwrap();
        fs::create_dir(&path).unwrap();
        assert!(before.read(100).is_err());
        assert!(before.recheck().is_err());
    }
}
