use super::*;

const ADDRESS: SocketAddr = SocketAddr::V4(std::net::SocketAddrV4::new(
    std::net::Ipv4Addr::LOCALHOST,
    12000,
));

#[test]
fn only_an_unpaired_device_may_change_its_listen_address() {
    let key = SecretKey::generate();
    let next = ([127, 0, 0, 1], 12001).into();
    let ephemeral = ([127, 0, 0, 1], 0).into();
    let other_ip = ([127, 0, 0, 2], 0).into();
    assert_eq!(listen_address(None, None), ephemeral);
    assert_eq!(listen_address(Some(ADDRESS), None), ADDRESS);
    assert_eq!(listen_address(Some(ADDRESS), Some(ephemeral)), ADDRESS);
    assert_eq!(listen_address(Some(ADDRESS), Some(other_ip)), other_ip);
    assert_eq!(listen_address(Some(ADDRESS), Some(next)), next);
    let group = Group::new(&key, ADDRESS).unwrap();
    let rebound = group.rebind(&key, next).unwrap().unwrap();
    assert_eq!(rebound.route(rebound.founder()).unwrap().0, next);
    let paired = rebound.signed.roster.advance(&key).unwrap();
    assert_eq!(
        paired.rebind(&key, ADDRESS).err(),
        Some(Error::AddressChanged)
    );
}

#[test]
fn signatures_cover_roster_order_and_do_not_override_local_constraints() {
    let key = SecretKey::generate();
    let founder = key.public().to_string();
    let other = SecretKey::generate();
    let group = Group::new(&key, ADDRESS).unwrap();
    let signed = group.signed();
    let message = format!(
        r#"["lil-code/members/1",{{"founder":"{founder}","generation":0,"members":{{"{founder}":"{ADDRESS}"}},"removed":[]}}]"#
    );
    assert_eq!(
        signed.signature,
        B64.encode(key.sign(message.as_bytes()).to_bytes())
    );
    assert_eq!(
        signed.verify(&other.public().to_string()),
        Err(Error::Forbidden)
    );
    assert_eq!(
        signed.roster.clone().sign(&other).err(),
        Some(Error::Forbidden)
    );

    let mut altered = signed.clone();
    altered.roster.generation = 1;
    assert_eq!(altered.verify(&founder), Err(Error::Forbidden));
    let mut malformed = signed.clone();
    malformed.signature = "not-base64!".into();
    assert_eq!(malformed.verify(&founder), Err(Error::Forbidden));

    let mut overlap = signed.roster.clone();
    overlap.removed.insert(founder.clone());
    assert_eq!(
        overlap.sign(&key).unwrap().signed.verify(&founder),
        Err(Error::Forbidden)
    );
    for address in [
        "0.0.0.0:100",
        "255.255.255.255:20",
        "224.0.0.1:1",
        "127.0.0.1:0",
        "[::1]:30",
    ] {
        let mut invalid = signed.roster.clone();
        invalid
            .members
            .insert(founder.clone(), address.parse().unwrap());
        assert_eq!(
            invalid.sign(&key).unwrap().signed.verify(&founder),
            Err(Error::Forbidden)
        );
    }
}

#[test]
fn membership_limits_apply_on_issue_and_verification() {
    let key = SecretKey::generate();
    let mut roster = Group::new(&key, ADDRESS).unwrap().signed.roster;
    for _ in 1..MAX_GROUP {
        roster
            .members
            .insert(SecretKey::generate().public().to_string(), ADDRESS);
    }
    let full = roster.clone().sign(&key).unwrap();
    assert!(full.signed.verify(full.founder()).is_ok());
    assert_eq!(full.invite(&[1; 32], 10).err(), Some(Error::GroupFull));

    roster
        .members
        .insert(SecretKey::generate().public().to_string(), ADDRESS);
    let oversized = roster.clone().sign(&key).unwrap();
    assert_eq!(
        oversized.signed.verify(oversized.founder()),
        Err(Error::Forbidden)
    );
    roster.removed.insert("x".repeat(MAX_ROSTER_BYTES));
    assert_eq!(roster.sign(&key).err(), Some(Error::RosterTooLarge));
}

#[test]
fn device_identity_has_one_spelling_for_members_and_revocations() {
    let key = SecretKey::from_bytes(&[1; 32]).public();
    let canonical = key.to_string();
    assert_eq!(device_key(&canonical), Some(key));
    assert_eq!(device_key(&canonical.to_ascii_uppercase()), None);
    assert_eq!(device_key(""), None);
}
