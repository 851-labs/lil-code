//! Serialized replica pages and authentication. Do not parse a body until
//! every writer on the page has been authenticated against the local roster.
//! The original JSON string, including its whitespace, is the signed payload.

use crate::kinds::wire as names;
use std::collections::BTreeMap;

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use iroh_base::{PublicKey, Signature};
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

use super::{Authority, MAX_BATCH, MAX_BODY, MAX_ID, MAX_ROWS, retention};
use crate::{
    Error, Result,
    records::{MAX_STAMP, signing_bytes},
};

/// The sender's high-water mark may advance over private or filtered rows.
/// It belongs exclusively to that sender, even when the records were forwarded.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Batch {
    /// Sender sequence scanned, including any rows excluded by policy.
    pub through: i64,
    /// Whether the sender has another page to offer.
    pub more: bool,
    pub(super) records: Vec<Record>,
}

// Deliberately no Debug. The body may contain portable credentials.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Record {
    pub(super) kind: String,
    pub(super) id: String,
    pub(super) stamp: i64,
    pub(super) writer: String,
    #[serde(with = "encoded_body")]
    pub(super) body: String,
    pub(super) sig: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) proof: Option<String>,
}

impl Drop for Record {
    fn drop(&mut self) {
        self.body.zeroize();
    }
}

// Preserve exact, signed JSON bytes. The constant base64 expansion also bounds
// the transport size of a 4 MiB document containing quotes and backslashes.
mod encoded_body {
    use super::{B64, Engine, MAX_BODY, Zeroizing};
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub(super) fn serialize<S: Serializer>(body: &str, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&Zeroizing::new(B64.encode(body)))
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<String, D::Error> {
        let text = Zeroizing::new(String::deserialize(deserializer)?);
        if text.len() > MAX_BODY.div_ceil(3) * 4 {
            return Err(D::Error::custom("Oversized replicated body"));
        }
        let bytes = B64
            .decode(text.as_bytes())
            .map_err(|_| D::Error::custom("Invalid body encoding"))?;
        String::from_utf8(bytes).map_err(|_| D::Error::custom("Expected UTF-8"))
    }
}

/// Index verified records across the whole page so a child can precede its parent.
pub(super) type Page<'a> = BTreeMap<(&'a str, &'a str), &'a Record>;

impl Batch {
    /// Inspect proposed record kinds without exposing their bodies. These
    /// include losing writes and are untrusted until the batch is verified.
    pub fn record_kinds(&self) -> impl Iterator<Item = &str> {
        self.records.iter().map(|record| record.kind.as_str())
    }

    /// Each record consumes one distinct SQL sequence number. Filtering
    /// can leave gaps, even an empty page. Promising more requires progress
    /// on this page and at least one possible sequence number after it.
    pub fn continues_from(&self, after: i64) -> bool {
        if after < 0 || self.through < after {
            return false;
        }
        let advance = self.through - after;
        self.records.len() as i64 <= advance
            && (!self.more || (advance > 0 && self.through < i64::MAX))
    }

    pub(super) fn authenticate(&self, allowed: &Authority<'_>) -> Result<Page<'_>> {
        if !self.continues_from(0)
            || self.records.len() > MAX_ROWS
            || self.records.iter().map(Record::footprint).sum::<usize>() > MAX_BATCH
        {
            return Err(Error::invalid("Invalid replication page"));
        }
        let mut page = BTreeMap::new();
        for record in &self.records {
            record.verify(allowed)?;
            let key = (record.kind.as_str(), record.id.as_str());
            if page.insert(key, record).is_some() {
                return Err(Error::invalid("Duplicate key in replication page"));
            }
        }
        Ok(page)
    }
}

fn verify_signature(signer: &str, encoded: &str, message: &[u8]) -> Result<()> {
    if signer.len() != 64 || encoded.len() != 86 {
        return Err(Error::forbidden());
    }
    let key: PublicKey = signer.parse().map_err(|_| Error::forbidden())?;
    if key.to_string() != signer {
        return Err(Error::forbidden());
    }
    let raw = B64.decode(encoded).map_err(|_| Error::forbidden())?;
    let sig = Signature::try_from(raw.as_slice()).map_err(|_| Error::forbidden())?;
    key.verify(message, &sig).map_err(|_| Error::forbidden())
}

/// New database records stay local unless the protocol admits their kind.
/// A single allowlist controls both export and import.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Ownership {
    LocalOnly,
    AnyMember,
    OriginalWriter,
}

pub(super) fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= MAX_ID && !id.chars().any(char::is_control)
}

impl Record {
    pub(super) fn ownership(&self) -> Ownership {
        match self.kind.as_str() {
            names::ATTACHMENT
            | names::THREAD
            | names::TURN
            | names::ITEM
            | names::PATCH
            | names::INTERACTION => Ownership::OriginalWriter,
            names::PROJECT
            | names::PREFERENCE
            | names::ACCOUNT
            | names::PIN
            | names::ORGANIZATION
            | names::TITLE
            | names::GROUPING
            | names::SECTION
            | names::SECTION_ORDER
            | names::SECTION_MEMBER
            | names::PIN_ORDER
            | names::MEMBER_ORDER => Ownership::AnyMember,
            _ => Ownership::LocalOnly,
        }
    }

    /// For local exports the database already contains verified records. An
    /// incoming record additionally has to prove its signatures below.
    pub(super) fn authorized(&self, allowed: &Authority<'_>) -> bool {
        if self.ownership() == Ownership::LocalOnly {
            return false;
        }
        if allowed.removed.contains(&self.writer) {
            self.proof.is_some()
        } else {
            allowed.active.contains(&self.writer) && self.proof.is_none()
        }
    }

    pub(super) fn footprint(&self) -> usize {
        self.kind.len()
            + self.id.len()
            + self.writer.len()
            + self.body.len()
            + self.sig.len()
            + self.proof.as_ref().map_or(0, String::len)
            + 128
    }

    fn verify(&self, allowed: &Authority<'_>) -> Result<()> {
        if !self.authorized(allowed) {
            return Err(Error::forbidden());
        }
        if !valid_id(&self.id)
            || !(1..=MAX_STAMP).contains(&self.stamp)
            || self.body.len() > MAX_BODY
        {
            return Err(Error::invalid("Invalid record bounds"));
        }
        let bytes = Zeroizing::new(signing_bytes(
            &self.kind,
            &self.id,
            self.stamp,
            &self.writer,
            &self.body,
        )?);
        verify_signature(&self.writer, &self.sig, &bytes)?;
        if let Some(proof) = &self.proof {
            verify_signature(
                allowed.founder,
                proof,
                &retention::message(&self.writer, &self.sig)?,
            )?;
        }
        Ok(())
    }

    pub(super) fn parse<T: serde::de::DeserializeOwned>(&self) -> Result<T> {
        serde_json::from_str(&self.body).map_err(|_| Error::invalid("Invalid replicated record"))
    }
}
