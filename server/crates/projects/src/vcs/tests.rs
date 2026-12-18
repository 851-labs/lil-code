use super::run_update;
use crate::Error;
use std::{
    process::Command,
    time::{Duration, Instant},
};

#[test]
fn a_lost_process_result_after_a_write_is_not_a_known_git_refusal() {
    let root = tempfile::tempdir().unwrap();
    let finish = |script| {
        let mut command = Command::new("/bin/sh");
        command
            .env_clear()
            .current_dir(root.path())
            .args(["-c", script]);
        run_update(&mut command, None, Instant::now() + Duration::from_secs(5))
    };
    assert_eq!(finish("exit 1"), Ok(false));
    assert_eq!(
        finish("echo changed >result; kill -TERM $$"),
        Err(Error::GitUncertain)
    );
    assert_eq!(
        std::fs::read_to_string(root.path().join("result")).unwrap(),
        "changed\n"
    );
}
