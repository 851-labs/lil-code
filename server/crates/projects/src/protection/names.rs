//! Pure path policy shared by file browsing, Git, restore and saved patches.
//! Classify each component independently, including intermediate directories.

/// Check every component, including paths in historical or signed patches.
/// Git still supports ordinary project dotfiles such as .gitignore and .github.
pub(crate) fn sensitive(path: &str) -> bool {
    path.len() > 4096 || path.split('/').any(sensitive_component)
}

fn sensitive_component(component: &str) -> bool {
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
    // Apply unconditional exclusions first, including recovery backups and
    // private keys with an ordinary source extension.
    if name.is_empty()
        || folded.ends_with(".git")
        || PRIVATE_PREFIXES.iter().any(|p| folded.starts_with(p))
        || PRIVATE_NAMES.contains(&folded.as_str())
        || KEY_PREFIXES.iter().any(|p| name.starts_with(p))
    {
        return true;
    }

    // Source names such as auth.rs and token.ts are common. This exception
    // only applies to visible names and never exempts a hidden store.
    if !folded.starts_with('.')
        && name
            .rsplit_once('.')
            .is_some_and(|(_, ext)| SOURCE_EXTENSIONS.contains(&ext))
    {
        return false;
    }

    let stem = name.split_once('.').map_or(name, |(stem, _)| stem);
    PRIVATE_STEMS.contains(&stem)
        || name
            .split(['.', '-', '_'])
            .any(|word| PRIVATE_WORDS.contains(&word))
        || name
            .split('.')
            .skip(1)
            .any(|ext| matches!(ext, "db" | "db-wal" | "db-shm"))
}

const PRIVATE_PREFIXES: &[&str] = &[
    ".miso-",
    ".lil-code-",
    ".lil-restore-",
    ".lil-save-",
    ".env",
    ".auth",
    ".session",
];
const PRIVATE_NAMES: &[&str] = &[
    ".git",
    ".svn",
    ".hg",
    ".ssh",
    ".aws",
    ".kube",
    ".docker",
    ".azure",
    ".config",
    ".gnupg",
    ".codex",
    ".claude",
    ".opencode",
    ".gemini",
    ".antigravity",
    ".miso",
    ".lil-code",
    ".pypirc",
    ".npmrc",
    ".netrc",
    ".gitconfig",
];
const KEY_PREFIXES: &[&str] = &["id_rsa", "id_dsa", "id_ecdsa", "id_ed25519"];

const SOURCE_EXTENSIONS: &[&str] = &[
    "rs", "go", "py", "swift", "m", "ts", "tsx", "js", "jsx", "c", "cc", "cpp", "h", "hpp", "java",
    "kt", "rb", "cs", "ex", "exs", "scala", "php", "zig", "sh", "lua", "html", "css", "vue",
    "svelte",
];
const PRIVATE_STEMS: &[&str] = &[
    "authorized_keys",
    "auth",
    "oauth",
    "session",
    "sessions",
    "kubeconfig",
    "service_account",
    "service-account",
    "netrc",
    "npmrc",
    "git-credentials",
    "passwd",
    "shadow",
    "keychain",
    "keyring",
    "cookies",
];
const PRIVATE_WORDS: &[&str] = &[
    "env",
    "auth",
    "oauth",
    "session",
    "sessions",
    "accesstoken",
    "refreshtoken",
    "passphrase",
    "credential",
    "credentials",
    "secret",
    "secrets",
    "password",
    "passwords",
    "apikey",
    "privatekey",
    "token",
    "tokens",
    "key",
    "pem",
    "p12",
    "pfx",
    "p8",
    "jks",
    "keychain",
    "kdbx",
    "sqlite",
    "sqlite3",
    "keystore",
    "ovpn",
];

#[cfg(test)]
mod tests {
    use super::sensitive;

    #[test]
    fn nested_sensitive_names_and_recovery_backups_are_private() {
        for path in [
            ".ENV.production",
            "a/.codex/auth.json",
            ".claude/sessions/a",
            "nested/.GeMini/settings.json",
            ".antigravity/state.js",
            ".aws/config",
            ".session.backup",
            "sub/access_token.json",
            "data/.lil-code-abcd",
            "data/.miso-abcd",
            ".miso/plugins/a.json",
            ".miso-restore-1234",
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
            "src/gemini.rs",
            "antigravity.md",
            "src/token.ts",
            "例.txt",
        ] {
            assert!(!sensitive(path), "{path}");
        }
    }

    #[test]
    fn source_exception_does_not_exempt_private_stores_or_backups() {
        for path in ["auth.rs", "src/secret.js", "src/session.TS"] {
            assert!(!sensitive(path), "{path}");
        }
        for path in [
            ".auth.rs",
            "src/.secret.js",
            ".env.rs",
            "id_rsa.ts",
            ".miso-save-1234.rs",
            ".lil-save-1234.rs",
            "config.db-wal.old",
            "src/auth/file.rs",
        ] {
            assert!(sensitive(path), "{path}");
        }
    }
}
