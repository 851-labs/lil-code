//! Online and offline discovery share the compiled route metadata.

use super::{
    Call, MAX_BODY,
    registry::{METHODS, Route, method_by_name},
};
use crate::error::Result;
use lil_code_protocol::{Catalog, Describe, Description, Empty, Hello, Info};
use serde::Serialize;

const VERSION: u8 = 1;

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
        version: VERSION,
        methods: catalog().methods,
        descriptions: METHODS.iter().map(Route::describe).collect(),
    }
}

fn catalog() -> Catalog {
    Catalog {
        methods: METHODS.iter().map(|method| method.info.clone()).collect(),
    }
}

impl Call<'_> {
    pub(super) fn hello(&self, _: Empty) -> Result<Hello> {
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
        if self.app.net.is_some() {
            capabilities.push("directSync".into());
            capabilities.push("remoteCommands".into())
        }
        Ok(Hello {
            version: VERSION,
            device_id: self.db.id(),
            max_request_bytes: MAX_BODY,
            capabilities,
        })
    }

    pub(super) fn catalog(&self, _: Empty) -> Result<Catalog> {
        Ok(catalog())
    }

    pub(super) fn describe(&self, p: Describe) -> Result<Description> {
        Ok(method_by_name(&p.method)?.describe())
    }
}
