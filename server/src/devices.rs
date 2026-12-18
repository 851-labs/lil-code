//! One group per profile. Only its founding device changes the roster.
//! Membership is independent of API client grants and provider processes.
//! A join invitation pins the inviter's iroh identity and carries a single-use
//! high-entropy secret. The QR encodes exactly the same invitation string.
use crate::{
    App, Change,
    api::Call,
    db::Db,
    error::{Error, Result},
    replica::{self, Batch},
    threads::now,
    token,
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use iroh::{PublicKey, Signature};
use lil_code_protocol::{Ack, Device, Devices, Empty, Invitation, Invite, Join, RemoveDevice};
use qrcode::{QrCode, render::svg};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    net::SocketAddr,
    sync::Arc,
    time::Duration,
};
use subtle::ConstantTimeEq;

const LIFETIME: u64 = 300_000;
const MAX_GROUP: usize = 64;

fn pairing_failed() -> Error {
    Error::conflict(
        "pairing_failed",
        "Check the invitation, device identity and connection",
    )
}
fn stale() -> Error {
    Error::conflict("stale_group", "Refresh group membership")
}
fn valid_addr(a: SocketAddr) -> bool {
    matches!(a,SocketAddr::V4(v) if v.port()!=0&&!v.ip().is_unspecified()&&!v.ip().is_multicast()&&!v.ip().is_broadcast())
}

#[derive(Serialize, Deserialize)]
struct PendingInvite {
    digest: [u8; 32],
    expires: u64,
    used: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Roster {
    founder: String,
    generation: u64,
    members: BTreeMap<String, SocketAddr>,
    removed: BTreeSet<String>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Signed {
    roster: Roster,
    signature: String,
}

impl Roster {
    fn bytes(&self) -> Result<Vec<u8>> {
        let bytes = serde_json::to_vec(&("lil-code/members/1", self))?;
        if bytes.len() > 2 * 1024 * 1024 {
            return Err(Error::invalid("Membership record exceeds 2 MiB"));
        }
        Ok(bytes)
    }
    fn authorize(&self, id: &str) -> Result<()> {
        if self.members.contains_key(id) {
            Ok(())
        } else {
            Err(Error::forbidden())
        }
    }
    fn founder(&self, db: &Db) -> Result<()> {
        if db.id() == self.founder {
            Ok(())
        } else {
            Err(Error::forbidden())
        }
    }
    fn allowed(&self) -> replica::Authority<'_> {
        replica::Authority {
            founder: &self.founder,
            active: self.members.keys().cloned().collect(),
            removed: &self.removed,
        }
    }
    fn sign(self, db: &Db) -> Result<Signed> {
        self.founder(db)?;
        let signature = B64.encode(db.key.sign(&self.bytes()?).to_bytes());
        Ok(Signed {
            roster: self,
            signature,
        })
    }
}
impl Signed {
    fn load(db: &Db) -> Result<Self> {
        db.local("group", "current")?.ok_or_else(Error::internal)
    }
    fn verify(&self, founder: &str) -> Result<()> {
        let r = &self.roster;
        if r.founder != founder
            || !r.members.contains_key(founder)
            || r.members.len() > MAX_GROUP
            || r.members.iter().any(|(k, a)| {
                k.parse::<PublicKey>().is_err() || r.removed.contains(k) || !valid_addr(*a)
            })
        {
            return Err(Error::forbidden());
        }
        let pk = founder
            .parse::<PublicKey>()
            .map_err(|_| Error::forbidden())?;
        let raw = B64
            .decode(&self.signature)
            .map_err(|_| Error::forbidden())?;
        let sig = Signature::try_from(raw.as_slice()).map_err(|_| Error::forbidden())?;
        pk.verify(&r.bytes()?, &sig).map_err(|_| Error::forbidden())
    }
    // Called under the same SQLite transaction as the authorization change.
    fn install(&self, db: &Db) -> Result<()> {
        let r = &self.roster;
        r.authorize(&db.id())?;
        for id in &r.removed {
            replica::prune(db, id)?;
        }
        db.conn.execute(
            "DELETE FROM private WHERE kind IN ('cursor','syncTime')",
            [],
        )?;
        db.remember("group", "current", self)
    }
    fn newer_than(&self, local: &Signed, db: &Db, peer: &str) -> Result<bool> {
        let current = &local.roster;
        if self.roster.generation <= current.generation {
            current.authorize(peer)?;
            return Ok(false);
        }
        self.verify(&current.founder)?;
        self.roster.authorize(peer)?;
        if current
            .removed
            .iter()
            .any(|id| !self.roster.removed.contains(id))
        {
            return Err(stale());
        }
        self.install(db)?;
        Ok(true)
    }
}

/// Pin the exact founder-signed membership at both ends of a live call.
/// No peer-supplied address can override the local roster.
pub(crate) fn route(db: &Db, peer: &str) -> Result<(SocketAddr, String)> {
    let local = Signed::load(db)?;
    local.verify(&local.roster.founder)?;
    local.roster.authorize(&db.id())?;
    let address = local
        .roster
        .members
        .get(peer)
        .ok_or_else(Error::forbidden)?;
    Ok((*address, local.signature))
}

pub fn address(db: &Db, requested: Option<SocketAddr>) -> Result<SocketAddr> {
    let cached: Option<SocketAddr> = db.local("group", "listen")?;
    if let Some(a) = requested {
        if a.port() == 0
            && let Some(was) = cached
            && a.ip() == was.ip()
        {
            return Ok(was);
        }
        return Ok(a);
    }
    Ok(cached.unwrap_or_else(|| ([127, 0, 0, 1], 0).into()))
}
pub fn init(db: &Db, addr: SocketAddr) -> Result<()> {
    let tx = db.conn.unchecked_transaction()?;
    let id = db.id();
    if let Some(existing) = db.local::<Signed>("group", "current")? {
        existing.verify(&existing.roster.founder)?;
        if existing.roster.members.get(&id) != Some(&addr) {
            if existing.roster.generation != 0 {
                return Err(Error::conflict(
                    "address_changed",
                    "Restart with the original paired address",
                ));
            }
            let mut roster = existing.roster;
            roster.members.insert(id, addr);
            roster.sign(db)?.install(db)?;
            db.conn
                .execute("DELETE FROM private WHERE kind='invite'", [])?;
        }
    } else {
        Roster {
            founder: id.clone(),
            generation: 0,
            members: BTreeMap::from([(id, addr)]),
            removed: BTreeSet::new(),
        }
        .sign(db)?
        .install(db)?;
    }
    db.remember("group", "listen", &addr)?;
    tx.commit()?;
    Ok(())
}
pub fn can_join(db: &Db) -> Result<()> {
    let current = Signed::load(db)?;
    let pending = db
        .local::<PendingInvite>("invite", "active")?
        .is_some_and(|i| i.expires > now());
    if current.roster.generation != 0 || pending {
        return Err(Error::conflict(
            "already_paired",
            "Use an unpaired device without a pending invitation",
        ));
    }
    Ok(())
}
impl Call<'_> {
    pub(crate) fn invite(&mut self, _p: Invite) -> Result<Invitation> {
        let group = Signed::load(self.db)?;
        group.roster.founder(self.db)?;
        if group.roster.members.len() >= MAX_GROUP {
            return Err(Error::invalid("Group is full"));
        }
        let secret = token();
        let code = format!(
            "lil-code:1:{}:{}:{}",
            self.db.id(),
            self.app.transport()?.address(),
            secret
        );
        let expires_at = now() + LIFETIME;
        let qr_svg = QrCode::new(&code)
            .map_err(|_| Error::internal())?
            .render::<svg::Color>()
            .min_dimensions(360, 360)
            .build();
        self.db.remember(
            "invite",
            "active",
            &PendingInvite {
                digest: *blake3::hash(secret.as_bytes()).as_bytes(),
                expires: expires_at,
                used: None,
            },
        )?;
        Ok(Invitation {
            code,
            qr_svg,
            expires_at,
        })
    }
    pub(crate) fn join(&mut self, _: Join) -> Result<Ack> {
        can_join(self.db)?;
        self.welcome
            .take()
            .ok_or_else(pairing_failed)?
            .install(self.db)?;
        self.changed = Some(Change::Refresh);
        Ok(Ack { ok: true })
    }
    pub(crate) fn devices(&self, _: Empty) -> Result<Devices> {
        let r = Signed::load(self.db)?.roster;
        let mut devices = vec![];
        for (id, address) in r.members {
            let last_sync = self.db.local("syncTime", &id)?;
            devices.push(Device {
                device_id: id,
                address: address.to_string(),
                last_sync,
            });
        }
        Ok(Devices {
            device_id: self.db.id(),
            founder_id: r.founder,
            devices,
            revoked: r.removed.into_iter().collect(),
        })
    }
    pub(crate) fn revoke_device(&mut self, p: RemoveDevice) -> Result<Ack> {
        let mut r = Signed::load(self.db)?.roster;
        r.founder(self.db)?;
        if p.device_id == r.founder {
            return Err(Error::invalid("The founder cannot remove itself"));
        }
        r.members.remove(&p.device_id).ok_or_else(Error::missing)?;
        // Retained rows carry separate attestations. A large history never
        // has to fit into the membership document or even one sync page.
        replica::freeze(self.db, &p.device_id)?;
        r.removed.insert(p.device_id);
        r.generation += 1;
        r.sign(self.db)?.install(self.db)?;
        self.db
            .conn
            .execute("DELETE FROM private WHERE kind='invite'", [])?;
        self.changed = Some(Change::Refresh);
        Ok(Ack { ok: true })
    }
}

#[derive(Serialize, Deserialize)]
enum Request {
    Remote(Box<crate::remote::Packet>),
    Join {
        secret: String,
        address: SocketAddr,
    },
    Pull {
        membership: Signed,
        after: i64,
    },
    Push {
        generation: u64,
        after: i64,
        batch: Batch,
    },
}
#[derive(Serialize, Deserialize)]
enum Reply {
    Remote(crate::remote::Reply),
    Members(Signed),
    Page {
        generation: u64,
        after: i64,
        batch: Batch,
    },
    Stored,
}

fn admit(db: &Db, peer: String, address: SocketAddr, secret: &str) -> Result<Signed> {
    let mut active = db
        .local::<PendingInvite>("invite", "active")?
        .ok_or_else(pairing_failed)?;
    if !valid_addr(address)
        || secret.len() != 43
        || now() >= active.expires
        || !bool::from(
            active
                .digest
                .ct_eq(blake3::hash(secret.as_bytes()).as_bytes()),
        )
    {
        return Err(pairing_failed());
    }
    let signed = Signed::load(db)?;
    let mut r = signed.roster;
    r.founder(db)?;
    if peer == r.founder || r.removed.contains(&peer) {
        return Err(pairing_failed());
    }
    // An identical authenticated retry can recover a lost welcome. Another
    // device cannot redeem this invitation, even with the original code.
    if let Some(used) = active.used {
        if used != peer || r.members.get(&peer) != Some(&address) {
            return Err(pairing_failed());
        }
        return r.sign(db);
    }
    if r.members.len() >= MAX_GROUP {
        return Err(pairing_failed());
    }
    active.used = Some(peer.clone());
    db.remember("invite", "active", &active)?;
    r.members.insert(peer, address);
    r.generation += 1;
    let signed = r.sign(db)?;
    signed.install(db)?;
    Ok(signed)
}

fn cursor(db: &Db, peer: &str) -> Result<i64> {
    Ok(db.local("cursor", peer)?.unwrap_or_default())
}
fn receive(db: &Db, peer: &str, generation: u64, after: i64, batch: Batch) -> Result<bool> {
    let group = Signed::load(db)?.roster;
    group.authorize(peer)?;
    if group.generation != generation || cursor(db, peer)? != after || batch.through < after {
        return Err(stale());
    }
    let through = batch.through;
    let count = replica::apply(db, batch, &group.allowed())?;
    if through > after {
        db.remember("cursor", peer, &through)?;
    }
    Ok(count > 0)
}
impl App {
    fn transport(&self) -> Result<&crate::transport::Transport> {
        self.net.as_ref().ok_or(Error::conflict(
            "offline",
            "Start this profile with sync enabled",
        ))
    }
    async fn exchange(&self, id: &str, address: SocketAddr, msg: Request) -> Result<Reply> {
        let pk = id.parse().map_err(|_| pairing_failed())?;
        let bytes = self
            .transport()?
            .request(pk, address, serde_json::to_vec(&msg)?)
            .await
            .map_err(|_| pairing_failed())?;
        serde_json::from_slice(&bytes).map_err(|_| pairing_failed())
    }
    pub async fn redeem(&self, me: &str, code: String) -> Result<Signed> {
        if code.len() > 256 {
            return Err(pairing_failed());
        }
        let parts: Vec<_> = code.trim().split(':').collect();
        let ["lil-code", "1", id, ip, port, secret] = parts.as_slice() else {
            return Err(pairing_failed());
        };
        if *id == me || secret.len() != 43 {
            return Err(pairing_failed());
        }
        let remote = format!("{ip}:{port}")
            .parse()
            .map_err(|_| pairing_failed())?;
        let addr = self.transport()?.address();
        let Reply::Members(s) = self
            .exchange(
                id,
                remote,
                Request::Join {
                    secret: secret.to_string(),
                    address: addr,
                },
            )
            .await?
        else {
            return Err(pairing_failed());
        };
        s.verify(id)?;
        if s.roster.members.get(me) != Some(&addr) || s.roster.members.get(*id) != Some(&remote) {
            return Err(pairing_failed());
        }
        Ok(s)
    }
    pub(crate) async fn send_remote(
        &self,
        id: &str,
        address: SocketAddr,
        request: crate::remote::Packet,
    ) -> Result<crate::remote::Reply> {
        self.transport()?;
        match self
            .exchange(id, address, Request::Remote(Box::new(request)))
            .await
        {
            Ok(Reply::Remote(reply)) => Ok(reply),
            _ => Err(crate::remote::unavailable()),
        }
    }
    fn incoming(self: &Arc<Self>, peer: String, packet: &[u8]) -> Result<Vec<u8>> {
        let request: Request = serde_json::from_slice(packet)?;
        if let Request::Remote(command) = request {
            // Remote commands use the same receipt transaction as local calls.
            if packet.len() > crate::api::MAX_BODY + 1024 {
                return Err(Error::invalid("Oversized remote command"));
            }
            let reply = self
                .receive_remote(&peer, *command)
                .map_err(|e| e.1.to_owned());
            return Ok(serde_json::to_vec(&Reply::Remote(reply))?);
        }
        let db = self.lock()?;
        let tx = db.conn.unchecked_transaction()?;
        let mut changed = false;
        let reply = match request {
            Request::Remote(_) => unreachable!("handled before the sync transaction"),
            Request::Join { secret, address } => {
                let s = admit(&db, peer.clone(), address, &secret)?;
                changed = true;
                Reply::Members(s)
            }
            Request::Pull { membership, after } => {
                let mut group = Signed::load(&db)?;
                if membership.newer_than(&group, &db, &peer)? {
                    changed = true;
                    group = membership.clone()
                }
                group.roster.authorize(&peer)?;
                if group.signature != membership.signature {
                    Reply::Members(group)
                } else {
                    let batch = replica::export_allowed(&db, after, &group.roster.allowed())?;
                    Reply::Page {
                        generation: group.roster.generation,
                        after: cursor(&db, &peer)?,
                        batch,
                    }
                }
            }
            Request::Push {
                generation,
                after,
                batch,
            } => {
                changed = receive(&db, &peer, generation, after, batch)?;
                Reply::Stored
            }
        };
        tx.commit()?;
        if changed {
            self.notify(Change::Refresh)
        }
        Ok(serde_json::to_vec(&reply)?)
    }

    fn sync_result(&self, id: &str, from: i64, reply: Reply) -> Result<(bool, Option<Request>)> {
        let db = self.lock()?;
        let tx = db.conn.unchecked_transaction()?;
        match reply {
            Reply::Members(s) => {
                if !s.newer_than(&Signed::load(&db)?, &db, id)? {
                    return Err(stale());
                }
                tx.commit()?;
                self.notify(Change::Refresh);
                Ok((true, None))
            }
            Reply::Page {
                generation,
                after,
                batch,
            } => {
                let more = batch.more;
                let changed = receive(&db, id, generation, from, batch)?;
                let local = Signed::load(&db)?;
                let batch = replica::export_allowed(&db, after, &local.roster.allowed())?;
                let again = more || batch.more;
                let push = (batch.through > after).then_some(Request::Push {
                    generation,
                    after,
                    batch,
                });
                tx.commit()?;
                if changed {
                    self.notify(Change::Refresh)
                }
                Ok((again, push))
            }
            _ => Err(stale()),
        }
    }
    async fn sync_peer(self: &Arc<Self>, id: &str, address: SocketAddr) -> Result<()> {
        // Never retain the SQLite guard across network I/O. An overlapping
        // exchange that already advanced our cursor makes this page stale.
        for _ in 0..16 {
            let (membership, from) = {
                let db = self.lock()?;
                let m = Signed::load(&db)?;
                m.roster.authorize(id)?;
                (m, cursor(&db, id)?)
            };
            let version = membership.roster.generation;
            let reply = self
                .exchange(
                    id,
                    address,
                    Request::Pull {
                        membership,
                        after: from,
                    },
                )
                .await?;
            let app = self.clone();
            let peer = id.to_owned();
            let (more, push) =
                tokio::task::spawn_blocking(move || app.sync_result(&peer, from, reply))
                    .await
                    .map_err(|_| Error::internal())??;
            if let Some(request) = push {
                {
                    let db = self.lock()?;
                    let current = Signed::load(&db)?.roster;
                    current.authorize(id)?;
                    if current.generation != version {
                        return Err(stale());
                    }
                }
                if !matches!(self.exchange(id, address, request).await?, Reply::Stored) {
                    return Err(stale());
                }
            }
            if !more {
                let db = self.lock()?;
                let current = Signed::load(&db)?.roster;
                current.authorize(id)?;
                if current.generation != version {
                    return Err(stale());
                }
                // Record only successful exchanges. Coalesce idle writes so an
                // idle group doesn't force one FULL WAL sync per peer per second.
                let last = db.local::<u64>("syncTime", id)?.unwrap_or(0);
                if now().saturating_sub(last) >= 30_000 {
                    db.remember("syncTime", id, &now())?;
                }
                break;
            }
        }
        Ok(())
    }
    pub fn start_network(self: &Arc<Self>) {
        let app = Arc::downgrade(self);
        let Some(net) = self.net.clone() else { return };
        let stop = self.shutdown.clone();
        tokio::spawn(async move {
            tokio::select! {
                _=stop.cancelled()=>net.close().await,
                _=net.clone().serve(move|peer,bytes|app.upgrade()?.incoming(peer.to_string(),&bytes).ok())=>{}
            }
        });
        let stop = self.shutdown.clone();
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            // Fairly queue dials and leave one slot for explicit pairing.
            let slots = Arc::new(tokio::sync::Semaphore::new(7));
            let mut working = BTreeSet::new();
            let mut tasks = tokio::task::JoinSet::new();
            loop {
                tokio::select! {
                    _=stop.cancelled()=>break,
                    _=tokio::time::sleep(Duration::from_secs(1))=>{}
                }
                let Some(app) = weak.upgrade() else { break };
                while let Some(done) = tasks.try_join_next() {
                    if let Ok(id) = done {
                        working.remove(&id);
                    }
                }
                let Some((me, members)) = app
                    .lock()
                    .ok()
                    .and_then(|db| Some((db.id(), Signed::load(&db).ok()?.roster.members)))
                else {
                    continue;
                };
                for (id, address) in members {
                    if id == me || !working.insert(id.clone()) {
                        continue;
                    }
                    let weak = weak.clone();
                    let slots = slots.clone();
                    tasks.spawn(async move {
                        if let Ok(_permit) = slots.acquire_owned().await
                            && let Some(app) = weak.upgrade()
                        {
                            let _ = app.sync_peer(&id, address).await;
                        }
                        id
                    });
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Providers, open};

    #[test]
    fn expired_invites_and_modified_rosters_are_rejected() {
        let root = tempfile::tempdir().unwrap();
        let db = Db::open(&root.path().join("device"), "sample pairing test profile").unwrap();
        let addr = SocketAddr::from(([127, 0, 0, 1], 12345));
        init(&db, addr).unwrap();
        let secret = token();
        let peer = iroh::SecretKey::generate().public().to_string();
        db.remember(
            "invite",
            "active",
            &PendingInvite {
                digest: *blake3::hash(secret.as_bytes()).as_bytes(),
                expires: now().saturating_sub(1),
                used: None,
            },
        )
        .unwrap();
        assert!(admit(&db, peer.clone(), addr, &secret).is_err());
        let mut current = Signed::load(&db).unwrap();
        assert!(!current.roster.members.contains_key(&peer));
        current.roster.members.insert(peer.clone(), addr);
        current.roster.generation += 1;
        assert!(current.verify(&db.id()).is_err());
        assert!(
            current
                .newer_than(&Signed::load(&db).unwrap(), &db, &peer)
                .is_err()
        );
        assert_eq!(Signed::load(&db).unwrap().roster.generation, 0);
    }

    #[tokio::test]
    async fn dropping_router_releases_port_and_offline_retains_bound_address() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("device");
        let password = "only a local device test";
        let bind = SocketAddr::from(([127, 0, 0, 1], 0));
        let (router, _, control) = open(&path, password, Providers::default(), Some(bind), false)
            .await
            .unwrap();
        let addr = control.0.upgrade().unwrap().transport().unwrap().address();
        drop(router);
        let guard = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Ok(socket) = std::net::UdpSocket::bind(addr) {
                    break socket;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .unwrap();
        let (router, _, offline) = open(&path, password, Providers::default(), None, true)
            .await
            .unwrap();
        assert!(offline.0.upgrade().unwrap().transport().is_err());
        drop(router);
        drop(guard);
        let (router, _, again) = open(&path, password, Providers::default(), Some(bind), false)
            .await
            .unwrap();
        assert_eq!(
            again.0.upgrade().unwrap().transport().unwrap().address(),
            addr
        );
        drop(router);
    }
}
