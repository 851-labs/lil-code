//! The caller selects a purpose. Only account-backed workers may choose
//! their network grant.

/// Checkout access for a worker. The private provider home remains writable.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Checkout {
    /// Read checkout files without changing them.
    ReadOnly,
    /// Allow edits while protecting existing Git metadata.
    Edit,
}

/// Process-wide network access, including any child tools.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Network {
    /// Run without host networking.
    Offline,
    /// Enable networking for this worker and its descendants.
    Enabled,
}

/// Claude always runs with an empty, private, read-only working directory.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ClaudeLogin {
    /// Use an isolated home without networking or a host login.
    Offline,
    /// Permit networking and the login Keychain after verifying the executable.
    #[cfg(target_os = "macos")]
    Keychain,
    /// Give the native Linux binary its own private, refreshable sign-in directory.
    #[cfg(target_os = "linux")]
    Dedicated,
}

/// A sandbox purpose and its permitted grants. The launch selects both the
/// platform policy and the fixed provider argument prefix. Additional command
/// arguments never select a more privileged policy.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Launch {
    /// Offline, read-only metadata probe. The caller appends version or help flags.
    Inspect,
    /// Run a trusted native login in a fresh private home without mounting
    /// any existing credentials, projects or owner configuration.
    #[cfg(target_os = "linux")]
    SignIn,
    /// Offline MCP stdio program. Its working directory is read-only.
    Mcp,
    /// Offline test process. Supply a private disposable source copy as cwd.
    ProjectCommand,
    /// Codex app server using ephemeral credentials.
    Codex {
        /// Permissions for the selected checkout.
        checkout: Checkout,
        /// Process-wide networking.
        network: Network,
    },
    /// OpenCode ACP worker.
    OpenCode {
        /// Permissions for the selected checkout.
        checkout: Checkout,
        /// Process-wide networking.
        network: Network,
    },
    /// Gemini CLI ACP with an empty, private, read-only working directory.
    Gemini {
        /// Process-wide networking.
        network: Network,
    },
    /// Antigravity ACP with an empty, private, read-only working directory.
    Antigravity {
        /// Process-wide networking.
        network: Network,
    },
    /// Restricted Claude sign-in check or text-only prompt.
    Claude(ClaudeLogin),
}

impl Launch {
    pub(super) fn checkout(self) -> Checkout {
        match self {
            Self::Codex { checkout, .. } | Self::OpenCode { checkout, .. } => checkout,
            Self::ProjectCommand => Checkout::Edit,
            #[cfg(target_os = "linux")]
            Self::SignIn => Checkout::ReadOnly,
            Self::Inspect
            | Self::Mcp
            | Self::Claude(_)
            | Self::Gemini { .. }
            | Self::Antigravity { .. } => Checkout::ReadOnly,
        }
    }

    pub(super) fn network(self) -> Network {
        match self {
            Self::Codex { network, .. }
            | Self::OpenCode { network, .. }
            | Self::Gemini { network }
            | Self::Antigravity { network } => network,
            #[cfg(target_os = "macos")]
            Self::Claude(ClaudeLogin::Keychain) => Network::Enabled,
            #[cfg(target_os = "linux")]
            Self::Claude(ClaudeLogin::Dedicated) | Self::SignIn => Network::Enabled,
            Self::Inspect
            | Self::Mcp
            | Self::ProjectCommand
            | Self::Claude(ClaudeLogin::Offline) => Network::Offline,
        }
    }

    pub(super) fn arguments(self) -> &'static [&'static str] {
        match self {
            Self::Inspect | Self::Mcp | Self::ProjectCommand => &[],
            #[cfg(target_os = "linux")]
            Self::SignIn => &[],
            Self::Codex { .. } => &[
                "app-server",
                "-c",
                "cli_auth_credentials_store=\"ephemeral\"",
            ],
            Self::OpenCode { .. } => &["acp"],
            Self::Gemini { .. } => &["--acp"],
            Self::Antigravity { .. } => &["acp", "--disable-telemetry"],
            #[cfg(target_os = "linux")]
            Self::Claude(ClaudeLogin::Dedicated) => &[
                "--restricted",
                "--strict-mcp-config",
                "--setting-sources",
                "",
            ],
            Self::Claude(_) => &["--restricted", "--strict-mcp-config"],
        }
    }
}
