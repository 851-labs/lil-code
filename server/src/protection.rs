//! Common exclusions for project files, Git selections and durable reviews.
//! This classifies names and filesystem aliases. It cannot detect a credential
//! pasted into arbitrary source text.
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
