use super::{Db, Error, Identity, remove};
use miso_store::kinds;

#[test]
fn only_a_known_refusal_can_restore_retired_checkout_authority() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("worktree");
    let profile = tmp.path().join("profile");
    let open = || Db::open(&profile, "temporary checkout test").unwrap();
    let db = open();
    let identities: [(&str, Identity); 2] = [("child", (1, 2)), ("owner", (1, 3))];
    for (id, identity) in identities {
        db.write_local(kinds::CHECKOUT, id, &path).unwrap();
        db.write_local(kinds::CHECKOUT_IDENTITY, id, &identity)
            .unwrap();
    }
    let users = db.checkout_users(&path).unwrap();
    let detached = |db: &Db| {
        assert!(db.checkout_users(&path).unwrap().is_empty());
        for (id, _) in identities {
            assert_eq!(db.read_local(kinds::CHECKOUT_IDENTITY, id).unwrap(), None);
        }
    };

    let refused = remove(&db, &path, users.clone(), || {
        detached(&db);
        Err(Error::WorktreeChanged)
    });
    assert_eq!(refused, Err(Error::WorktreeChanged));
    assert_eq!(db.checkout_users(&path).unwrap(), users);
    for (id, identity) in identities {
        assert_eq!(
            db.read_local(kinds::CHECKOUT_IDENTITY, id).unwrap(),
            Some(identity)
        );
    }

    let lost = remove(&db, &path, users, || {
        detached(&db);
        Err(Error::WorktreeUncertain)
    });
    assert_eq!(lost, Err(Error::WorktreeUncertain));
    detached(&db);
    drop(db);
    detached(&open());
}
