//! Typed method identifiers for clients and servers.
//!
//! A method binds the request type to its response type. For example,
//! [`TURN_START`] accepts [`crate::StartTurn`] and returns [`crate::Receipt`].
//! The server uses these definitions for authorization and API discovery.
//! The HTTP client can send the same constants without guessing response types.

mod access;
mod accounts;
mod conversation;
mod devices;
mod git;
mod projects;
mod sidebar;
mod tasks;
mod tools;

pub use access::*;
pub use accounts::*;
pub use conversation::*;
pub use devices::*;
pub use git::*;
pub use projects::*;
pub use sidebar::*;
pub use tasks::*;
pub use tools::*;

use crate::{Info, Scope};
use serde_json::Value;
use std::marker::PhantomData;

// Discovery is available to all authenticated callers. Owner authority
// cannot be issued through a scoped client token.
#[derive(Clone, Copy)]
enum Permission {
    Discover,
    Owner,
    Scoped(Scope),
}

impl Permission {
    fn name(&self) -> &'static str {
        match self {
            Self::Discover => "discover",
            Self::Owner => "admin",
            Self::Scoped(scope) => scope.as_str(),
        }
    }
}

/// A v1 method with its wire name, access requirement and example request.
/// `I` is the input and `O` the successful result.
pub struct Method<I, O> {
    name: &'static str,
    permission: Permission,
    mutation: bool,
    summary: &'static str,
    example: fn() -> Value,
    signature: PhantomData<fn(I) -> O>,
}

// The signature is a type marker. Copying a method for a retry neither
// clones the request nor requires the response to implement Clone.
impl<I, O> Copy for Method<I, O> {}

impl<I, O> Clone for Method<I, O> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<I, O> Method<I, O> {
    const fn query(
        name: &'static str,
        permission: Permission,
        summary: &'static str,
        example: fn() -> Value,
    ) -> Self {
        Self {
            name,
            permission,
            mutation: false,
            summary,
            example,
            signature: PhantomData,
        }
    }

    const fn mutation(
        name: &'static str,
        permission: Permission,
        summary: &'static str,
        example: fn() -> Value,
    ) -> Self {
        Self {
            mutation: true,
            ..Self::query(name, permission, summary, example)
        }
    }

    /// The stable, dotted method name following `/v1/`.
    pub fn name(&self) -> &'static str {
        self.name
    }

    /// The public description returned by `api.list`.
    pub fn info(&self) -> Info {
        Info {
            name: self.name.to_owned(),
            summary: self.summary.to_owned(),
            grant: self.permission.name().to_owned(),
            mutation: self.mutation,
        }
    }

    /// A sample JSON request. Identifiers are placeholders.
    pub fn example(&self) -> Value {
        (self.example)()
    }
}
