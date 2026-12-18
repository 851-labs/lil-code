//! Check the grant before dispatch or replay. Store local changes and their
//! receipts together. Host writes reserve a request ID before touching the
//! checkout or terminal. Release the database guard before waiting on a peer.

mod access;
mod discovery;
mod registry;
mod retries;
mod route;
#[cfg(test)]
mod tests;

pub(crate) use access::{authenticate, owner_grant};
pub use discovery::{ApiReference, api_reference};

use crate::{
    App, commit,
    db::Db,
    error::{Error, Result},
    projects::checkout,
    threads::{self, imports::Draft},
};
use lil_code_protocol::Grant;
use registry::method_by_name;
use route::Handler;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::sync::{Arc, MutexGuard};

/// Largest supported v1 request body, in bytes.
pub const MAX_BODY: usize = 1024 * 1024;

/// The registry borrows a locked profile for one local command. Only this
/// module sees the whole request. Each handler receives its own inputs.
struct Local<'a> {
    app: &'a App,
    db: &'a Db,
    grant: &'a Grant,
    session: Option<Draft>,
}

impl Local<'_> {
    fn scope(&self) -> threads::Scope<'_> {
        threads::Scope {
            db: self.db,
            grant: self.grant,
        }
    }

    fn turns(&self) -> threads::Turns<'_> {
        self.app.turns(self.db, self.grant)
    }

    fn checkout(&self) -> checkout::Access<'_> {
        checkout::Access {
            db: self.db,
            grant: self.grant,
            terminals: &self.app.terminals,
        }
    }
}

fn decode<I: DeserializeOwned>(value: Value) -> Result<I> {
    serde_json::from_value(value).map_err(|_| Error::invalid("Request does not match input schema"))
}

impl App {
    pub(crate) fn execute(
        self: &Arc<Self>,
        auth: [u8; 32],
        name: &str,
        params: Value,
    ) -> Result<Value> {
        let db = self.lock()?;
        let grant = authenticate(&db, &self.owner, &auth)?;
        self.dispatch(db, grant, name, params)
    }

    fn ensure_running(&self) -> Result<()> {
        if self.shutdown.is_cancelled() {
            return Err(Error::conflict("stopping", "Server is stopping"));
        }
        Ok(())
    }

    /// HTTP and authenticated peers enter here with an established identity.
    /// Keep service maintenance from stopping between transactions of an
    /// accepted request, including while the profile is unlocked for I/O.
    pub(crate) fn dispatch<'a>(
        self: &'a Arc<Self>,
        mut db: MutexGuard<'a, Db>,
        grant: Grant,
        name: &str,
        params: Value,
    ) -> Result<Value> {
        self.ensure_running()?;
        let _dispatch = self
            .dispatches
            .try_read()
            .map_err(|_| crate::threads::busy())?;
        let route = method_by_name(name)?;
        if !grant.allows(&route.info.grant) {
            return Err(Error::forbidden());
        }

        // Check the owner and project before reading a session. The import
        // handler verifies the binding again after we reacquire the lock.
        let session = if let Some(source) = crate::threads::imports::select(&db, name, &params)? {
            drop(db);
            let draft = source.read()?;
            db = self.lock()?;
            self.ensure_running()?;
            Some(draft)
        } else {
            None
        };

        let key = if route.info.mutation {
            let key = retries::identify(&grant.client_id, name, &params)?;
            if let Some(saved) = retries::replay(&db, &key, &route.run)? {
                return Ok(saved);
            }
            Some(key)
        } else {
            None
        };
        let local = Local {
            app: self,
            db: &db,
            grant: &grant,
            session,
        };
        match &route.run {
            Handler::Read(run) => run(local, params),
            Handler::Write(run) => {
                let key = key.as_ref().ok_or_else(Error::internal)?;
                commit::apply(self, &db, key, || run(local, params))
            }
            Handler::External(run) => {
                drop(db);
                run(self, &grant, params)
            }
            Handler::ExternalWrite { run, .. } => {
                let key = key.as_ref().ok_or_else(Error::internal)?;
                run(self, db, &grant, params, key)
            }
            Handler::Remote(parse) => self.forward(db, parse(params)?, key.as_ref()),
        }
    }
}
