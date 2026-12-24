//! Server credentials in the system credential store.

use lil_rune_core::{Failure, SecretStore, ServiceProblem};
use rune::credentials::Credentials;
use zeroize::Zeroizing;

const SERVICE: &str = "com.851labs.lil-code.rune";

pub struct Keychain(Credentials);

impl Keychain {
    pub fn system() -> Self {
        Self(Credentials::system())
    }

    pub fn memory() -> Self {
        Self(Credentials::memory())
    }
}

/// Every call blocks. Use it from background work only.
impl SecretStore for Keychain {
    fn load(&self, key: &str) -> Result<Option<Zeroizing<Vec<u8>>>, Failure> {
        let found = self.0.read_account(SERVICE, key);
        let found = found.map_err(|_| ServiceProblem::Credentials)?;
        Ok(found.map(|item| Zeroizing::new(item.secret().to_vec())))
    }

    fn save(&self, key: &str, value: &[u8]) -> Result<(), Failure> {
        let done = self.0.write_account(SERVICE, key, value);
        done.map_err(|_| ServiceProblem::Credentials.into())
    }

    fn delete(&self, key: &str) -> Result<(), Failure> {
        let done = self.0.delete_account(SERVICE, key);
        done.map(drop)
            .map_err(|_| ServiceProblem::Credentials.into())
    }
}
