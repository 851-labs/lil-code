//! Exercise patch privacy, saved undo and cleanup across checkout lifetimes.
mod support;

use lil_code_projects::{Checkout, Checkpoint, CleanupScope, Error, identity};
use lil_code_protocol::PreviewRestore;
use std::{
    fs,
    os::unix::fs::symlink,
    time::{Duration, Instant},
};
use support::Repo;

#[test]
fn saved_checkpoint_round_trips_with_the_same_field_order() {
    let saved = concat!(
        r#"{"revision":"rev","entries":{"pathhash":{"parent":[1,2],"before":{"hash":"digest","#,
        r#""mode":420,"inode":[1,3],"group":4,"modified":[5,6],"changed":[7,8]},"after":null}}}"#,
    );
    let checkpoint: Checkpoint = serde_json::from_str(saved).unwrap();
    assert_eq!(serde_json::to_string(&checkpoint).unwrap(), saved);
}

#[test]
fn a_restored_checkpoint_undoes_only_the_reviewed_turn() {
    let repo = Repo::new();
    let path = repo.path.join("draft.txt");
    fs::write(&path, "unrelated edit\nfirst draft\n").unwrap();
    let before = repo.root.clone().baseline(true).unwrap();
    fs::write(&path, "unrelated edit\nsecond draft\n").unwrap();
    fs::write(repo.path.join(".env"), "withheld").unwrap();
    let review = before.finish().unwrap().unwrap();
    assert!(review.omitted);
    assert_eq!(review.preexisting, ["draft.txt"]);
    assert_eq!(review.files.len(), 1);
    let change = &review.files[0];
    assert!(!change.patch.contains("unrelated edit"));
    assert!(!change.patch.contains("withheld"));
    let saved = serde_json::to_string(&review.checkpoint.unwrap()).unwrap();
    assert!(!saved.contains("draft"));
    let request = PreviewRestore {
        project_id: "project".into(),
        thread_id: "thread".into(),
        turn_id: "turn".into(),
        path: change.path.clone(),
    };
    let plan = |turn| {
        let checkpoint: Checkpoint = serde_json::from_str(&saved).unwrap();
        checkpoint.plan(repo.root.clone(), &request, turn, change.clone())
    };
    let preview = plan("turn").unwrap().into_preview();
    assert_eq!(preview.action, "replace");
    assert_eq!(
        plan("later").unwrap().apply(&preview.expected_state),
        Err(Error::StaleState)
    );
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "unrelated edit\nsecond draft\n"
    );
    plan("turn")
        .unwrap()
        .apply(&preview.expected_state)
        .unwrap();
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "unrelated edit\nfirst draft\n"
    );
    assert!(matches!(plan("turn"), Err(Error::StaleState)));
    assert_eq!(repo.git(&["show", ":draft.txt"]), "base");
}

#[test]
fn review_sees_a_revert_and_a_deleted_untracked_file_without_copying_prior_text() {
    let repo = Repo::new();
    let temporary = repo.path.join("temporary");
    let tracked = repo.path.join("draft.txt");
    fs::write(&temporary, "prior temporary text").unwrap();
    fs::write(&tracked, "earlier\n").unwrap();
    let start = repo.root.baseline(false).unwrap();
    fs::remove_file(&temporary).unwrap();
    fs::write(&tracked, "base\n").unwrap();
    let after = start.finish().unwrap().unwrap();
    assert_eq!(after.preexisting, ["draft.txt", "temporary"]);
    assert_eq!(after.files.len(), 2);
    assert_eq!(after.files[0].path, "draft.txt");
    assert!(after.files[0].patch.contains("-earlier\n+base"));
    assert_eq!(after.files[1].path, "temporary");
    assert_eq!(after.files[1].status, "deleted");
    assert_eq!(after.files[1].patch, "");
    assert!(after.files[1].truncated);
}

#[test]
fn repeated_turns_do_not_expose_junk_between_hunks_or_the_contents_of_a_link() {
    let repo = Repo::new();
    repo.git(&["config", "diff.interHunkContext", "10"]);
    let outside = repo.path.with_file_name("target");
    fs::write(&outside, "private").unwrap();
    let new_file = repo.path.join("new");
    let other = repo.path.join("other");
    fs::write(&new_file, "first\nprivate gap\nlast\n").unwrap();
    fs::write(&other, "before").unwrap();
    let start = repo.root.baseline(false).unwrap();
    fs::write(&new_file, "one\nprivate gap\ntwo\n").unwrap();
    fs::remove_file(&other).unwrap();
    symlink(&outside, &other).unwrap();
    let after = start.finish().unwrap().unwrap();
    assert_eq!(after.preexisting, ["new", "other"]);
    assert_eq!(after.files.len(), 2);
    assert!(after.files[0].patch.contains("+one"));
    assert!(after.files[0].patch.contains("+two"));
    assert!(!after.files[0].patch.contains("private gap"));
    assert_eq!(after.files[1].patch, "");
    assert!(after.files[1].truncated);
}

#[test]
fn a_replacement_during_a_turn_never_supplies_the_diff() {
    let repo = Repo::new();
    let before = repo.root.clone().baseline(true).unwrap();
    let reopened = repo.root.git(&repo.root).unwrap();
    fs::rename(&repo.path, repo.path.with_file_name("moved")).unwrap();
    fs::create_dir(&repo.path).unwrap();
    fs::write(repo.path.join("draft.txt"), "replacement").unwrap();
    assert!(matches!(before.finish(), Err(Error::CheckoutUnavailable)));
    assert!(matches!(
        reopened.branches(),
        Err(Error::CheckoutUnavailable)
    ));
}

#[test]
fn cleanup_rechecks_membership_and_contents_while_holding_git_locks() {
    let repo = Repo::new();
    let destination = repo.path.with_file_name("task");
    let base = repo.root.prepare_worktree(&destination, "main").unwrap();
    let open = || Checkout::open(destination.clone(), identity(&destination).unwrap()).unwrap();
    let linked = open();
    let branches = linked.git(&repo.root).unwrap().branches().unwrap();
    assert_eq!(branches.head.as_deref(), Some(base.as_str()));
    assert!(branches.branch.is_none());
    let cleanup = |revision: &str| {
        linked.cleanup(
            &repo.root,
            &base,
            CleanupScope {
                owner: "task",
                revision,
                users: &[("task", revision.into())],
            },
            Instant::now() + Duration::from_secs(8),
        )
    };
    let state = cleanup("first").unwrap().expected_state().to_owned();
    assert!(matches!(
        cleanup("next").unwrap().reserve(&state),
        Err(Error::StaleState)
    ));
    let reserved = cleanup("first").unwrap().reserve(&state).unwrap();
    let admin = repo.path.join(".git/worktrees/task");
    assert!(admin.join("HEAD.lock").exists() && admin.join("index.lock").exists());
    let ignored = destination.join("ignored");
    fs::write(&ignored, "user data").unwrap();
    assert_eq!(reserved.remove(&open()), Err(Error::WorktreeChanged));
    assert_eq!(fs::read_to_string(&ignored).unwrap(), "user data");
    assert!(!admin.join("HEAD.lock").exists() && !admin.join("index.lock").exists());
    fs::remove_file(&ignored).unwrap();
    cleanup("first")
        .unwrap()
        .reserve(&state)
        .unwrap()
        .remove(&open())
        .unwrap();
    assert!(!destination.exists());
    assert_eq!(repo.git(&["rev-parse", "main"]), base);
}

#[test]
fn an_external_stage_after_the_restore_plan_invalidates_the_write() {
    let repo = Repo::new();
    let before = repo.root.clone().baseline(true).unwrap();
    let path = repo.path.join("draft.txt");
    fs::write(&path, "edited\n").unwrap();
    let review = before.finish().unwrap().unwrap();
    let saved = serde_json::to_string(&review.checkpoint.unwrap()).unwrap();
    let request = PreviewRestore {
        project_id: "project".into(),
        thread_id: "thread".into(),
        turn_id: "turn".into(),
        path: "draft.txt".into(),
    };
    let plan = || {
        let checkpoint: Checkpoint = serde_json::from_str(&saved).unwrap();
        checkpoint
            .plan(repo.root.clone(), &request, "turn", review.files[0].clone())
            .unwrap()
    };
    let preview = plan().into_preview();
    let confirmed = plan();
    repo.git(&["add", "--", "draft.txt"]);
    assert_eq!(
        confirmed.apply(&preview.expected_state),
        Err(Error::StaleState)
    );
    assert_eq!(repo.git(&["show", ":draft.txt"]), "edited");
    assert_eq!(fs::read_to_string(&path).unwrap(), "edited\n");
}

#[test]
fn cleanup_preserves_new_empty_directories_and_replaced_git_locks() {
    for replace_lock in [false, true] {
        let repo = Repo::new();
        let destination = repo.path.with_file_name("task");
        let base = repo.root.prepare_worktree(&destination, "main").unwrap();
        let linked = Checkout::open(destination.clone(), identity(&destination).unwrap()).unwrap();
        let plan = linked
            .cleanup(
                &repo.root,
                &base,
                CleanupScope {
                    owner: "task",
                    revision: "first",
                    users: &[("task", "first".into())],
                },
                Instant::now() + Duration::from_secs(8),
            )
            .unwrap();
        let state = plan.expected_state().to_owned();
        let reserved = plan.reserve(&state).unwrap();
        let keep = if replace_lock {
            let lock = repo.path.join(".git/worktrees/task/index.lock");
            fs::remove_file(&lock).unwrap();
            fs::write(&lock, "another writer").unwrap();
            lock
        } else {
            let empty = destination.join("empty");
            fs::create_dir(&empty).unwrap();
            empty
        };
        assert!(reserved.remove(&linked).is_err());
        assert!(keep.exists());
        assert!(destination.is_dir());
    }
}
