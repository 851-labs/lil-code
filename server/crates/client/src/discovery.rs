//! Explicit HTTP discovery for one connection and one bearer token.

use crate::{Client, Error, Result};
use lil_code_protocol::{
    Catalog, Empty, Grant, Hello,
    methods::{API_LIST, CLIENT_CURRENT, Method, SERVER_HELLO},
};
use std::collections::HashSet;

/// Snapshot of one server's advertised behavior. Refresh after reconnect or
/// a change of credentials. The server authorizes each operation separately.
pub struct Discovery {
    /// Server identity, HTTP version, request limit and enabled features.
    pub hello: Hello,
    /// Methods this server knows about, including ones the caller cannot use.
    pub catalog: Catalog,
    /// None when an older server cannot report the current grant. Missing
    /// information never implies owner authority.
    pub grant: Option<Grant>,
}

impl Client {
    /// Read hello, the method catalog and, when advertised, the current grant.
    /// An incompatible HTTP major stops discovery before any additional calls.
    pub async fn discover(&self) -> Result<Discovery> {
        let hello = self.request(SERVER_HELLO, &Empty {}).await?;
        let catalog = self.request(API_LIST, &Empty {}).await?;
        let mut names = HashSet::new();
        if catalog.methods.iter().any(|m| !names.insert(&m.name)) {
            return Err(Error::InvalidResponse(200));
        }
        let mut result = Discovery {
            hello,
            catalog,
            grant: None,
        };
        if result.supports(CLIENT_CURRENT) {
            result.grant = Some(self.request(CLIENT_CURRENT, &Empty {}).await?);
        }
        Ok(result)
    }
}

impl Discovery {
    /// Check that a method has the expected grant and read/write behavior.
    /// For optional input fields inspect the method's `api.describe` schema.
    pub fn supports<I, O>(&self, method: Method<I, O>) -> bool {
        let required = method.info();
        self.catalog.methods.iter().any(|info| {
            info.name == required.name
                && info.grant == required.grant
                && info.mutation == required.mutation
        })
    }

    /// Check a feature independently of method availability and permissions.
    pub fn has_capability(&self, name: &str) -> bool {
        self.hello.capabilities.iter().any(|c| c == name)
    }
}
