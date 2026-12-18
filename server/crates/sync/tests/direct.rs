//! Simulate a restart and an offline founder using only the public protocol.
//! Each endpoint has its own ephemeral identity. Wire and persisted state
//! cross a JSON boundary before being used on another device.

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use iroh_base::SecretKey;
use lil_code_sync::{Error, Group, PendingInvite, PullPlan, Redemption, Signed, listen_address};
use serde::{Serialize, de::DeserializeOwned};
use std::net::SocketAddr;

type Request = lil_code_sync::Request<(), ()>;
type Reply = lil_code_sync::Reply<(), ()>;

fn roundtrip<T: Serialize + DeserializeOwned>(value: &T) -> T {
    serde_json::from_slice(&serde_json::to_vec(value).unwrap()).unwrap()
}

struct Device {
    key: SecretKey,
    id: String,
    address: SocketAddr,
}

impl Device {
    fn new(port: u16) -> Self {
        let key = SecretKey::generate();
        Self {
            id: key.public().to_string(),
            key,
            address: ([127, 0, 0, 1], port).into(),
        }
    }

    fn fresh(&self) -> Group {
        Group::new(&self.key, self.address).unwrap()
    }

    fn reopen(&self, snapshot: &Signed) -> Group {
        Group::restore(roundtrip(snapshot), self.id.clone()).unwrap()
    }

    fn redeem<'a>(&'a self, code: &'a str) -> Redemption<'a> {
        Redemption::parse(code, &self.id, self.address).unwrap()
    }

    fn pair(&self, group: Group, other: &Self) -> (Group, Group) {
        let (code, pending) = group
            .invite(&[other.address.port() as u8; 32], 100)
            .unwrap();
        let redemption = other.redeem(&code);
        assert_eq!(redemption.destination(), (self.id.as_str(), self.address));
        let Request::Join(request) = roundtrip(&Request::Join(redemption.request())) else {
            panic!("expected a pairing request")
        };
        let admission = group
            .admit(&self.key, pending, &other.id, request, 101)
            .unwrap();
        assert!(admission.consumed.is_some());
        let reply = Reply::Members(admission.group.signed().clone());
        let joined = redemption.welcome(roundtrip(&reply)).unwrap();
        (admission.group, joined)
    }
}

#[test]
fn only_a_never_paired_device_may_change_its_listen_address() {
    let host = Device::new(12001);
    let guest = Device::new(12002);
    let previous = ([127, 0, 0, 1], 12000).into();
    let ephemeral = ([127, 0, 0, 1], 0).into();
    let other_ip = ([127, 0, 0, 2], 0).into();
    assert_eq!(listen_address(None, None), ephemeral);
    assert_eq!(listen_address(Some(previous), None), previous);
    assert_eq!(listen_address(Some(previous), Some(ephemeral)), previous);
    assert_eq!(listen_address(Some(previous), Some(other_ip)), other_ip);
    assert_eq!(
        listen_address(Some(previous), Some(host.address)),
        host.address
    );

    let group = Group::new(&host.key, previous).unwrap();
    let rebound = group.rebind(&host.key, host.address).unwrap().unwrap();
    assert_eq!(rebound.route(&host.id).unwrap().0, host.address);
    let (paired, _) = host.pair(rebound, &guest);
    assert_eq!(
        host.reopen(paired.signed())
            .rebind(&host.key, previous)
            .err(),
        Some(Error::AddressChanged)
    );
    // Removing the last peer does not reset the signed address.
    let alone = paired.revoke(&host.key, &guest.id).unwrap();
    assert_eq!(
        alone.rebind(&host.key, previous).err(),
        Some(Error::AddressChanged)
    );
}

#[test]
fn malformed_codes_are_rejected_before_dialing() {
    let host = Device::new(12001);
    let guest = Device::new(12002);
    let token = B64.encode([1; 32]);
    let (code, _) = host.fresh().invite(&[1; 32], 50).unwrap();
    assert_eq!(
        code,
        format!("lil-code:1:{}:{}:{token}", host.id, host.address)
    );
    let padded = format!(" {code}\n");
    assert_eq!(
        guest.redeem(&padded).destination(),
        (host.id.as_str(), host.address)
    );
    assert_eq!(
        Redemption::parse(&code, &host.id, guest.address).err(),
        Some(Error::PairingFailed)
    );
    for bad in [
        code.replace("lil-code:1:", "lil-code:2:"),
        code.replace(&host.id, "unparseable"),
        code.replace("127.0.0.1", "0.0.0.0"),
        code.replace(":12001:", ":0:"),
        code.replace(&token, "truncated"),
        format!("{code}:trailing"),
    ] {
        assert_eq!(
            Redemption::parse(&bad, &guest.id, guest.address).err(),
            Some(Error::PairingFailed)
        );
    }
}

#[test]
fn lost_welcome_survives_restart_but_replay_is_bound_to_one_endpoint() {
    let host = Device::new(12001);
    let guest = Device::new(12002);
    let stranger = Device::new(12003);
    let owner = host.fresh();
    let token = B64.encode([7; 32]);
    let (code, active) = owner.invite(&[7; 32], 100).unwrap();
    assert_eq!(active.expires_at(), 300_100);
    assert!(!serde_json::to_string(&active).unwrap().contains(&token));
    assert_eq!(
        owner.can_join(Some(&active), 101),
        Err(Error::AlreadyPaired)
    );
    assert!(owner.can_join(Some(&active), active.expires_at()).is_ok());

    let request = guest.redeem(&code).request();
    let first = owner
        .admit(&host.key, active, &guest.id, request, 101)
        .unwrap();
    let used = first.consumed.unwrap();
    let retry = |peer: &str, address, now| {
        let request = Redemption::parse(&code, peer, address).unwrap().request();
        let pending: PendingInvite = roundtrip(&used);
        host.reopen(first.group.signed())
            .admit(&host.key, pending, peer, request, now)
    };
    for result in [
        retry(&stranger.id, guest.address, 102),
        retry(&guest.id, stranger.address, 102),
        retry(&guest.id, guest.address, used.expires_at()),
    ] {
        assert_eq!(result.err(), Some(Error::PairingFailed));
    }
    let replay = retry(&guest.id, guest.address, 102).unwrap();
    assert!(replay.consumed.is_none());
    assert_eq!(replay.group.generation(), 1);
    assert_eq!(first.group.route(&guest.id), replay.group.route(&guest.id));

    let reply = || Reply::Members(roundtrip(replay.group.signed()));
    let wrong_host = code.replace(&host.address.to_string(), &stranger.address.to_string());
    assert_eq!(
        guest.redeem(&wrong_host).welcome(reply()).err(),
        Some(Error::PairingFailed)
    );
    let wrong_device = Redemption::parse(&code, &guest.id, stranger.address).unwrap();
    assert_eq!(
        wrong_device.welcome(reply()).err(),
        Some(Error::PairingFailed)
    );
    let joined = guest.redeem(&code).welcome(reply()).unwrap();
    assert_eq!(joined.founder(), host.id);
    assert_eq!(joined.can_join(None, 103), Err(Error::AlreadyPaired));
    assert_eq!(joined.invite(&[7; 32], 104).err(), Some(Error::Forbidden));
    assert_eq!(
        joined.revoke(&guest.key, &host.id).err(),
        Some(Error::Forbidden)
    );
}

#[test]
fn a_forwarded_roster_cannot_restore_a_revoked_member_even_after_restart() {
    let host = Device::new(12101);
    let mini = Device::new(12102);
    let phone = Device::new(12103);
    let (owner, mini_group) = host.pair(host.fresh(), &mini);
    let (owner, phone_group) = host.pair(owner, &phone);

    // The founder sleeps before the mini learns of the phone. The phone
    // presents the founder's signed roster over its own connection.
    let before = owner.signed().clone();
    let phone_pull: Request = phone_group.pull(&mini.id, 0).unwrap();
    let Request::Pull {
        membership,
        after: 0,
    } = roundtrip(&phone_pull)
    else {
        panic!("expected the phone's first pull")
    };
    let PullPlan::Page {
        group,
        changed: true,
    } = mini_group.plan_pull(&phone.id, membership).unwrap()
    else {
        panic!("expected a newer founder-signed membership")
    };
    assert_eq!(group.route(&phone.id).unwrap().0, phone.address);
    let revoked = owner.revoke(&host.key, &phone.id).unwrap();
    let updated = group
        .refresh(&host.id, roundtrip(revoked.signed()))
        .unwrap();
    let current = || mini.reopen(updated.signed());
    assert!(current().removed().contains(&phone.id));
    assert_eq!(current().route(&phone.id).err(), Some(Error::Forbidden));
    assert_eq!(
        current().plan_pull(&phone.id, before.clone()).err(),
        Some(Error::Forbidden)
    );
    assert_eq!(
        current().check_generation(&phone.id, updated.generation()),
        Err(Error::Forbidden)
    );
    assert_eq!(
        current().check_generation(&host.id, 2),
        Err(Error::StaleGroup)
    );
    assert_eq!(
        phone
            .reopen(&before)
            .refresh(&host.id, roundtrip(revoked.signed()))
            .err(),
        Some(Error::Forbidden)
    );
    assert!(matches!(
        current().plan_pull(&host.id, before.clone()),
        Ok(PullPlan::Members(_))
    ));

    let (code, active) = revoked.invite(&[8; 32], 104).unwrap();
    let request = phone.redeem(&code).request();
    assert_eq!(
        revoked
            .admit(&host.key, active, &phone.id, request, 105)
            .err(),
        Some(Error::PairingFailed)
    );

    // A founder restored from a stale backup can produce valid signatures
    // with a higher generation that omit a revocation already seen locally.
    let (fork, _) = host.pair(host.reopen(&before), &Device::new(12104));
    let (fork, _) = host.pair(fork, &Device::new(12105));
    assert!(fork.generation() > updated.generation());
    assert_eq!(
        current().refresh(&host.id, fork.into_signed()).err(),
        Some(Error::StaleGroup)
    );
}

#[test]
fn a_copied_signature_or_an_unrelated_founder_cannot_authorize_a_pull() {
    let host = Device::new(12201);
    let mini = Device::new(12202);
    let other = Device::new(12203);
    let (owner, local) = host.pair(host.fresh(), &mini);
    assert_eq!(mini.reopen(local.signed()).into_peers().len(), 1);

    // A real active peer can copy the current signature but cannot use it
    // with another set of signed endpoints, even at the same generation.
    let mut forged = serde_json::to_value(owner.signed()).unwrap();
    forged["roster"]["members"][&mini.id] = serde_json::json!(other.address);
    let forged = serde_json::from_value(forged).unwrap();
    assert_eq!(
        mini.reopen(local.signed())
            .plan_pull(&host.id, forged)
            .err(),
        Some(Error::Forbidden)
    );

    // A valid, newer group includes both endpoints but has a different
    // founder. The local profile must retain its original trust anchor.
    let (foreign, _) = other.pair(other.fresh(), &mini);
    let (foreign, _) = other.pair(foreign, &host);
    assert_eq!(
        local.plan_pull(&host.id, foreign.into_signed()).err(),
        Some(Error::Forbidden)
    );
}
