//! Authenticate before dispatch. Local mutations and their receipts commit
//! together. Release the database guard before waiting on a remote device.

mod access;
mod discovery;
mod effect;
mod registry;
mod retries;
#[cfg(test)]
mod tests;

pub(crate) use access::{authenticate, owner_grant};
pub use discovery::{ApiReference, api_reference};
pub(crate) use effect::Effect;

use crate::{
    App, Change,
    db::{Db, ReceiptKey},
    error::{Error, Result},
};
use lil_code_protocol::Grant;
use registry::{Handler, Local, method_by_name};
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::sync::{Arc, MutexGuard};

/// Largest supported v1 request body, in bytes.
pub const MAX_BODY: usize = 1024 * 1024;

pub(crate) struct Call<'a> {
    pub app: &'a Arc<App>,
    pub db: &'a Db,
    pub grant: &'a Grant,
    pub session: Option<crate::threads::imports::Draft>,
    pub changed: Option<Change>,
    pub effect: Option<Effect>,
}

impl<'a> Call<'a> {
    pub(crate) fn new(app: &'a Arc<App>, db: &'a Db, grant: &'a Grant) -> Self {
        Self {
            app,
            db,
            grant,
            session: None,
            changed: None,
            effect: None,
        }
    }

    pub(crate) fn scope(&self) -> crate::threads::Scope<'_> {
        crate::threads::Scope {
            db: self.db,
            grant: self.grant,
        }
    }

    pub(crate) fn launch(
        &mut self,
        turn: crate::threads::PreparedTurn,
    ) -> lil_code_protocol::Receipt {
        self.changed = Some(Change::Project(turn.job.thread.project_id.clone()));
        self.effect = Some(Effect::Launch(turn.job));
        turn.receipt
    }

    fn invoke(mut self, run: &Local, params: Value, key: Option<&ReceiptKey<'_>>) -> Result<Value> {
        let Some(key) = key else {
            return run(&mut self, params);
        };
        let tx = self.db.transaction()?;
        let output = run(&mut self, params)?;
        key.insert(self.db, &output)?;
        tx.commit()?;
        self.publish();
        Ok(output)
    }

    fn publish(self) {
        if let Some(effect) = self.effect {
            effect.run(self.app);
        }
        if let Some(change) = self.changed {
            self.app.notify(change);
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
            if let Some(saved) = retries::replay(&db, &key, name)? {
                return Ok(saved);
            }
            Some(key)
        } else {
            None
        };
        let run = match &route.run {
            Handler::Local(run) => run,
            Handler::External(run) => {
                drop(db);
                return run(self, &grant, params);
            }
            Handler::ExternalWrite(run) => {
                let key = key.as_ref().ok_or_else(Error::internal)?;
                return run(self, db, &grant, params, key);
            }
            Handler::Remote(parse) => {
                return self.forward(db, parse(params)?, key.as_ref());
            }
        };

        let call = Call {
            session,
            ..Call::new(self, &db, &grant)
        };
        call.invoke(run.as_ref(), params, key.as_ref())
    }
}
