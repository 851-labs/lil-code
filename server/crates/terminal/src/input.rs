//! Decode bounded frames directly into memory that is wiped on drop.

use crate::{Error, Result};
use base64::{Engine, engine::general_purpose::STANDARD};
use zeroize::Zeroizing;

const LIMIT: usize = 16 * 1024;

/// One validated input frame. Its contents are intentionally opaque.
pub struct Input(pub(super) Zeroizing<Vec<u8>>);

impl Input {
    /// Consume standard padded base64 representing 1 through 16384 bytes.
    pub fn decode(encoded: String) -> Result<Self> {
        let encoded = Zeroizing::new(encoded);
        if encoded.is_empty() || encoded.len() > LIMIT.div_ceil(3) * 4 {
            return Err(Error::InvalidInput);
        }
        let mut bytes = Zeroizing::new(Vec::new());
        STANDARD
            .decode_vec(encoded.as_bytes(), &mut bytes)
            .map_err(|_| Error::InvalidInput)?;
        if bytes.len() > LIMIT {
            return Err(Error::InvalidInput);
        }
        Ok(Self(bytes))
    }
}
