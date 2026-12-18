//! Match each handler to its protocol input and output types before
//! erasing them for dispatch. Discovery uses those same types.

use super::{Local, decode};
use crate::{
    App,
    commit::{HostWrite, Pending},
    db::{Db, ReceiptKey},
    devices::remote::Command,
    error::{Error, Result},
    projects::checkout::Access,
};
use lil_code_protocol::{Description, Grant, Info, Remote, methods::Method};
use schemars::{JsonSchema, schema_for};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::sync::{Arc, MutexGuard};

type Read = dyn Fn(Local<'_>, Value) -> Result<Value> + Send + Sync;
type Write = dyn Fn(Local<'_>, Value) -> Result<Pending<Value>> + Send + Sync;
type External = dyn Fn(&Arc<App>, &Grant, Value) -> Result<Value> + Send + Sync;
type ExternalWrite = dyn Fn(&Arc<App>, MutexGuard<'_, Db>, &Grant, Value, &ReceiptKey<'_>) -> Result<Value>
    + Send
    + Sync;
type Forward = dyn Fn(Value) -> Result<(String, Command)> + Send + Sync;

pub(super) enum Handler {
    /// Reads hold the database guard but cannot schedule post-commit work.
    Read(Box<Read>),
    /// A write and its receipt share one transaction.
    Write(Box<Write>),
    /// Does slow I/O outside the guard. The handler rechecks its authority.
    External(Box<External>),
    /// The handler controls the guard, reserves the request and completes
    /// its receipt. Only network operations release the guard for I/O.
    ExternalWrite {
        run: Box<ExternalWrite>,
        uncertain: fn() -> Error,
    },
    /// Sends a typed command to its paired execution owner.
    Remote(Box<Forward>),
}

pub(super) struct Route {
    pub(super) info: Info,
    pub(super) example: Value,
    pub(super) run: Handler,
    #[cfg(test)]
    pub(super) accepts: fn(Value) -> bool,
    schemas: fn() -> (Value, Value),
}

impl Route {
    fn bind<I, O>(method: Method<I, O>, run: Handler) -> Self
    where
        I: DeserializeOwned + JsonSchema,
        O: JsonSchema,
    {
        Self {
            info: method.info(),
            example: method.example(),
            run,
            #[cfg(test)]
            accepts: |value| decode::<I>(value).is_ok(),
            schemas: || (schema_for!(I).to_value(), schema_for!(O).to_value()),
        }
    }

    pub(super) fn describe(&self) -> Description {
        let (input_schema, result_schema) = (self.schemas)();
        Description {
            method: self.info.clone(),
            input_schema,
            result_schema,
            example: self.example.clone(),
        }
    }
}

pub(super) fn read<I, O>(
    method: Method<I, O>,
    handle: impl Fn(Local<'_>, I) -> Result<O> + Send + Sync + 'static,
) -> Route
where
    I: DeserializeOwned + JsonSchema + 'static,
    O: Serialize + JsonSchema + 'static,
{
    Route::bind(
        method,
        Handler::Read(Box::new(move |local, params| {
            let input = decode(params)?;
            let result = handle(local, input)?;
            Ok(serde_json::to_value(result)?)
        })),
    )
}

pub(super) fn write<I, O>(
    method: Method<I, O>,
    handle: impl Fn(Local<'_>, I) -> Result<Pending<O>> + Send + Sync + 'static,
) -> Route
where
    I: DeserializeOwned + JsonSchema + 'static,
    O: Serialize + JsonSchema + 'static,
{
    Route::bind(
        method,
        Handler::Write(Box::new(move |local, params| {
            let input = decode(params)?;
            handle(local, input)?.encode()
        })),
    )
}

pub(super) fn external<I, O>(
    method: Method<I, O>,
    handle: impl Fn(&Arc<App>, &Grant, I) -> Result<O> + Send + Sync + 'static,
) -> Route
where
    I: DeserializeOwned + JsonSchema + 'static,
    O: Serialize + JsonSchema + 'static,
{
    Route::bind(
        method,
        Handler::External(Box::new(move |app, grant, params| {
            let input = decode(params)?;
            let result = handle(app, grant, input)?;
            Ok(serde_json::to_value(result)?)
        })),
    )
}

pub(super) fn external_write<I, O, F>(
    method: Method<I, O>,
    uncertain: fn() -> Error,
    handle: F,
) -> Route
where
    F: Fn(&Arc<App>, MutexGuard<'_, Db>, &Grant, I, &ReceiptKey<'_>) -> Result<O>
        + Send
        + Sync
        + 'static,
    I: DeserializeOwned + JsonSchema + 'static,
    O: Serialize + JsonSchema + 'static,
{
    Route::bind(
        method,
        Handler::ExternalWrite {
            uncertain,
            run: Box::new(move |app, db, grant, params, key| {
                let result = handle(app, db, grant, decode(params)?, key)?;
                Ok(serde_json::to_value(result)?)
            }),
        },
    )
}

pub(super) fn host_write<I, O>(
    method: Method<I, O>,
    uncertain: fn() -> Error,
    handle: impl Fn(&Access<'_>, I, HostWrite<'_>) -> Result<O> + Send + Sync + 'static,
) -> Route
where
    I: DeserializeOwned + JsonSchema + 'static,
    O: Serialize + JsonSchema + 'static,
{
    external_write(method, uncertain, move |app, db, grant, input, key| {
        let access = Access {
            db: &db,
            grant,
            terminals: &app.terminals,
        };
        let write = HostWrite::new(app, &db, key, uncertain);
        handle(&access, input, write)
    })
}

pub(super) fn remote<I, O>(
    method: Method<Remote<I>, O>,
    command: impl Fn(I) -> Command + Send + Sync + 'static,
) -> Route
where
    I: DeserializeOwned + JsonSchema + 'static,
    O: JsonSchema,
{
    Route::bind(
        method,
        Handler::Remote(Box::new(move |params| {
            let request: Remote<I> = decode(params)?;
            Ok((request.owner_id, command(request.command)))
        })),
    )
}
