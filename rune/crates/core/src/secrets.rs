//! Private values stay behind this trait. The app backs it with the system
//! credential store. Tests use memory.

use crate::{Failure, failure::ServiceProblem};
use std::{collections::HashMap, sync::Mutex};
use zeroize::Zeroizing;

pub trait SecretStore: Send + Sync {
    /// `Ok(None)` only when the item is definitely absent. An inaccessible
    /// item is an error, never a missing one.
    fn load(&self, key: &str) -> Result<Option<Zeroizing<Vec<u8>>>, Failure>;
    fn save(&self, key: &str, value: &[u8]) -> Result<(), Failure>;
    /// Succeeds when the item is already absent.
    fn delete(&self, key: &str) -> Result<(), Failure>;
}

#[derive(Default)]
pub struct MemorySecrets(Mutex<HashMap<String, Zeroizing<Vec<u8>>>>);

impl SecretStore for MemorySecrets {
    fn load(&self, key: &str) -> Result<Option<Zeroizing<Vec<u8>>>, Failure> {
        let items = self.0.lock().map_err(|_| ServiceProblem::Credentials)?;
        Ok(items.get(key).cloned())
    }

    fn save(&self, key: &str, value: &[u8]) -> Result<(), Failure> {
        let mut items = self.0.lock().map_err(|_| ServiceProblem::Credentials)?;
        items.insert(key.into(), Zeroizing::new(value.to_vec()));
        Ok(())
    }

    fn delete(&self, key: &str) -> Result<(), Failure> {
        let mut items = self.0.lock().map_err(|_| ServiceProblem::Credentials)?;
        items.remove(key);
        Ok(())
    }
}
