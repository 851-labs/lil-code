//! Real PTYs with isolated working directories. Exercise only the public API.

use base64::{Engine, engine::general_purpose::STANDARD};
use lil_code_terminal::{Error, Input, Origin, Registry, Size};
use std::{
    fs,
    os::unix::fs::MetadataExt,
    path::Path,
    thread,
    time::{Duration, Instant},
};
use tempfile::tempdir;

fn origin(root: &Path) -> Origin {
    let metadata = root.metadata().unwrap();
    Origin {
        client_id: "client".into(),
        project_id: "project".into(),
        thread_id: Some("thread".into()),
        directory: root.to_owned(),
        identity: (metadata.dev(), metadata.ino()),
    }
}

fn frame(data: &[u8]) -> Input {
    Input::decode(STANDARD.encode(data)).unwrap()
}

fn wait_for_exit(registry: &Registry) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while registry.running() {
        assert!(Instant::now() < deadline, "shell did not exit");
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn reconnect_replays_binary_output_size_and_exit_without_the_original_handle() {
    let temp = tempdir().unwrap();
    let registry = Registry::default();
    let (initial, opening) = registry
        .open(
            "shell".into(),
            origin(temp.path()),
            Size::new(80, 24).unwrap(),
        )
        .unwrap();
    assert_eq!(initial.thread_id.as_deref(), Some("thread"));
    assert_eq!((initial.columns, initial.rows, initial.cursor), (80, 24, 0));
    assert!(registry.list().is_empty());
    registry.publish(opening);
    let session = registry.get("shell").unwrap();
    assert!(registry.running());
    assert_eq!(session.origin().client_id, "client");
    for (cursor, limit) in [(0, Some(0)), (0, Some(65537)), (u64::MAX, None)] {
        assert!(matches!(
            session.read(cursor, limit),
            Err(Error::InvalidRead)
        ));
    }
    session.resize(Size::new(113, 31).unwrap()).unwrap();
    let command = b"test -t 0 && test -t 1 && stty size && printf '\\000\\377\\n'; exit 7\n";
    session.prepare_input(frame(command)).unwrap().deliver();
    drop(session);

    wait_for_exit(&registry);
    let session = registry.get("shell").unwrap();
    let done = session.info();
    assert_eq!(
        (done.columns, done.rows, done.exit_code),
        (113, 31, Some(7))
    );
    assert!(matches!(
        session.prepare_input(frame(b"x")),
        Err(Error::Exited)
    ));
    assert_eq!(
        session.resize(Size::new(80, 24).unwrap()),
        Err(Error::Exited)
    );

    let mut cursor = 0;
    let mut output = Vec::new();
    while cursor < done.cursor {
        let chunk = session.read(cursor, Some(7)).unwrap();
        assert!(!chunk.truncated);
        assert_eq!(chunk.start_cursor, cursor);
        let bytes = STANDARD.decode(chunk.data_base64).unwrap();
        assert!((1..=7).contains(&bytes.len()));
        assert_eq!(chunk.next_cursor, cursor + bytes.len() as u64);
        cursor = chunk.next_cursor;
        output.extend(bytes);
    }
    assert!(output.windows(6).any(|w| w == b"31 113"));
    assert!(output.windows(2).any(|w| w == [0, 255]));
    assert_eq!(
        STANDARD
            .decode(session.read(0, None).unwrap().data_base64)
            .unwrap(),
        output
    );
    assert!(session.read(cursor, None).unwrap().data_base64.is_empty());
    registry.close_where(|id, _| id == "shell");
    assert!(registry.get("shell").is_none());
}

#[test]
fn cancelling_input_releases_capacity_and_never_executes_the_bytes() {
    let temp = tempdir().unwrap();
    let registry = Registry::default();
    let (_, opening) = registry
        .open(
            "shell".into(),
            origin(temp.path()),
            Size::new(80, 24).unwrap(),
        )
        .unwrap();
    registry.publish(opening);
    let session = registry.get("shell").unwrap();
    let frames: Vec<_> = (0..16)
        .map(|_| {
            session
                .prepare_input(frame(b"echo cancelled > unexpected\n"))
                .unwrap()
        })
        .collect();
    assert!(matches!(
        session.prepare_input(frame(b"x")),
        Err(Error::Busy)
    ));
    drop(frames);
    session.prepare_input(frame(b"exit 0\n")).unwrap().deliver();
    wait_for_exit(&registry);
    assert_eq!(session.info().exit_code, Some(0));
    assert!(!temp.path().join("unexpected").exists());
}

#[test]
fn late_publication_cannot_revive_a_closed_or_replaced_shell() {
    let temp = tempdir().unwrap();
    let registry = Registry::default();
    let open = || {
        registry.open(
            "shell".into(),
            origin(temp.path()),
            Size::new(80, 24).unwrap(),
        )
    };
    drop(open().unwrap());
    let (_, cancelled) = open().unwrap();
    assert!(matches!(open(), Err(Error::Unavailable)));
    registry.close_where(|_, origin| origin.client_id == "client");
    let (_, replacement) = open().unwrap();
    registry.publish(cancelled);
    assert!(registry.get("shell").is_none());
    registry.publish(replacement);
    let stale = registry.get("shell").unwrap();
    let late = stale
        .prepare_input(frame(b"echo stale > unexpected\n"))
        .unwrap();
    registry.close_where(|_, origin| origin.project_id == "project");
    assert!(!stale.running());
    assert!(matches!(
        stale.prepare_input(frame(b"x")),
        Err(Error::Exited)
    ));
    let (_, last) = open().unwrap();
    registry.publish(last);
    late.deliver();
    let current = registry.get("shell").unwrap();
    current.prepare_input(frame(b"exit 0\n")).unwrap().deliver();
    wait_for_exit(&registry);
    assert_eq!(current.info().exit_code, Some(0));
    assert!(!temp.path().join("unexpected").exists());
}

#[test]
fn unpublished_shells_reserve_slots_and_shutdown_rejects_late_opens() {
    let temp = tempdir().unwrap();
    let registry = Registry::default();
    let open = |id: usize| {
        registry.open(
            id.to_string(),
            origin(temp.path()),
            Size::new(80, 24).unwrap(),
        )
    };
    let mut pending: Vec<_> = (0..16).map(|id| open(id).unwrap().1).collect();
    assert!(matches!(open(16), Err(Error::Limit)));
    assert!(registry.list().is_empty());
    drop(pending.pop());
    let (_, last) = open(16).unwrap();
    registry.shutdown();
    registry.publish(last);
    assert!(registry.list().is_empty());
    assert!(matches!(open(17), Err(Error::Unavailable)));
}

#[test]
fn directory_replacement_is_rejected_before_starting_the_shell() {
    let temp = tempdir().unwrap();
    let path = temp.path().join("checkout");
    fs::create_dir(&path).unwrap();
    let selected = origin(&path);
    fs::rename(&path, temp.path().join("original")).unwrap();
    fs::create_dir(&path).unwrap();
    let registry = Registry::default();
    assert!(matches!(
        registry.open("shell".into(), selected, Size::new(80, 24).unwrap()),
        Err(Error::Unavailable)
    ));
    assert!(registry.list().is_empty());
}

#[test]
fn input_and_dimensions_enforce_the_wire_limits() {
    assert!(Input::decode(STANDARD.encode([0; 16 * 1024])).is_ok());
    for invalid in [
        String::new(),
        "AA".into(),
        "!!!!".into(),
        STANDARD.encode([0; 16385]),
        STANDARD.encode([0; 16387]),
    ] {
        assert!(matches!(Input::decode(invalid), Err(Error::InvalidInput)));
    }
    assert!(Size::new(1, 1000).is_ok());
    for (columns, rows) in [(0, 1), (1, 0), (1001, 1), (1, 1001)] {
        assert!(matches!(Size::new(columns, rows), Err(Error::InvalidSize)));
    }
}
