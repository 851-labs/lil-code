//! Static sandbox-exec fragments. File paths are supplied separately as
//! named parameters so the profile never interpolates a caller's text.
use crate::{Checkout, ClaudeLogin, Launch, Network};

pub(super) fn profile(launch: Launch) -> String {
    let mut policy = String::from(BASE);
    if launch.checkout() == Checkout::Edit {
        policy.push_str(EDIT);
    }
    match launch {
        Launch::Codex { .. } => policy.push_str(CODEX_PREFERENCES),
        Launch::Claude(ClaudeLogin::Keychain) => policy.push_str(CLAUDE_KEYCHAIN),
        Launch::OpenCode {
            network: Network::Enabled,
            ..
        } => policy.push_str(ACP_LOOPBACK),
        Launch::Inspect
        | Launch::ProjectCommand
        | Launch::Mcp
        | Launch::Gemini { .. }
        | Launch::Antigravity { .. }
        | Launch::Claude(ClaudeLogin::Offline)
        | Launch::OpenCode {
            network: Network::Offline,
            ..
        } => {}
    }
    if launch.network() == Network::Enabled {
        policy.push_str(NETWORK);
    }
    policy
}

// Import only dyld startup rules, avoiding general file and IPC access.
const BASE: &str = r##"
(version 1)
(deny default)
(import "dyld-support.sb")
(allow process-fork)
(allow signal (target self))
(allow sysctl-read)
(allow file-read-metadata
    (path-ancestors (param "HOME"))
    (path-ancestors (param "PROGRAM"))
    (path-ancestors (param "CHECKOUT"))
    (subpath "/opt/homebrew/opt" "/opt/homebrew/Cellar"))
(allow file-read* file-map-executable process-exec
    (subpath "/usr/bin" "/bin" "/usr/lib" "/System/Library")
    (literal (param "PROGRAM"))
    (subpath (param "HOME"))
    (subpath (param "CHECKOUT"))
    (literal "/opt/homebrew/bin/node")
    (regex #"^/opt/homebrew/Cellar/node/[^/]+/bin/node$"))
(allow file-read* file-map-executable
    (regex #"^/opt/homebrew/Cellar/[^/]+/[^/]+/lib/[^/]+\.dylib$"))
(allow file-read*
    (regex #"^/opt/homebrew/etc/openssl(@[0-9\.]+)?/openssl\.cnf$")
    (literal "/private/var/select/sh" "/dev/urandom" "/dev/random" "/dev/null")
    (subpath "/usr/share"))
(allow file-write-data (literal "/dev/null"))
(allow file-write* (subpath (param "HOME")))
"##;

// Protect both directories and worktree pointers, including nested repositories.
const EDIT: &str = r##"
(allow file-write* (subpath (param "CHECKOUT")))
(deny file-write* file-link (regex #"/\.[gG][iI][tT](/|$)"))
"##;

// Codex consults one managed preferences domain during config/read.
const CODEX_PREFERENCES: &str = r#"
(allow file-read-metadata (literal "/etc"))
(allow mach-lookup (global-name "com.apple.cfprefsd.agent" "com.apple.cfprefsd.daemon"))
(allow ipc-posix-shm-read* (ipc-posix-name-prefix "apple.cfprefs."))
(allow user-preference-read (preference-domain "com.openai.codex"))
"#;

// Only the verified native CLI and Apple's security tool may execute here.
const CLAUDE_KEYCHAIN: &str = r#"
(allow mach-lookup (global-name "com.apple.securityd.xpc" "com.apple.SecurityServer" "com.apple.securityd.general"))
(allow file-read* (literal "/private/var/run/systemkeychaincheck.done" (param "LOGIN_DB")))
(deny process-exec (require-not (require-any (literal (param "PROGRAM")) (literal "/usr/bin/security"))))
"#;

// OpenCode ACP starts its own password-protected loopback service.
const ACP_LOOPBACK: &str = r#"
(allow network-bind network-inbound (local tcp "localhost:*"))
"#;

const NETWORK: &str = r#"
(allow file-read-metadata (literal "/var" "/etc"))
(allow network-outbound (remote ip) (literal "/private/var/run/mDNSResponder"))
(allow mach-lookup (global-name "com.apple.dnssd.service" "com.apple.networkd" "com.apple.trustd"))
(allow file-read* (literal "/private/etc/hosts" "/private/etc/resolv.conf" "/private/etc/ssl/cert.pem"))
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_login_adds_only_keychain_and_network_to_read_only_scratch() {
        // Build policy text only. Never open the host's login database.
        assert_eq!(profile(Launch::Claude(ClaudeLogin::Offline)), BASE);
        assert_eq!(
            profile(Launch::Claude(ClaudeLogin::Keychain)),
            [BASE, CLAUDE_KEYCHAIN, NETWORK].concat()
        );
    }

    #[test]
    fn probe_and_mcp_receive_no_provider_permissions() {
        for launch in [Launch::Inspect, Launch::Mcp] {
            assert_eq!(profile(launch), BASE);
        }
    }

    #[test]
    fn folderless_acp_cannot_bind_or_use_the_login_keychain() {
        for network in [Network::Offline, Network::Enabled] {
            let expected = if network == Network::Enabled {
                [BASE, NETWORK].concat()
            } else {
                BASE.to_owned()
            };
            for launch in [Launch::Gemini { network }, Launch::Antigravity { network }] {
                assert_eq!(profile(launch), expected);
            }
        }
    }
}
