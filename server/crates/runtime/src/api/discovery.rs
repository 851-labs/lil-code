//! Online and offline discovery share the compiled route metadata.

use super::{
    MAX_BODY,
    registry::{METHODS, method_by_name},
    route::Route,
};
use crate::error::Result;
use lil_code_protocol::{Catalog, Describe, Description, HTTP_VERSION, Hello, Info};
use serde::Serialize;

/// Offline reference for the methods compiled into this server binary.
/// The entries in both arrays share the order returned by `api.list`.
#[derive(Serialize)]
pub struct ApiReference {
    /// Protocol version, as returned by server.hello.
    pub version: u8,
    /// The complete api.list catalog, in discovery order.
    pub methods: Vec<Info>,
    /// One api.describe entry per catalog method.
    pub descriptions: Vec<Description>,
}

/// Export the same types and examples used by the HTTP handlers, without
/// unlocking a profile, opening a listener or contacting a provider.
pub fn api_reference() -> ApiReference {
    ApiReference {
        version: HTTP_VERSION,
        methods: catalog().methods,
        descriptions: METHODS.iter().map(Route::describe).collect(),
    }
}

pub(super) fn catalog() -> Catalog {
    Catalog {
        methods: METHODS.iter().map(|method| method.info.clone()).collect(),
    }
}

pub(super) fn hello(device_id: String, direct_sync: bool) -> Hello {
    let mut capabilities = vec![
        "sse".into(),
        "newWorktree".into(),
        "approvals".into(),
        "terminals".into(),
        "promptQueue".into(),
        "turnSteer".into(),
        "attachments".into(),
        "interactions".into(),
        "localTasks".into(),
    ];
    if direct_sync {
        capabilities.push("directSync".into());
        capabilities.push("remoteCommands".into());
        capabilities.push("remoteLogin".into());
    }
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    capabilities.extend([
        "codexSubscriptionProjects".into(),
        "claudeSubscriptionProjects".into(),
    ]);
    Hello {
        version: HTTP_VERSION,
        device_id,
        max_request_bytes: MAX_BODY,
        capabilities,
    }
}

pub(super) fn describe(p: Describe) -> Result<Description> {
    Ok(method_by_name(&p.method)?.describe())
}
