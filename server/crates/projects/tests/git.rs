//! Git reviews, selected writes and bounded helpers through the public API.
mod support;

use lil_code_projects::{Error, run_helper};
use lil_code_protocol::{GitBranchChange, GitCommit, GitSelection};
use std::{
    fs,
    process::Command,
    time::{Duration, Instant},
};
use support::Repo;

fn draft(state: String) -> GitSelection {
    GitSelection {
        request_id: "select".into(),
        project_id: "project".into(),
        thread_id: None,
        expected_state: state,
        paths: vec!["draft.txt".into()],
    }
}

fn topic(state: String) -> GitBranchChange {
    GitBranchChange {
        request_id: "branch".into(),
        project_id: "project".into(),
        thread_id: None,
        expected_state: state,
        name: "topic".into(),
    }
}

#[test]
fn branch_stage_and_commit_only_the_selected_reviewed_bytes() {
    let repo = Repo::new();
    let git = || repo.root.git(&repo.root).unwrap();
    let status = || git().status("project", None).unwrap();

    let first = status();
    assert_eq!(first.branch.as_deref(), Some("main"));
    git().create_branch(&topic(first.state)).unwrap();
    assert_eq!(git().branches().unwrap().branch.as_deref(), Some("main"));
    git().switch_branch(&topic(status().state)).unwrap();
    assert_eq!(status().branch.as_deref(), Some("topic"));

    fs::write(repo.path.join("draft.txt"), "approved\n").unwrap();
    fs::write(repo.path.join("outside-review"), "unselected\n").unwrap();
    git().stage(&draft(status().state)).unwrap();
    assert!(status().staged_patch.contains("+approved"));
    git().unstage(&draft(status().state)).unwrap();
    assert!(status().staged_patch.is_empty());
    git().stage(&draft(status().state)).unwrap();
    let review = status();
    assert!(!review.staged_patch.contains("unselected"));
    let request = GitCommit {
        request_id: "commit".into(),
        project_id: "project".into(),
        thread_id: None,
        expected_state: review.state.clone(),
        message: "reviewed change".into(),
        author_name: "Fixture".into(),
        author_email: "fixture@example.invalid".into(),
    };
    let result = git().commit(&request).unwrap();
    assert_eq!(result.commit, repo.git(&["rev-parse", "HEAD"]));
    assert_eq!(repo.git(&["show", "HEAD:draft.txt"]), "approved");
    assert_eq!(repo.git(&["show", "main:draft.txt"]), "base");
    assert_eq!(repo.git(&["status", "--porcelain"]), "?? outside-review");
}

#[test]
fn stale_or_cross_scope_selections_never_reach_the_index() {
    let repo = Repo::new();
    let git = || repo.root.git(&repo.root).unwrap();
    fs::write(repo.path.join("draft.txt"), "reviewed\n").unwrap();
    let reviewed = git().status("project", None).unwrap();
    for (project, thread) in [("other", None), ("project", Some("thread"))] {
        assert!(matches!(
            git().stage(&GitSelection {
                project_id: project.into(),
                thread_id: thread.map(String::from),
                ..draft(reviewed.state.clone())
            }),
            Err(Error::StaleGitState)
        ));
    }
    let write = git();
    fs::write(repo.path.join("draft.txt"), "external\n").unwrap();
    assert!(matches!(
        write.stage(&draft(reviewed.state.clone())),
        Err(Error::StaleGitState)
    ));
    assert!(matches!(
        git().stage(&draft(reviewed.state)),
        Err(Error::StaleGitState)
    ));
    assert_eq!(repo.git(&["show", ":draft.txt"]), "base");
    assert_eq!(repo.root.read_file("draft.txt").unwrap().text, "external\n");
}

#[test]
fn local_origin_and_branch_verification_refuse_a_second_push_target() {
    let repo = Repo::new();
    let deadline = Instant::now() + Duration::from_secs(5);
    repo.git(&[
        "config",
        "remote.origin.url",
        "https://github.com/fixture/project.git",
    ]);
    let check = |head: &str| {
        repo.root
            .check_github_head(&repo.root, "fixture/project", "main", head, deadline)
    };
    let head = repo.git(&["rev-parse", "HEAD"]);
    check(&head).unwrap();
    assert_eq!(check(&"0".repeat(40)), Err(Error::StaleHead));
    repo.git(&[
        "config",
        "remote.origin.pushurl",
        "https://github.com/fixture/other.git",
    ]);
    assert_eq!(check(&head), Err(Error::RepositoryMismatch));
}

#[test]
fn adding_a_filter_after_review_blocks_the_index_write() {
    let repo = Repo::new();
    let git = || repo.root.git(&repo.root).unwrap();
    fs::write(repo.path.join("draft.txt"), "changed\n").unwrap();
    let state = git().status("project", None).unwrap().state;
    let write = git();
    repo.git(&["config", "filter.fixture.clean", "false"]);
    assert_eq!(write.stage(&draft(state)), Err(Error::UnsafeGitConfig));
    assert_eq!(repo.git(&["show", ":draft.txt"]), "base");
}

#[test]
fn unstage_preserves_an_index_updated_after_review() {
    let repo = Repo::new();
    let git = || repo.root.git(&repo.root).unwrap();
    let file = repo.path.join("draft.txt");
    fs::write(&file, "reviewed\n").unwrap();
    repo.git(&["add", "draft.txt"]);
    let state = git().status("project", None).unwrap().state;
    let write = git();

    fs::write(&file, "newer\n").unwrap();
    repo.git(&["add", "draft.txt"]);

    assert_eq!(write.unstage(&draft(state)), Err(Error::StaleGitState));
    assert_eq!(repo.git(&["show", ":draft.txt"]), "newer");
}

#[test]
fn switch_rejects_a_branch_that_moved_after_review() {
    let repo = Repo::new();
    let git = || repo.root.git(&repo.root).unwrap();
    repo.git(&["branch", "topic"]);
    repo.git(&["commit", "--allow-empty", "-qm", "second"]);
    let state = git().status("project", None).unwrap().state;
    let write = git();

    repo.git(&["branch", "-f", "topic", "HEAD"]);
    assert_eq!(
        write.switch_branch(&topic(state)),
        Err(Error::StaleGitState)
    );
    assert_eq!(repo.git(&["branch", "--show-current"]), "main");
}

#[test]
fn a_failed_switch_can_change_files_before_git_updates_head() {
    let repo = Repo::new();
    let git = || repo.root.git(&repo.root).unwrap();
    repo.git(&["branch", "topic"]);
    fs::write(repo.path.join("draft.txt"), "main\n").unwrap();
    repo.git(&["commit", "-qam", "second"]);

    // Git can install the target index and files, then fail to write the
    // HEAD reflog. A nonzero exit alone cannot authorize a second switch.
    let log = repo.path.join(".git/logs/HEAD");
    fs::remove_file(&log).unwrap();
    fs::create_dir(&log).unwrap();
    fs::write(log.join("occupied"), "").unwrap();
    let before = git().status("project", None).unwrap();
    let result = git().switch_branch(&topic(before.state.clone()));
    let after = git().status("project", None).unwrap();
    assert_eq!(after.branch, before.branch);
    assert_ne!(after.state, before.state);
    assert_eq!(repo.git(&["show", ":draft.txt"]), "base");
    assert_eq!(repo.root.read_file("draft.txt").unwrap().text, "base\n");
    assert_eq!(result.unwrap_err().code(), "git_uncertain");
}

#[test]
fn deadline_applies_while_reading_and_after_stdout_closes() {
    let root = tempfile::tempdir().unwrap();
    for script in ["exec /bin/sleep 10", "exec 1>&-; exec /bin/sleep 10"] {
        let mut cmd = Command::new("/bin/sh");
        cmd.env_clear()
            .current_dir(root.path())
            .args(["-c", script]);
        let start = Instant::now();
        let deadline = start + Duration::from_millis(200);
        let result = run_helper(&mut cmd, &[], 1024, deadline);
        assert_eq!(result, Err(Error::GitUnavailable));
        assert!(Instant::now() >= deadline);
        assert!(start.elapsed() < Duration::from_secs(5));
    }
}

#[test]
fn commands_can_stream_output_before_consuming_all_input() {
    let root = tempfile::tempdir().unwrap();
    let mut cmd = Command::new("/bin/cat");
    cmd.env_clear().current_dir(root.path());
    let bytes = vec![b'x'; 512 * 1024];
    let result = run_helper(
        &mut cmd,
        &bytes,
        bytes.len(),
        Instant::now() + Duration::from_secs(3),
    )
    .unwrap();
    assert!(result == bytes);
}
