use super::*;
use crate::{Provider, sessions::FileIdentity, uid};
use lil_code_protocol::Access;
use std::{
    mem::discriminant,
    path::{Path, PathBuf},
};
use zeroize::Zeroizing;

fn task(saved: Option<(&str, &str)>) -> Task {
    Task {
        provider: Provider::CodexKey(Arc::new(Zeroizing::new("fixture-key".into()))),
        prompt: String::new(),
        image_urls: vec![],
        cwd: PathBuf::new(),
        access: Access::None,
        session: saved.map(|pair| serde_json::to_string(&pair).unwrap()),
        model: None,
        effort: None,
    }
}

fn scope(profile: &Path) -> Arc<Identity> {
    Arc::new(Identity {
        profile: profile.to_owned(),
        owner: "owner".into(),
        account: "account".into(),
        caller: "caller".into(),
        project: None,
        folder: PathBuf::new(),
        model: None,
        effort: None,
        access: Access::None,
        kind: discriminant(&task(None).provider),
        image: FileIdentity {
            device: 1,
            inode: 2,
            change: (0, 0),
            size: 1,
        },
        network: false,
        login: None,
    })
}

#[test]
fn reopened_home_keeps_capacity_for_dormant_members() {
    let profile = tempfile::tempdir().unwrap();
    let scope = scope(profile.path());
    let groups = Groups::default();
    let home = uid();
    let restored = |name: &str| {
        groups.admit(
            scope.clone(),
            &uid(),
            &uid(),
            &mut task(Some((&home, name))),
        )
    };
    let first = restored("one").unwrap();
    let new = groups
        .admit(scope.clone(), &uid(), &uid(), &mut task(None))
        .unwrap();
    assert!(!Arc::ptr_eq(&first.group, &new.group));
    let others: Vec<_> = ["two", "three", "four"]
        .into_iter()
        .map(|id| restored(id).unwrap())
        .collect();
    assert!(others.iter().all(|x| Arc::ptr_eq(&x.group, &first.group)));
    assert!(restored("extra").is_err());
}

#[test]
fn reset_cannot_claim_a_dormant_groups_home() {
    let profile = tempfile::tempdir().unwrap();
    let scope = scope(profile.path());
    let groups = Groups::default();
    let first = uid();
    std::fs::create_dir_all(profile.path().join("workers").join(&first)).unwrap();
    let fresh = groups
        .admit(scope.clone(), &first, &uid(), &mut task(None))
        .unwrap();
    assert_ne!(fresh.group.home, first);
    let prior = groups
        .admit(scope, &uid(), &uid(), &mut task(Some((&first, "original"))))
        .unwrap();
    assert_eq!(prior.group.home, first);
}

#[test]
fn elevated_first_member_does_not_block_restoring_its_sibling() {
    let profile = tempfile::tempdir().unwrap();
    let groups = Groups::default();
    // The first thread previously supplied the shared no-access home. After
    // a restart it switches to read while a sibling resumes the old session.
    let project = uid();
    let mut elevated = scope(profile.path());
    let auth = Arc::get_mut(&mut elevated).unwrap();
    auth.access = Access::Read;
    auth.project = Some(project.clone());
    let mut original = scope(profile.path());
    Arc::get_mut(&mut original).unwrap().project = Some(project);
    let first = uid();
    let mut read = task(None);
    read.access = Access::Read;
    let active = groups.admit(elevated, &first, &uid(), &mut read).unwrap();
    let sibling = groups
        .admit(original, &uid(), &uid(), &mut task(Some((&first, "saved"))))
        .unwrap();
    assert_eq!(sibling.group.home, first);
    assert!(!Arc::ptr_eq(&active.group, &sibling.group));
    assert!(lock(&active.group.members).process.is_some());
}

#[test]
fn opening_a_project_does_not_rotate_an_unrelated_group_early() {
    let profile = tempfile::tempdir().unwrap();
    let groups = Groups::default();
    let original = scope(profile.path());
    let home = uid();
    let active = groups
        .admit(original.clone(), &home, &uid(), &mut task(None))
        .unwrap();
    let second = uid();
    for _ in 1..PROJECT_TURNS {
        let mut sibling = groups
            .admit(
                original.clone(),
                &second,
                &uid(),
                &mut task(Some((&home, "saved"))),
            )
            .unwrap();
        sibling.complete = true;
    }
    let mut project = scope(profile.path());
    Arc::get_mut(&mut project).unwrap().access = Access::Read;
    let mut read = task(None);
    read.access = Access::Read;
    let _new = groups.admit(project, &uid(), &uid(), &mut read).unwrap();
    let restored = groups
        .admit(original, &second, &uid(), &mut task(Some((&home, "saved"))))
        .unwrap();
    assert!(Arc::ptr_eq(&restored.group, &active.group));
}

#[test]
fn rotate_at_the_limit_even_when_a_sibling_is_active() {
    let profile = tempfile::tempdir().unwrap();
    let scope = scope(profile.path());
    let groups = Groups::default();
    let home = uid();
    let sibling = groups
        .admit(scope.clone(), &home, &uid(), &mut task(None))
        .unwrap();
    let id = uid();
    for _ in 1..TURNS {
        let mut turn = groups
            .admit(
                scope.clone(),
                &id,
                &uid(),
                &mut task(Some((&home, "saved"))),
            )
            .unwrap();
        assert!(Arc::ptr_eq(&sibling.group, &turn.group));
        turn.complete = true;
    }
    let fresh = groups
        .admit(scope.clone(), &uid(), &uid(), &mut task(None))
        .unwrap();
    assert!(!Arc::ptr_eq(&sibling.group, &fresh.group));
    assert!(lock(&sibling.group.members).process.is_none());
    drop(sibling);
    let resumed = groups
        .admit(scope, &id, &uid(), &mut task(Some((&home, "saved"))))
        .unwrap();
    assert_eq!(resumed.group.home, home);
}

#[test]
fn only_the_latest_claim_can_retire_a_worker_after_finalization() {
    let profile = tempfile::tempdir().unwrap();
    let scope = scope(profile.path());
    let groups = Groups::default();
    let thread = uid();
    let mut first = groups
        .admit(scope.clone(), &thread, "first", &mut task(None))
        .unwrap();
    first.complete = true;
    let group = first.group.clone();
    drop(first);
    let mut second = groups
        .admit(
            scope,
            &thread,
            "second",
            &mut task(Some((&thread, "session"))),
        )
        .unwrap();
    assert!(Arc::ptr_eq(&group, &second.group));
    second.complete = true;
    drop(second);
    groups.retire(Some((&thread, "first")));
    groups.retire(Some(("other", "second")));
    assert!(lock(&group.members).process.is_some());
    groups.retire(Some((&thread, "second")));
    assert!(lock(&group.members).process.is_none());
}

#[test]
fn saved_native_ids_are_validated_before_opening_a_worker() {
    for ill_formed in [
        "not-json".to_owned(),
        serde_json::to_string(&("../other", "thread")).unwrap(),
        serde_json::to_string(&(uid(), "")).unwrap(),
        serde_json::to_string(&(uid(), "fixture-key")).unwrap(),
        serde_json::to_string(&(uid(), "a".repeat(257))).unwrap(),
    ] {
        let mut invalid = task(None);
        invalid.session = Some(ill_formed);
        assert!(saved_home(&mut invalid).is_err());
    }
}
