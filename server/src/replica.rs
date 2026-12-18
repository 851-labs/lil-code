//! Incremental, authenticated state replication. The transport authenticates
//! the immediate peer. Each record also retains its original author's signature
//! so an ordinary peer can forward it unchanged after that author goes offline.
//!
//! A cursor belongs to the sender's local SQL sequence. Imported winners get
//! fresh local sequence numbers for forwarding. Replays and losing writes never
//! advance that sequence. Permanent account tombstones outrank live profiles.
//! Otherwise the largest (logical stamp, writer ID) wins independently of delivery order.

use std::collections::{BTreeMap, BTreeSet};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use iroh::{PublicKey, Signature};
use lil_code_protocol::{Item, Patch, Project, Thread, Turn};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

use crate::{
    db::{Db, MAX_STAMP, signing_bytes},
    error::{Error, Result},
};

const MAX_BODY: usize = 4 * 1024 * 1024;
const MAX_BATCH: usize = 5 * 1024 * 1024;
const MAX_ROWS: usize = 256;
const MAX_ID: usize = 512;

/// Derived from a verified group roster outside the peer packet.
pub struct Authority<'a> {
    pub founder: &'a str,
    pub active: BTreeSet<String>,
    pub removed: &'a BTreeSet<String>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Batch {
    pub through: i64,
    pub more: bool,
    records: Vec<Record>,
}

// Deliberately no Debug. The body may contain portable credentials.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    kind: String,
    id: String,
    stamp: i64,
    writer: String,
    #[serde(with = "encoded_body")]
    body: String,
    sig: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    proof: Option<String>,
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

    pub fn serialize<S: Serializer>(body: &str, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&Zeroizing::new(B64.encode(body)))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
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

fn shared(kind: &str) -> bool {
    matches!(
        kind,
        "project"
            | "attachment"
            | "thread"
            | "turn"
            | "item"
            | "patch"
            | "interaction"
            | "preference"
            | "account"
            | "pin"
            | "organization"
    )
}

fn owned(kind: &str) -> bool {
    matches!(
        kind,
        "thread" | "turn" | "item" | "patch" | "attachment" | "interaction"
    )
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= MAX_ID && !id.chars().any(char::is_control)
}

fn retention_bytes(writer: &str, sig: &str) -> Result<Vec<u8>> {
    Ok(serde_json::to_vec(&(
        "lil-code/retained-record/1",
        writer,
        sig,
    ))?)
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

fn deleted(db: &Db, id: &str) -> Result<bool> {
    Ok(db.conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM records WHERE kind='account' AND id=? AND body='null')",
        [id],
        |r| r.get(0),
    )?)
}

impl Record {
    fn profile(&self) -> bool {
        self.kind == "account" && !self.id.starts_with("credential:")
    }
    fn credential_for(&self) -> Option<&str> {
        if self.kind == "account" {
            self.id.strip_prefix("credential:")
        } else {
            None
        }
    }
    fn authorized(&self, allowed: &Authority<'_>) -> bool {
        if allowed.removed.contains(&self.writer) {
            self.proof.is_some()
        } else {
            allowed.active.contains(&self.writer) && self.proof.is_none()
        }
    }

    fn footprint(&self) -> usize {
        self.kind.len()
            + self.id.len()
            + self.writer.len()
            + self.body.len()
            + self.sig.len()
            + self.proof.as_ref().map_or(0, String::len)
            + 128
    }

    fn verify(&self, allowed: &Authority<'_>) -> Result<()> {
        if !shared(&self.kind) || !self.authorized(allowed) {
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
                &retention_bytes(&self.writer, &self.sig)?,
            )?;
        }
        Ok(())
    }

    fn parse<T: serde::de::DeserializeOwned>(&self) -> Result<T> {
        serde_json::from_str(&self.body).map_err(|_| Error::invalid("Invalid replicated record"))
    }

    fn validate(&self, db: &Db, owners: &BTreeMap<(&str, &str), &str>) -> Result<()> {
        if self.kind == "attachment" {
            return crate::attachments::validate_record(&self.id, &self.writer, &self.body);
        }
        if matches!(self.kind.as_str(), "account" | "preference") {
            return crate::accounts::validate_record(&self.kind, &self.id, &self.body);
        }
        if self.body == "null" && !owned(&self.kind) {
            return Ok(());
        }
        let invalid = || Error::invalid("Invalid replicated record");
        let (primary, owner, thread, turn) = match self.kind.as_str() {
            "project" => {
                let p: Project = self.parse()?;
                if p.project_id != self.id || p.name.trim().is_empty() || p.name.len() > 200 {
                    return Err(invalid());
                }
                return Ok(());
            }
            "pin" | "organization" => return self.parse::<bool>().map(|_| ()),
            "thread" => {
                let t: Thread = self.parse()?;
                if t.path.is_some() || !valid_id(&t.project_id) || !valid_id(&t.turn_id) {
                    return Err(invalid());
                }
                (t.thread_id, t.owner_id, None, None)
            }
            "turn" => {
                let t: Turn = self.parse()?;
                (t.turn_id, t.owner_id, Some(t.thread_id), None)
            }
            "item" => {
                let i: Item = self.parse()?;
                crate::attachments::validate_item(&i)?;
                (i.item_id, i.owner_id, Some(i.thread_id), Some(i.turn_id))
            }
            "interaction" => {
                let log: crate::interaction::History = self.parse()?;
                log.validate()?;
                (
                    log.turn_id.clone(),
                    log.owner_id,
                    Some(log.thread_id),
                    Some(log.turn_id),
                )
            }
            "patch" => {
                let p: Patch = self.parse()?;
                (
                    p.turn_id.clone(),
                    p.owner_id,
                    Some(p.thread_id),
                    Some(p.turn_id),
                )
            }
            _ => return Err(invalid()),
        };
        if owner != self.writer {
            return Err(Error::forbidden());
        }
        if primary != self.id {
            return Err(invalid());
        }

        // Updated parents may follow their children on another page. Check all
        // known parents here. Reads also restrict children to the thread owner.
        let parent = |kind: &str, id: &str| -> Result<()> {
            if !valid_id(id) {
                return Err(invalid());
            }
            let writer = match owners.get(&(kind, id)) {
                Some(writer) => Some((*writer).to_owned()),
                None => db
                    .conn
                    .query_row(
                        "SELECT writer FROM records WHERE kind=? AND id=?",
                        [kind, id],
                        |r| r.get(0),
                    )
                    .optional()?,
            };
            if writer.is_some_and(|w| w != self.writer) {
                return Err(Error::forbidden());
            }
            Ok(())
        };
        if let Some(id) = thread {
            parent("thread", &id)?;
        }
        if let Some(id) = turn {
            parent("turn", &id)?;
        }
        Ok(())
    }
}

/// Fetch a bounded prefix of the sender's current rows. A replaced row moves
/// to the end, so overwriting a key between pages cannot lose the new value.
pub fn export_allowed(db: &Db, after: i64, allowed: &Authority<'_>) -> Result<Batch> {
    if after < 0 {
        return Err(Error::invalid("Invalid replication cursor"));
    }
    let mut batch = Batch {
        through: after,
        more: false,
        records: Vec::new(),
    };
    let mut stmt = db.conn.prepare(
        "SELECT seq,kind,id,stamp,writer,body,sig,proof
         FROM records LEFT JOIN attestations USING(sig)
         WHERE seq>? ORDER BY seq LIMIT ?",
    )?;
    let mut rows = stmt.query(params![after, MAX_ROWS as i64 + 1])?;
    let mut size = 0;
    for n in 0..=MAX_ROWS {
        let Some(row) = rows.next()? else { break };
        if n == MAX_ROWS {
            batch.more = true;
            break;
        }
        let record = Record {
            kind: row.get(1)?,
            id: row.get(2)?,
            stamp: row.get(3)?,
            writer: row.get(4)?,
            body: row.get(5)?,
            sig: row.get(6)?,
            proof: row.get(7)?,
        };
        if shared(&record.kind)
            && record.authorized(allowed)
            // Skip unsafe history from older profiles without modifying a
            // signed record or preventing subsequent records from syncing.
            && (record.kind != "patch" || crate::protection::safe_patch(db, &record.parse::<Patch>()?)?)
            && !record
                .credential_for()
                .map(|id| deleted(db, id))
                .transpose()?
                .unwrap_or(false)
        {
            if record.body.len() > MAX_BODY || !valid_id(&record.id) {
                return Err(Error::invalid("Local record exceeds sync limits"));
            }
            size += record.footprint();
            if size > MAX_BATCH {
                batch.more = true;
                break;
            }
            // A client-facing view can contain an absolute path. Only the
            // underlying path-free thread belongs on the peer connection.
            if record.kind == "thread" && record.parse::<Thread>()?.path.is_some() {
                return Err(Error::forbidden());
            }
            batch.records.push(record);
        }
        batch.through = row.get(0)?;
    }
    Ok(batch)
}

/// Validate the complete page before installing winners. The caller commits
/// the page and the remote cursor in one transaction, then notifies readers.
pub fn apply(db: &Db, batch: Batch, allowed: &Authority<'_>) -> Result<usize> {
    if batch.through < 0
        || (batch.more && batch.through == 0)
        || batch.records.len() > MAX_ROWS
        || batch.records.iter().map(Record::footprint).sum::<usize>() > MAX_BATCH
    {
        return Err(Error::invalid("Invalid replication page"));
    }
    let mut owners = BTreeMap::new();
    for r in &batch.records {
        r.verify(allowed)?;
        if owners
            .insert((r.kind.as_str(), r.id.as_str()), r.writer.as_str())
            .is_some()
        {
            return Err(Error::invalid("Duplicate key in replication page"));
        }
    }
    // Profile and key can arrive in either order or on different pages.
    // Once an account ID is retired even a later rotation cannot restore it.
    let mut retired: BTreeSet<&str> = batch
        .records
        .iter()
        .filter(|r| r.profile() && r.body == "null")
        .map(|r| r.id.as_str())
        .collect();
    let mut current = db
        .conn
        .prepare("SELECT stamp,writer,sig,body='null' FROM records WHERE kind=? AND id=?")?;
    let mut winners = Vec::new();
    for r in &batch.records {
        r.validate(db, &owners)?;
        if r.kind == "patch" && !crate::protection::safe_patch(db, &r.parse::<Patch>()?)? {
            continue;
        }
        if let Some(id) = r.credential_for()
            && (retired.contains(id) || deleted(db, id)?)
        {
            retired.insert(id);
            continue;
        }
        let old = current
            .query_row([&r.kind, &r.id], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, bool>(3)?,
                ))
            })
            .optional()?;
        if let Some((stamp, writer, sig, tombstone)) = old {
            if owned(&r.kind) && writer != r.writer {
                return Err(Error::forbidden());
            }
            if (stamp, &writer) == (r.stamp, &r.writer) && sig != r.sig {
                return Err(Error::conflict(
                    "record_fork",
                    "Author signed conflicting records",
                ));
            }
            if r.profile() && tombstone {
                retired.insert(&r.id);
            }
            if (r.profile() && tombstone, stamp, &writer)
                >= (r.profile() && r.body == "null", r.stamp, &r.writer)
            {
                continue;
            }
        }
        winners.push(r);
    }
    if let Some(highest) = batch.records.iter().map(|r| r.stamp).max() {
        // Losing or suppressed writes still advance the logical clock.
        db.observe(highest)?;
    }
    let mut attest = db
        .conn
        .prepare("INSERT OR IGNORE INTO attestations(sig,proof) VALUES(?,?)")?;
    let mut insert = db.conn.prepare(
        "INSERT OR REPLACE INTO records(kind,id,stamp,writer,body,sig) VALUES(?,?,?,?,?,?)",
    )?;
    // An existing copy may have arrived before revocation. Preserve the
    // verified proof even when the matching row is already installed.
    for r in &batch.records {
        if let Some(proof) = &r.proof {
            attest.execute([&r.sig, proof])?;
        }
    }
    for r in &winners {
        insert.execute(params![r.kind, r.id, r.stamp, r.writer, r.body, r.sig])?;
    }
    let mut changed = winners.len();
    for id in retired {
        changed += db.conn.execute(
            "DELETE FROM records WHERE kind='account' AND id=?",
            [format!("credential:{id}")],
        )?;
    }
    Ok(changed)
}

/// The founder attests only to signatures it has already accepted. Proofs
/// travel on the corresponding page, keeping the signed roster independent
/// of history size. The caller commits this together with the new roster.
pub fn freeze(db: &Db, writer: &str) -> Result<()> {
    let mut stmt = db.conn.prepare("SELECT sig FROM records WHERE writer=?")?;
    let mut insert = db
        .conn
        .prepare("INSERT OR IGNORE INTO attestations(sig,proof) VALUES(?,?)")?;
    let signatures = stmt.query_map([writer], |r| r.get::<_, String>(0))?;
    for sig in signatures {
        let sig = sig?;
        let proof = B64.encode(db.key.sign(&retention_bytes(writer, &sig)?).to_bytes());
        insert.execute([sig, proof])?;
    }
    Ok(())
}

/// A partitioned replica may have accepted newer writes before learning of
/// revocation. A fresh scan restores the founder's attested versions.
pub fn prune(db: &Db, revoked: &str) -> Result<usize> {
    Ok(db.conn.execute(
        "DELETE FROM records WHERE writer=? AND NOT EXISTS
        (SELECT 1 FROM attestations WHERE attestations.sig=records.sig)",
        [revoked],
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use tempfile::TempDir;

    fn open(dir: &TempDir, name: &str) -> Db {
        Db::open(&dir.path().join(name), "isolated replica tests").unwrap()
    }

    fn active<'a>(founder: &'a str, devices: &[&Db]) -> Authority<'a> {
        static NONE: BTreeSet<String> = BTreeSet::new();
        Authority {
            founder,
            active: devices.iter().map(|d| d.id()).collect(),
            removed: &NONE,
        }
    }

    fn incoming(to: &Db, batch: Batch, allowed: &Authority<'_>) -> Result<usize> {
        let tx = to.conn.unchecked_transaction()?;
        let bytes = serde_json::to_vec(&batch)?;
        assert!(bytes.len() < 8 * 1024 * 1024);
        let count = apply(to, serde_json::from_slice(&bytes)?, allowed)?;
        tx.commit()?;
        Ok(count)
    }

    fn change(db: &Db, key: &str, value: &str) {
        db.put("preference", key, &json!({"key":key,"value":value}))
            .unwrap()
    }

    fn preference(db: &Db, key: &str) -> String {
        db.get::<Value>("preference", key).unwrap()["value"]
            .as_str()
            .unwrap()
            .into()
    }

    #[test]
    fn an_intermediate_replica_can_restart_and_forward_without_the_original_device() {
        let dir = tempfile::tempdir().unwrap();
        let a = open(&dir, "sender");
        let b = open(&dir, "intermediate");
        let c = open(&dir, "receiver");
        let founder = a.id();
        let allowed = active(&founder, &[&a, &b, &c]);
        let account = crate::uid();
        let credential = format!("credential:{account}");
        a.remember(
            "binding",
            "p",
            &json!({"path":"/sample/local","trusted":true}),
        )
        .unwrap();
        a.put("project", "p", &json!({"projectId":"p","name":"Example"}))
            .unwrap();
        let initial = export_allowed(&a, 0, &allowed).unwrap();
        let cursor = initial.through;
        assert_eq!(incoming(&b, initial, &allowed).unwrap(), 1);

        // A new account and a key created after the first sync must follow it.
        a.put(
            "account",
            &account,
            &json!({"accountId":account,"agent":"fake","name":"Sandbox"}),
        )
        .unwrap();
        a.put(
            "account",
            &credential,
            &json!({"agent":"fake","credential":"dummy-replica-value"}),
        )
        .unwrap();
        let next = export_allowed(&a, cursor, &allowed).unwrap();
        assert_eq!(incoming(&b, next.clone(), &allowed).unwrap(), 2);
        let revision = b.revision().unwrap();
        assert_eq!(incoming(&b, next, &allowed).unwrap(), 0);
        assert_eq!(b.revision().unwrap(), revision);
        let original_sigs = export_allowed(&a, 0, &allowed)
            .unwrap()
            .records
            .iter()
            .map(|r| r.sig.clone())
            .collect::<Vec<_>>();
        let relay = b.id();
        drop(a);
        drop(b);

        let b = open(&dir, "intermediate");
        assert_eq!(b.id(), relay);
        let forwarded = export_allowed(&b, 0, &allowed).unwrap();
        assert_eq!(incoming(&c, forwarded, &allowed).unwrap(), 3);
        assert_eq!(
            export_allowed(&c, 0, &allowed)
                .unwrap()
                .records
                .iter()
                .map(|r| r.sig.clone())
                .collect::<Vec<_>>(),
            original_sigs
        );
        assert_eq!(
            c.get::<Value>("account", &credential).unwrap()["credential"],
            "dummy-replica-value"
        );
        assert!(c.local::<Value>("binding", "p").unwrap().is_none());
        assert_eq!(
            incoming(&b, export_allowed(&c, 0, &allowed).unwrap(), &allowed).unwrap(),
            0
        );
        assert_eq!(b.revision().unwrap(), revision);

        c.put("account", &credential, &Value::Null).unwrap();
        c.put("account", &account, &Value::Null).unwrap();
        let stale = export_allowed(&b, 0, &allowed).unwrap();
        assert_eq!(
            incoming(&b, export_allowed(&c, 0, &allowed).unwrap(), &allowed).unwrap(),
            2
        );
        assert_eq!(incoming(&b, stale, &allowed).unwrap(), 0);
        assert!(b.get::<Value>("account", &credential).is_err());
        assert!(b.get::<Value>("account", &account).is_err());
    }

    #[test]
    fn offline_edits_converge_and_later_edits_win() {
        let dir = tempfile::tempdir().unwrap();
        let a = open(&dir, "a");
        let b = open(&dir, "b");
        let founder = a.id();
        let allowed = active(&founder, &[&a, &b]);
        change(&a, "theme", "dark");
        change(&b, "theme", "light");
        change(&a, "shortcut.send", "Command-Return");
        change(&b, "defaultAgent", "fake");
        let first = export_allowed(&a, 0, &allowed).unwrap();
        let second = export_allowed(&b, 0, &allowed).unwrap();
        incoming(&b, first, &allowed).unwrap();
        incoming(&a, second, &allowed).unwrap();
        let winner = if a.id() > b.id() { "dark" } else { "light" };
        assert_eq!(preference(&b, "theme"), winner);
        assert_eq!(preference(&a, "theme"), winner);
        assert_eq!(preference(&b, "shortcut.send"), "Command-Return");
        assert_eq!(preference(&a, "defaultAgent"), "fake");
        change(&a, "theme", "system");
        assert_eq!(
            incoming(&b, export_allowed(&a, 0, &allowed).unwrap(), &allowed).unwrap(),
            1
        );
        assert_eq!(preference(&b, "theme"), "system");
    }

    #[test]
    fn tampering_and_unauthorized_changes_cannot_advance_local_state() {
        let dir = tempfile::tempdir().unwrap();
        let a = open(&dir, "source");
        let b = open(&dir, "target");
        let founder = a.id();
        let allowed = active(&founder, &[&a, &b]);
        change(&a, "theme", "dark");
        change(&a, "defaultModel", "fixture");
        let mut page = export_allowed(&a, 0, &allowed).unwrap();
        assert!(incoming(&b, page.clone(), &active(&b.id(), &[&b])).is_err());
        page.records[1].stamp += 1;
        assert!(incoming(&b, page, &allowed).is_err());
        assert_eq!(b.revision().unwrap(), 0);
        a.put(
            "preference",
            "theme",
            &json!({"key":"defaultAgent","value":"fake"}),
        )
        .unwrap();
        assert!(incoming(&b, export_allowed(&a, 0, &allowed).unwrap(), &allowed).is_err());
        assert_eq!(b.revision().unwrap(), 0);
    }

    #[test]
    fn thread_ids_and_child_records_belong_to_their_original_owner() {
        let dir = tempfile::tempdir().unwrap();
        let a = open(&dir, "owner");
        let b = open(&dir, "other");
        let founder = a.id();
        let allowed = active(&founder, &[&a, &b]);
        let thread = |owner: String| json!({"threadId":"t","ownerId":owner,"projectId":"p","title":"Test","turnId":"u","agent":"fake","location":{"kind":"local"},"access":"read","status":"completed","updatedAt":1});
        a.put("thread", "t", &thread(a.id())).unwrap();
        a.put(
            "turn",
            "u",
            &json!({"threadId":"t","turnId":"u","ownerId":a.id(),"number":1,"status":"completed"}),
        )
        .unwrap();
        a.put("item", "m", &json!({"threadId":"t","turnId":"u","ownerId":a.id(),"itemId":"m","position":1,"role":"tool","text":"result"})).unwrap();
        a.put("patch", "u", &json!({"threadId":"t","turnId":"u","ownerId":a.id(),"files":[],"preexisting":[],"available":true})).unwrap();
        a.put("pin", "t", &true).unwrap();
        a.put("organization", "t", &false).unwrap();
        assert_eq!(
            incoming(&b, export_allowed(&a, 0, &allowed).unwrap(), &allowed).unwrap(),
            6
        );
        assert_eq!(b.get::<Item>("item", "m").unwrap().text, "result");
        b.put("thread", "t", &thread(a.id())).unwrap();
        assert!(incoming(&a, export_allowed(&b, 0, &allowed).unwrap(), &allowed).is_err());
        b.put("thread", "t", &thread(b.id())).unwrap();
        assert!(incoming(&a, export_allowed(&b, 0, &allowed).unwrap(), &allowed).is_err());
        let after = b.revision().unwrap();
        b.put(
            "turn",
            "u2",
            &json!({"threadId":"t","turnId":"u2","ownerId":b.id(),"number":2,"status":"completed"}),
        )
        .unwrap();
        assert!(incoming(&a, export_allowed(&b, after, &allowed).unwrap(), &allowed).is_err());
        assert!(a.get::<Value>("turn", "u2").is_err());
        let mut local = thread(b.id());
        local["path"] = json!("/private/fixture");
        b.put("thread", "t", &local).unwrap();
        assert!(export_allowed(&b, 0, &allowed).is_err());
    }

    #[test]
    fn removal_only_preserves_explicitly_accepted_versions() {
        let dir = tempfile::tempdir().unwrap();
        let founder = open(&dir, "founder");
        let old = open(&dir, "old");
        let other = open(&dir, "offline");
        let founder_id = founder.id();
        let before = active(&founder_id, &[&founder, &old, &other]);
        change(&old, "theme", "dark");
        change(&old, "defaultAgent", "fake");
        let accepted = export_allowed(&old, 0, &before).unwrap();
        incoming(&founder, accepted.clone(), &before).unwrap();
        let removed = BTreeSet::from([old.id()]);
        let allowed = Authority {
            removed: &removed,
            ..active(&founder_id, &[&founder, &other])
        };
        let tx = founder.conn.unchecked_transaction().unwrap();
        freeze(&founder, &old.id()).unwrap();
        assert_eq!(prune(&founder, &old.id()).unwrap(), 0);
        tx.commit().unwrap();
        change(&old, "theme", "light");
        let later = export_allowed(&old, 0, &before).unwrap();
        assert!(incoming(&founder, later.clone(), &allowed).is_err());
        assert!(
            export_allowed(&old, 0, &allowed)
                .unwrap()
                .records
                .is_empty()
        );

        incoming(&other, later, &before).unwrap();
        assert_eq!(prune(&other, &old.id()).unwrap(), 2);
        let before_tampering = other.revision().unwrap();
        let page = export_allowed(&founder, 0, &allowed).unwrap();
        let mut forged = page.clone();
        forged.records[1].proof = forged.records[0].proof.clone();
        assert!(incoming(&other, forged, &allowed).is_err());
        assert!(incoming(&other, accepted, &allowed).is_err());
        assert_eq!(other.revision().unwrap(), before_tampering);
        assert_eq!(incoming(&other, page, &allowed).unwrap(), 2);
        assert_eq!(preference(&other, "theme"), "dark");
        drop(other);
        let other = open(&dir, "offline");
        assert_eq!(prune(&other, &old.id()).unwrap(), 0);
        let relayed = export_allowed(&other, 0, &allowed).unwrap();
        assert_eq!(relayed.records.len(), 2);
        assert_eq!(incoming(&founder, relayed, &allowed).unwrap(), 0);
    }

    #[test]
    fn profile_removal_beats_offline_rename_and_key_rotation_in_either_order() {
        let dir = tempfile::tempdir().unwrap();
        let original = open(&dir, "original");
        let offline = open(&dir, "offline");
        let founder = original.id();
        let allowed = active(&founder, &[&original, &offline]);
        let id = crate::uid();
        let key = format!("credential:{id}");
        let profile = |name: &str| json!({"accountId":id,"name":name,"agent":"fake"});
        let secret = |credential: &str| json!({"credential":credential,"agent":"fake"});
        original.put("account", &id, &profile("Fixture")).unwrap();
        original
            .put("account", &key, &secret("dummy-initial"))
            .unwrap();
        let initial = export_allowed(&original, 0, &allowed).unwrap();
        incoming(&offline, initial.clone(), &allowed).unwrap();

        original.put("account", &id, &Value::Null).unwrap();
        original.put("account", &key, &Value::Null).unwrap();
        let removed = export_allowed(&original, 0, &allowed).unwrap();
        assert_eq!(removed.records.len(), 1);
        assert_eq!(removed.records[0].id, id);

        // Simulate a disconnected machine with much later logical timestamps.
        offline.observe(100).unwrap();
        offline
            .put("account", &key, &secret("dummy-rotated"))
            .unwrap();
        offline.put("account", &id, &profile("Renamed")).unwrap();
        let renamed = export_allowed(&offline, 0, &allowed).unwrap();
        let highest = renamed.records.iter().map(|r| r.stamp).max().unwrap();
        for (name, first, last) in [
            ("removed-first", &removed, &renamed),
            ("removed-last", &renamed, &removed),
        ] {
            let replica = open(&dir, name);
            let allowed = active(&founder, &[&original, &offline, &replica]);
            incoming(&replica, initial.clone(), &allowed).unwrap();
            incoming(&replica, first.clone(), &allowed).unwrap();
            incoming(&replica, last.clone(), &allowed).unwrap();
            assert_eq!(incoming(&replica, renamed.clone(), &allowed).unwrap(), 0);
            assert!(replica.get::<Value>("account", &id).is_err());
            assert!(replica.get::<Value>("account", &key).is_err());
            let records = export_allowed(&replica, 0, &allowed).unwrap().records;
            assert_eq!(records.len(), 1);
            assert_eq!(records[0].id, id);
            assert_eq!(records[0].body, "null");
            change(&replica, "theme", "dark");
            let after = export_allowed(&replica, 0, &allowed).unwrap();
            assert!(
                after
                    .records
                    .iter()
                    .any(|r| r.kind == "preference" && r.stamp > highest)
            );
        }

        // Even in a mixed page, the key cannot survive the profile tombstone.
        let mut mixed = removed.clone();
        mixed.records.insert(0, renamed.records[0].clone());
        incoming(&offline, mixed, &allowed).unwrap();
        assert_eq!(
            export_allowed(&offline, 0, &allowed).unwrap().records.len(),
            1
        );
        // A stale key on disk must never be relayed beside a removed profile.
        offline
            .put("account", &key, &secret("dummy-orphan"))
            .unwrap();
        assert_eq!(
            export_allowed(&offline, 0, &allowed).unwrap().records.len(),
            1
        );
    }

    #[test]
    fn legacy_private_patches_cannot_be_sent_or_forwarded_and_do_not_stall_sync() {
        let temp = tempfile::tempdir().unwrap();
        let a = open(&temp, "origin");
        let b = open(&temp, "replica");
        let founder = a.id();
        let allowed = active(&founder, &[&a, &b]);
        let export_old = |id: &str, path: &str| {
            let patch = json!({"ownerId":founder,"threadId":"thread","turnId":id,
                "files":[{"path":path,"status":"modified","patch":"fake-private-value","truncated":false}],
                "preexisting":[],"available":true});
            a.put("patch", id, &patch).unwrap();
        };
        export_old("old", ".env");
        let legacy: Record = a
            .conn
            .query_row(
                "SELECT kind,id,stamp,writer,body,sig FROM records WHERE kind='patch' AND id='old'",
                [],
                |row| {
                    Ok(Record {
                        kind: row.get(0)?,
                        id: row.get(1)?,
                        stamp: row.get(2)?,
                        writer: row.get(3)?,
                        body: row.get(4)?,
                        sig: row.get(5)?,
                        proof: None,
                    })
                },
            )
            .unwrap();
        let root = temp.path().join("checkout");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("single"), "test").unwrap();
        std::fs::hard_link(root.join("single"), temp.path().join("alias")).unwrap();
        a.remember("checkout", "thread", &root).unwrap();
        a.remember(
            "checkoutIdentity",
            "thread",
            &crate::threads::identity(&root).unwrap(),
        )
        .unwrap();
        export_old("alias", "single");
        change(&a, "theme", "dark");
        let mut page = export_allowed(&a, 0, &allowed).unwrap();
        assert_eq!(page.through, a.revision().unwrap());
        assert_eq!(page.records.len(), 1);
        assert_eq!(page.records[0].kind, "preference");
        // Simulate an older client that still exports a signed sensitive patch.
        page.records.insert(0, legacy);
        assert_eq!(incoming(&b, page, &allowed).unwrap(), 1);
        assert!(b.get::<Patch>("patch", "old").is_err());
        assert_eq!(preference(&b, "theme"), "dark");
        assert_eq!(export_allowed(&b, 0, &allowed).unwrap().records.len(), 1);
    }

    #[test]
    fn large_records_page_without_losing_changes_between_pages() {
        let dir = tempfile::tempdir().unwrap();
        let db = open(&dir, "paging");
        let founder = db.id();
        let allowed = active(&founder, &[&db]);
        let text = "\\".repeat((MAX_BODY - 512) / 2);
        let patch = |id: &str, text: &str| json!({"ownerId":db.id(),"turnId":id,"threadId":"t","files":[{"path":"fixture.txt","status":"modified","patch":text,"truncated":false}],"preexisting":[],"available":true});
        for id in ["a", "b"] {
            db.put("patch", id, &patch(id, &text)).unwrap();
        }
        let page = export_allowed(&db, 0, &allowed).unwrap();
        assert!(page.more);
        assert_eq!(page.records.len(), 1);
        assert!(serde_json::to_vec(&page).unwrap().len() < 8 * 1024 * 1024);
        db.put("patch", "a", &patch("a", "updated")).unwrap();
        let tail = export_allowed(&db, page.through, &allowed).unwrap();
        assert!(!tail.more);
        assert_eq!(tail.records.len(), 2);
        assert_eq!(tail.records[0].id, "b");
        assert_eq!(tail.records[1].id, "a");
        assert_eq!(tail.through, db.revision().unwrap());
    }
}
