//! Only temporary roots with synthetic histories and scrubbed environments.
use super::{
    baseline, changes, checked, git, prepare,
    review::{MAX_FILES, MAX_PATCH, MAX_REVIEW, capture},
    run, run_with_input,
};
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
    process::Command,
    time::{Duration, Instant},
};
use tempfile::TempDir;

fn local(root: &Path, args: &[&str]) -> Vec<u8> {
    checked(
        git(root).args(args),
        Instant::now() + Duration::from_secs(10),
    )
    .unwrap()
}

fn repo() -> TempDir {
    let root = tempfile::tempdir().unwrap();
    local(
        root.path(),
        &["init", "-q", "--template=", "--initial-branch=main"],
    );
    // Import an entirely synthetic history. Never use the caller's Git
    // identity, repository, templates or existing commits.
    fs::create_dir_all(root.path().join(".git/info")).unwrap();
    let data = concat!(
        "commit refs/heads/main\n",
        "committer Fixture <fixture@example.invalid> 1000000000 +0000\n",
        "data 5\nbase\n",
        "M 100644 inline tracked.txt\ndata 5\nbase\n",
        "M 100644 inline old.txt\ndata 5\ngone\n",
        "M 100644 inline .gitignore\ndata 8\nignored\n\ndone\n"
    );
    let output = run_with_input(
        git(root.path()).args(["fast-import", "--quiet", "--done"]),
        1024,
        Instant::now() + Duration::from_secs(10),
        Some(data.as_bytes()),
    )
    .unwrap();
    assert!(output.status.success());
    local(root.path(), &["reset", "--hard", "-q", "HEAD"]);
    root
}

#[test]
fn local_and_isolated_views_preserve_user_edits_and_skip_hooks() {
    let main = repo();
    let root = main.path();
    let out = tempfile::tempdir().unwrap();
    let destination = out.path().join("branches/first task");
    let sentinel = out.path().join("hook-fired");
    let hook = root.join(".git/hooks/post-checkout");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    fs::write(
        &hook,
        format!("#!/bin/sh\ntouch '{}'\n", sentinel.display()),
    )
    .unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(root.join("tracked.txt"), "local only").unwrap();
    let sha = prepare(root, &destination, "main").unwrap();
    assert_eq!(
        sha.as_bytes(),
        local(root, &["rev-parse", "main"]).trim_ascii()
    );
    assert_eq!(
        sha.as_bytes(),
        local(&destination, &["rev-parse", "HEAD"]).trim_ascii()
    );
    assert_eq!(
        local(&destination, &["rev-parse", "--abbrev-ref", "HEAD"]),
        b"HEAD\n"
    );
    assert!(!sentinel.exists());
    assert_eq!(
        fs::read_to_string(root.join("tracked.txt")).unwrap(),
        "local only"
    );
    assert_eq!(
        fs::read_to_string(destination.join("tracked.txt")).unwrap(),
        "base\n"
    );
    assert!(capture(&destination).unwrap().is_empty());
    fs::write(destination.join("tracked.txt"), "isolated").unwrap();
    assert!(
        capture(&destination).unwrap()[0]
            .patch
            .contains("+isolated")
    );
    assert!(prepare(root, &destination, "HEAD").is_err());
    assert_eq!(
        fs::read_to_string(destination.join("tracked.txt")).unwrap(),
        "isolated"
    );
}

#[test]
fn refuses_unsafe_refs_and_custom_filters_without_fallback() {
    let repo = repo();
    let root = repo.path();
    let out = tempfile::tempdir().unwrap();
    let target = out.path().join("worktree");
    for rev in [
        "",
        "--help",
        "main:tracked.txt",
        "@{upstream}",
        "main..missing",
        "no-such-branch",
        "main\n--force",
    ] {
        assert!(prepare(root, &target, rev).is_err());
        assert!(!target.exists());
    }
    assert!(prepare(root, &root.join("unsafe"), "main").is_err());
    local(root, &["config", "filter.sample.smudge", "false"]);
    assert_eq!(
        capture(root).err().unwrap().code(),
        "unsupported_git_config"
    );
    assert_eq!(
        prepare(root, &target, "main").unwrap_err().code(),
        "unsupported_git_config"
    );
    assert!(!target.exists());
}

#[test]
fn refuses_configured_hooks_and_includes_before_checkout() {
    let main = repo();
    let root = main.path();
    let out = tempfile::tempdir().unwrap();
    let path = out.path().join("task");
    local(root, &["config", "hook.sample.command", "false"]);
    local(root, &["config", "hook.sample.event", "post-checkout"]);
    assert_eq!(
        prepare(root, &path, "HEAD").unwrap_err().code(),
        "unsupported_git_config"
    );
    local(root, &["config", "--remove-section", "hook.sample"]);
    local(root, &["config", "include.path", "ignored-config"]);
    assert_eq!(
        prepare(root, &path, "HEAD").unwrap_err().code(),
        "unsupported_git_config"
    );
    assert!(!path.exists());
}

#[test]
fn review_combines_index_and_worktree_without_staging_or_running_tools() {
    let main = repo();
    let root = main.path();
    local(root, &["config", "diff.external", "false"]);
    local(root, &["config", "core.fsmonitor", "false"]);
    local(root, &["config", "diff.sample.textconv", "false"]);
    fs::write(
        root.join(".git/info/attributes"),
        "tracked.txt diff=sample\n",
    )
    .unwrap();
    fs::write(root.join("tracked.txt"), "staged\n").unwrap();
    fs::write(root.join("new file"), "new\n").unwrap();
    local(root, &["add", "--", "tracked.txt", "new file"]);
    let staged = local(root, &["ls-files", "--stage"]);
    fs::write(root.join("tracked.txt"), "working\n").unwrap();
    fs::remove_file(root.join("old.txt")).unwrap();
    fs::write(root.join("ignored"), "skip\n").unwrap();
    fs::write(root.join("--quiet"), "safe\n").unwrap();
    fs::write(root.join(":(glob)*"), "literal\n").unwrap();
    fs::write(root.join("binary.bin"), b"a\0b\0c").unwrap();
    let changes = capture(root).unwrap();
    assert_eq!(changes.len(), 6);
    let file = |name: &str| changes.iter().find(|f| f.path == name).unwrap();
    assert_eq!(file("tracked.txt").status, "modified");
    assert!(file("tracked.txt").patch.contains("-base\n+working"));
    assert_eq!(file("old.txt").status, "deleted");
    assert_eq!(file("new file").status, "added");
    assert_eq!(file("--quiet").status, "untracked");
    assert!(file("--quiet").patch.contains("+safe"));
    assert!(file(":(glob)*").patch.contains("+literal"));
    assert!(file("binary.bin").patch.contains("Binary files"));
    assert_eq!(local(root, &["ls-files", "--stage"]), staged);
}

#[test]
fn honours_checkout_boundaries_and_bounds_large_text() {
    let main = repo();
    let root = main.path();
    let other = tempfile::tempdir().unwrap();
    let outside = other.path().join("outside");
    fs::write(&outside, "DO NOT READ").unwrap();
    symlink(&outside, root.join("link")).unwrap();
    fs::write(root.join("large"), vec![b'x'; MAX_PATCH * 2]).unwrap();
    let sub = root.join("sub");
    fs::create_dir(&sub).unwrap();
    assert!(capture(&sub).unwrap().is_empty());
    let changes = capture(root).unwrap();
    let large = changes.iter().find(|f| f.path == "large").unwrap();
    assert!(large.truncated);
    assert!(large.patch.len() <= MAX_PATCH);
    let link = changes.iter().find(|f| f.path == "link").unwrap();
    assert!(link.patch.contains("outside"));
    assert!(!link.patch.contains("DO NOT READ"));
    assert!(serde_json::to_vec(&changes).unwrap().len() < MAX_REVIEW);
}

#[test]
fn unborn_head_includes_staged_and_untracked() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    local(
        root,
        &["init", "-q", "--template=", "--initial-branch=main"],
    );
    fs::write(root.join("a"), "index\n").unwrap();
    local(root, &["add", "a"]);
    fs::write(root.join("b"), "new\n").unwrap();
    let changes = capture(root).unwrap();
    assert_eq!(changes.len(), 2);
    assert_eq!(changes[0].status, "added");
    assert!(changes[0].patch.contains("+index"));
    assert_eq!(changes[1].status, "untracked");
}

#[test]
fn staged_delete_and_untracked_replacement_share_one_entry() {
    let main = repo();
    let root = main.path();
    local(root, &["rm", "--cached", "tracked.txt"]);
    fs::write(root.join("tracked.txt"), "replacement\n").unwrap();
    fs::write(root.join("-"), "dash\n").unwrap();
    let changes = capture(root).unwrap();
    assert_eq!(changes.len(), 2);
    assert!(changes[0].patch.contains("+dash"));
    assert_eq!(changes[1].status, "modified");
    assert!(changes[1].patch.contains("-base"));
    assert!(changes[1].patch.contains("+replacement"));
}

#[test]
fn reject_foreign_repository_pointer() {
    let main = repo();
    let foreign = tempfile::tempdir().unwrap();
    fs::write(
        foreign.path().join(".git"),
        format!("gitdir: {}\n", main.path().join(".git").display()),
    )
    .unwrap();
    assert!(capture(foreign.path()).is_err());
}

#[test]
fn bounds_escaped_review_size() {
    let main = repo();
    for i in 0..8 {
        fs::write(main.path().join(i.to_string()), vec![b'\t'; MAX_PATCH]).unwrap();
    }
    let changes = capture(main.path()).unwrap();
    assert!(changes.last().unwrap().truncated);
    assert!(serde_json::to_vec(&changes).unwrap().len() <= MAX_REVIEW);
}

#[test]
fn before_and_after_drop_unrelated_changes_and_mark_earlier_edits() {
    let main = repo();
    let root = main.path();
    fs::write(
        root.join("tracked.txt"),
        "prior unrelated line\nfirst edit\n",
    )
    .unwrap();
    fs::write(root.join("old.txt"), "unrelated staged work\n").unwrap();
    local(root, &["add", "old.txt"]);
    fs::write(root.join("other"), "private untracked\n").unwrap();
    let baseline = baseline(root).unwrap();
    let untouched = changes(root, &baseline).unwrap().unwrap();
    assert!(untouched.files.is_empty());
    assert!(untouched.preexisting.is_empty());
    fs::write(root.join("tracked.txt"), "prior unrelated line\nnew edit\n").unwrap();
    fs::write(root.join("new"), "new file\n").unwrap();
    let review = changes(root, &baseline).unwrap().unwrap();
    assert_eq!(review.files.len(), 2);
    assert_eq!(review.preexisting, ["tracked.txt"]);
    assert!(review.files[0].patch.contains("+new file"));
    let file = &review.files[1];
    assert_eq!(file.path, "tracked.txt");
    assert!(!file.truncated);
    assert!(
        file.patch.contains("-first edit\n+new edit"),
        "{}",
        file.patch
    );
    assert!(!file.patch.contains("prior unrelated line"));
    assert!(!file.patch.contains("-base"));
}

#[test]
fn unavailable_is_distinct_from_clean() {
    let plain = tempfile::tempdir().unwrap();
    assert!(
        changes(plain.path(), &baseline(plain.path()).unwrap())
            .unwrap()
            .is_none()
    );
    let main = repo();
    let start = baseline(main.path()).unwrap();
    assert!(
        changes(main.path(), &start)
            .unwrap()
            .unwrap()
            .files
            .is_empty()
    );
    assert!(changes(plain.path(), &start).unwrap().is_none());
}

#[test]
fn dirty_files_outside_budget_cannot_become_new_patches() {
    let main = repo();
    let root = main.path();
    for i in 0..MAX_FILES + 2 {
        fs::write(root.join(format!("existing-{i:03}")), b"other").unwrap();
    }
    fs::write(root.join("preexisting-big"), vec![b'Z'; MAX_PATCH + 1]).unwrap();
    let start = baseline(root).unwrap();
    fs::write(root.join("preexisting-big"), "different").unwrap();
    fs::write(root.join("z-created"), "created").unwrap();
    let after = changes(root, &start).unwrap().unwrap();
    assert_eq!(after.preexisting, ["preexisting-big"]);
    assert_eq!(after.files.len(), 2);
    assert_eq!(after.files[0].patch, "");
    assert!(after.files[0].truncated);
    assert_eq!(after.files[1].path, "z-created");
}

#[test]
fn review_sees_a_revert_and_a_deleted_untracked_file_without_copying_prior_text() {
    let main = repo();
    let root = main.path();
    fs::write(root.join("temporary"), "prior temporary text").unwrap();
    fs::write(root.join("tracked.txt"), "earlier\n").unwrap();
    let start = baseline(root).unwrap();
    fs::remove_file(root.join("temporary")).unwrap();
    fs::write(root.join("tracked.txt"), "base\n").unwrap();
    let after = changes(root, &start).unwrap().unwrap();
    assert_eq!(after.preexisting, ["temporary", "tracked.txt"]);
    assert_eq!(after.files[0].status, "deleted");
    assert_eq!(after.files[0].patch, "");
    assert!(after.files[0].truncated);
    assert!(after.files[1].patch.contains("-earlier\n+base"));
}

#[test]
fn repeated_turns_do_not_expose_junk_between_hunks_or_the_contents_of_a_link() {
    let main = repo();
    let root = main.path();
    local(root, &["config", "diff.interHunkContext", "10"]);
    let other = tempfile::tempdir().unwrap();
    let outside = other.path().join("target");
    fs::write(&outside, "private").unwrap();
    fs::write(root.join("new"), "first\nprivate gap\nlast\n").unwrap();
    fs::write(root.join("other"), "before").unwrap();
    let start = baseline(root).unwrap();
    fs::write(root.join("new"), "one\nprivate gap\ntwo\n").unwrap();
    fs::remove_file(root.join("other")).unwrap();
    symlink(&outside, root.join("other")).unwrap();
    let after = changes(root, &start).unwrap().unwrap();
    assert_eq!(after.preexisting, ["new", "other"]);
    assert!(after.files[0].patch.contains("+one"));
    assert!(after.files[0].patch.contains("+two"));
    assert!(!after.files[0].patch.contains("private gap"));
    assert_eq!(after.files[1].patch, "");
    assert!(after.files[1].truncated);
}

#[test]
fn pipe_limit_distinguishes_an_exact_fit_from_a_truncated_prefix() {
    let root = tempfile::tempdir().unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let echo = |bytes: &[u8]| {
        let mut cmd = Command::new("/bin/cat");
        cmd.env_clear().current_dir(root.path());
        run_with_input(&mut cmd, 3, deadline, Some(bytes)).unwrap()
    };
    let exact = echo(b"abc");
    assert!(exact.status.success());
    assert!(!exact.truncated);
    assert_eq!(exact.bytes, b"abc");
    let cut = echo(b"abcdef");
    assert!(cut.truncated);
    assert_eq!(cut.bytes, b"abcd");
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
        let result = run(&mut cmd, 1024, start + Duration::from_millis(200));
        assert!(result.is_err());
        assert!(start.elapsed() < Duration::from_secs(5));
    }
}

#[test]
fn new_protected_paths_are_omitted_without_hiding_verified_changes() {
    let fixture = repo();
    let root = fixture.path();
    let before = baseline(root).unwrap();
    fs::write(root.join(".env"), "fixture only").unwrap();
    assert!(changes(root, &before).unwrap().is_none());
    fs::write(root.join("tracked.txt"), "changed\n").unwrap();
    let result = changes(root, &before).unwrap().unwrap();
    assert!(result.omitted);
    assert_eq!(result.files.len(), 1);
    assert_eq!(result.files[0].path, "tracked.txt");
    assert!(!result.files[0].patch.contains("fixture only"));
}

#[test]
fn commands_can_stream_output_before_consuming_all_input() {
    let root = tempfile::tempdir().unwrap();
    let mut cmd = Command::new("/bin/cat");
    cmd.env_clear().current_dir(root.path());
    let bytes = vec![b'x'; 512 * 1024];
    let result = run_with_input(
        &mut cmd,
        bytes.len(),
        Instant::now() + Duration::from_secs(3),
        Some(&bytes),
    )
    .unwrap();
    assert!(result.status.success());
    assert!(!result.truncated);
    assert!(result.bytes == bytes);
}
