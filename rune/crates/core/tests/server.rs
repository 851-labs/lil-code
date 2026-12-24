//! Against a real server: discovery, authority, receipts and the stream.

use lil_rune_core::{
    Api, Authority, Failure, Prepared, Pulse, Recovery, connect_direct, follow, fresh_id, model,
    protocol::{methods::*, *},
    testing::{LossyProxy, Managed, Server},
};
use std::{sync::Arc, time::Duration};
use tokio::sync::mpsc;
use zeroize::Zeroizing;

fn start(prompt: &str, project: Option<&str>) -> StartThread {
    StartThread {
        request_id: fresh_id(),
        project_id: project.map(Into::into),
        location: Location::Local,
        agent: Some("fake".into()),
        account_id: None,
        model: None,
        effort: None,
        access: Access::None,
        prompt: prompt.into(),
        attachment_ids: vec![],
    }
}

async fn snapshot(api: &Api, thread: &str) -> model::Snapshot {
    let query = ThreadQuery {
        thread_id: thread.into(),
        before: None,
        limit: None,
    };
    model::read(&api.read_json(THREAD_READ, &query, None).await.unwrap()).unwrap()
}

#[tokio::test]
async fn an_exact_retry_returns_the_original_receipt() {
    let server = Server::start();
    let api = server.owner().await.unwrap();
    let mut input = start("hello", None);
    let item = Prepared::new(THREAD_START, &input, Authority::Owner, "Start").unwrap();
    let first: Receipt = api.command(&item).await.unwrap();
    let again: Receipt = api.command(&item).await.unwrap();
    assert_eq!(
        (&first.thread_id, &first.turn_id),
        (&again.thread_id, &again.turn_id)
    );

    input.prompt = "changed".into();
    let changed = Prepared::new(THREAD_START, &input, Authority::Owner, "Start").unwrap();
    let failure = api.send(&changed).await.unwrap_err();
    assert!(failure.is("request_conflict"), "{failure:?}");
    assert!(api.outbox.unresolved().is_empty());
}

#[tokio::test]
async fn a_lost_reply_is_saved_and_an_explicit_retry_never_repeats_it() {
    let server = Server::start();
    let proxy = LossyProxy::start(&server).await;
    let token = || Zeroizing::new(server.token.clone());
    let api = connect_direct(&proxy.url, token(), None, Some(server.dir.path()))
        .await
        .unwrap();
    proxy.lose_replies(true);
    let item = Prepared::new(THREAD_START, &start("hi", None), Authority::Owner, "Start").unwrap();
    let failure = api.send(&item).await.unwrap_err();
    assert_eq!(
        (&failure, failure.recovery()),
        (&Failure::Unconfirmed, Recovery::Confirm)
    );

    // A later launch finds the same bytes and recovers the original receipt.
    let api = server.owner().await.unwrap();
    let [saved] = &api.outbox.unresolved()[..] else {
        panic!("one unresolved command")
    };
    assert_eq!(saved.body(), item.body());
    let receipt: Receipt = api.command(saved).await.unwrap();
    let list = api.read_json(
        THREAD_LIST,
        &ThreadsQuery {
            project_id: None,
            include_archived: true,
        },
        None,
    );
    let list: model::Threads = model::read(&list.await.unwrap()).unwrap();
    assert_eq!(list.threads.len(), 1);
    assert_eq!(list.threads[0].thread_id, receipt.thread_id);
    assert!(api.outbox.unresolved().is_empty());
}

#[tokio::test]
async fn being_offline_never_settles_an_earlier_attempt() {
    let (server, data) = (Server::start(), tempfile::tempdir().unwrap());
    let token = Zeroizing::new(server.token.clone());
    let api = connect_direct(&server.url, token, None, Some(data.path()))
        .await
        .unwrap();
    drop(server);
    let item = Prepared::new(THREAD_START, &start("hi", None), Authority::Owner, "Start").unwrap();
    // The first attempt can meet a reset connection, which proves nothing.
    // Being offline afterwards doesn't settle that attempt.
    let first = api.send(&item).await.unwrap_err();
    let second = api.send(&item).await.unwrap_err();
    assert_eq!(
        (&second, second.recovery()),
        (&Failure::Offline, Recovery::Reconnect)
    );
    assert_eq!(
        api.outbox.unresolved().len(),
        usize::from(first.uncertain())
    );

    let unsent = Prepared::new(
        THREAD_START,
        &start("later", None),
        Authority::Owner,
        "Start",
    )
    .unwrap();
    assert_eq!(api.send(&unsent).await.unwrap_err(), Failure::Offline);
    assert!(
        api.outbox
            .unresolved()
            .iter()
            .all(|kept| kept.request_id != unsent.request_id)
    );
}

#[tokio::test]
async fn a_narrow_token_never_enables_what_it_cannot_do() {
    let server = Server::start();
    let project = server.project("sample").await;
    let api = server.scoped(&["read"], Some(&project)).await.unwrap();
    assert!(api.allows(THREAD_LIST, Some(&project)));
    assert!(!api.allows(TURN_START, Some(&project)) && !api.allows(ACCOUNT_SAVE, None));
    assert!(!api.allows(THREAD_LIST, Some("another")) && !api.unfiltered());
}

#[tokio::test]
async fn the_stream_reports_changes_and_loss() {
    let server = Server::start();
    let api = server.owner().await.unwrap();
    let (tx, mut rx) = mpsc::unbounded_channel();
    let task = tokio::spawn(follow(api.clone(), move |pulse| tx.send(pulse).is_ok()));
    assert!(matches!(rx.recv().await, Some(Pulse::Ready)));
    let item = Prepared::new(
        THREAD_START,
        &start("hello", None),
        Authority::Owner,
        "Start",
    )
    .unwrap();
    api.send(&item).await.unwrap();
    let next = tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .unwrap();
    assert!(matches!(next, Some(Pulse::Changed(_))));
    drop(server);
    let lost = async {
        while let Some(pulse) = rx.recv().await {
            if matches!(pulse, Pulse::Lost(_)) {
                return;
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(10), lost)
        .await
        .unwrap();
    task.abort();
}

#[tokio::test]
async fn a_managed_profile_uses_narrow_tokens_and_stops_cleanly() {
    let managed = Managed::new();
    let api = managed.connect().await.unwrap();
    let endpoint = api.endpoint().unwrap().clone();
    assert!(endpoint.started && api.unfiltered());
    let grant = api.grant.as_ref().unwrap();
    assert_eq!(grant.scopes, ["organize", "read"]);

    // A turn goes through the owner channel, then a second launch reattaches.
    let item = Prepared::new(
        THREAD_START,
        &start("hello", None),
        Authority::Owner,
        "Start",
    )
    .unwrap();
    let receipt: Receipt = api.command(&item).await.unwrap();
    let mut done = false;
    for _ in 0..400 {
        done = snapshot(&api, &receipt.thread_id)
            .await
            .thread
            .status
            .activity()
            == model::Activity::Finished;
        if done {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(done);
    let again: Arc<Api> = managed.connect().await.unwrap();
    assert!(!again.endpoint().unwrap().started);
    assert_eq!(again.grant.as_ref().unwrap().client_id, grant.client_id);
    managed.profile.stop(&endpoint).await.unwrap();
}

/// A registered folder on a managed profile, and a way to change its trust.
async fn bound(managed: &Managed, api: &Api) -> (String, serde_json::Value) {
    let folder = managed.dir.path().canonicalize().unwrap().join("sample");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("a.txt"), "hello").unwrap();
    let input = serde_json::json!({"requestId": fresh_id(), "path": folder, "name": "sample",
        "trusted": true});
    let input = serde_json::from_value(input).unwrap();
    let item = api.prepare(PROJECT_REGISTER, &input, None, "Add").unwrap();
    let made = api.send(&item).await.unwrap();
    let project = made["projectId"].as_str().unwrap().to_owned();
    let bind = serde_json::json!({"projectId": project, "path": folder, "trusted": true});
    (project, bind)
}

async fn files(api: &Api, project: &str) -> Result<serde_json::Value, Failure> {
    let input = serde_json::from_value(serde_json::json!({"projectId": project})).unwrap();
    api.read_json(FILE_LIST, &input, Some(project)).await
}

#[tokio::test]
async fn changing_a_project_folder_or_trust_does_not_strand_its_tools() {
    let managed = Managed::new();
    let api = managed.connect().await.unwrap();
    let (project, bind) = bound(&managed, &api).await;
    files(&api, &project).await.unwrap();

    // This app's own change gets new tokens.
    for trusted in [false, true] {
        let mut input = bind.clone();
        input["requestId"] = fresh_id().into();
        input["trusted"] = trusted.into();
        let input = serde_json::from_value(input).unwrap();
        let item = api.prepare(PROJECT_BIND, &input, None, "Change").unwrap();
        api.send(&item).await.unwrap();
    }
    files(&api, &project).await.unwrap();

    // Someone else's change ends access until a person says to go on.
    let other = managed.connect().await.unwrap();
    for trusted in [false, true] {
        let mut input = bind.clone();
        input["requestId"] = fresh_id().into();
        input["trusted"] = trusted.into();
        let input = serde_json::from_value(input).unwrap();
        let item = other.prepare(PROJECT_BIND, &input, None, "Change").unwrap();
        other.send(&item).await.unwrap();
    }
    for _ in 0..2 {
        assert!(files(&api, &project).await.unwrap_err().revoked());
    }
    api.renew_project(&project);
    files(&api, &project).await.unwrap();
    // The next launch remembers.
    let next = managed.connect().await.unwrap();
    files(&next, &project).await.unwrap();
}

#[tokio::test]
async fn a_command_from_before_access_was_renewed_is_never_sent_again() {
    let managed = Managed::new();
    let api = managed.connect().await.unwrap();
    let (project, _) = bound(&managed, &api).await;
    let input = serde_json::json!({"requestId": fresh_id(), "projectId": project,
        "path": "a.txt", "version": "x", "text": "changed"});
    let input = serde_json::from_value(input).unwrap();
    let item = api
        .prepare(FILE_WRITE, &input, Some(&project), "Save")
        .unwrap();
    assert!(api.repeatable(&item));
    api.renew_project(&project);
    assert!(!api.repeatable(&item));
    let failure = api.send(&item).await.unwrap_err();
    assert_eq!(failure, Failure::Superseded);
    assert!(failure.uncertain() && api.log().iter().all(|c| c.method != "file.write"));
}

#[tokio::test]
async fn a_taken_over_address_never_gets_a_token() {
    let managed = Managed::new();
    let api = managed.connect().await.unwrap();
    let endpoint = api.endpoint().unwrap().clone();
    let (tx, mut rx) = mpsc::unbounded_channel();
    let task = tokio::spawn(follow(api.clone(), move |pulse| tx.send(pulse).is_ok()));
    assert!(matches!(rx.recv().await, Some(Pulse::Ready)));
    managed.profile.stop(&endpoint).await.unwrap();
    while !matches!(rx.recv().await, Some(Pulse::Lost(_))) {}

    let address = endpoint.url.trim_start_matches("http://").to_owned();
    let listener = tokio::net::TcpListener::bind(address).await.unwrap();
    let query = ThreadQuery {
        thread_id: "t".into(),
        before: None,
        limit: None,
    };
    let read = api.read_json(THREAD_READ, &query, None).await;
    assert_eq!(read.unwrap_err(), Failure::Offline);
    // Long enough for the stream to try again several times.
    let visit = tokio::time::timeout(Duration::from_secs(3), listener.accept()).await;
    assert!(visit.is_err(), "something connected to the wrong server");
    drop(listener);

    // The real one is found again, wherever it is now.
    let again = managed.connect().await.unwrap();
    let moved = async { while !matches!(rx.recv().await, Some(Pulse::Moved)) {} };
    tokio::time::timeout(Duration::from_secs(15), moved)
        .await
        .unwrap();
    task.await.unwrap();
    managed
        .profile
        .stop(again.endpoint().unwrap())
        .await
        .unwrap();
}

/// The server shows an account conversation's queue only to someone who may
/// run it, which the app's read token can't.
#[tokio::test]
async fn a_managed_app_reads_the_queue_of_an_account_conversation() {
    let managed = Managed::new();
    let api = managed.connect().await.unwrap();
    let input = |value: serde_json::Value| value.to_string();
    let save: SaveAccount = serde_json::from_str(&input(
        serde_json::json!({"requestId": fresh_id(), "agent": "fake", "name": "demo"}),
    ))
    .unwrap();
    let item = api.prepare(ACCOUNT_SAVE, &save, None, "Account").unwrap();
    let account = api.send(&item).await.unwrap();
    let mut begin = start("wait", None);
    begin.account_id = Some(account["accountId"].as_str().unwrap().into());
    let item = api.prepare(THREAD_START, &begin, None, "Start").unwrap();
    let receipt: Receipt = api.command(&item).await.unwrap();
    let add: QueueAdd = serde_json::from_str(&input(serde_json::json!({
        "requestId": fresh_id(), "threadId": receipt.thread_id, "turnId": receipt.turn_id,
        "prompt": "next"
    })))
    .unwrap();
    let item = api.prepare(QUEUE_ADD, &add, None, "Queue").unwrap();
    api.send(&item).await.unwrap();
    let query = QueueQuery {
        thread_id: receipt.thread_id,
    };
    let queue = api.read_json(QUEUE_LIST, &query, None).await.unwrap();
    assert_eq!(queue["items"][0]["prompt"], "next");
}

/// The server knows a repeated request only from the client that sent it.
#[tokio::test]
async fn another_client_never_repeats_a_saved_command() {
    let server = Server::start();
    let owner = server.owner().await.unwrap();
    let item = owner
        .prepare(THREAD_START, &start("hello", None), None, "Start")
        .unwrap();
    let other = server.scoped(&["read", "run"], None).await.unwrap();
    assert!(owner.repeatable(&item) && !other.repeatable(&item));
    assert!(other.send(&item).await.is_err());
    let query = serde_json::from_str(r#"{"includeArchived":true}"#).unwrap();
    let threads = owner.read_json(THREAD_LIST, &query, None).await.unwrap();
    assert_eq!(threads["threads"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn a_change_that_changed_nothing_never_excuses_a_later_end() {
    let managed = Managed::new();
    let api = managed.connect().await.unwrap();
    let (project, bind) = bound(&managed, &api).await;
    files(&api, &project).await.unwrap();
    let change = |trusted: bool| {
        let mut input = bind.clone();
        input["requestId"] = fresh_id().into();
        input["trusted"] = trusted.into();
        serde_json::from_value(input).unwrap()
    };
    let same = change(true);
    let item = api.prepare(PROJECT_BIND, &same, None, "Change").unwrap();
    api.send(&item).await.unwrap();
    let other = managed.connect().await.unwrap();
    for trusted in [false, true] {
        let input = change(trusted);
        let item = other.prepare(PROJECT_BIND, &input, None, "Change").unwrap();
        other.send(&item).await.unwrap();
    }
    let answer = files(&api, &project).await;
    assert!(answer.is_err_and(|failure| failure.revoked()));
}

/// Git was used before the app was closed. Its first act now is a trust change.
#[tokio::test]
async fn an_own_change_after_a_relaunch_keeps_every_tool() {
    for warm in [true, false] {
        let managed = Managed::new();
        let first = managed.connect().await.unwrap();
        let (project, bind) = bound(&managed, &first).await;
        let folder = managed.dir.path().canonicalize().unwrap().join("sample");
        let git = std::process::Command::new("git")
            .arg("init")
            .arg("-q")
            .current_dir(folder)
            .status();
        assert!(git.unwrap().success());
        let query = || serde_json::from_value(serde_json::json!({"projectId": project})).unwrap();
        let before = first.read_json(GIT_STATUS, &query(), Some(&project)).await;
        assert!(before.is_ok(), "{before:?}");
        if warm {
            files(&first, &project).await.unwrap();
        }
        drop(first);
        let next = managed.connect().await.unwrap();
        for trusted in [false, true] {
            let mut input = bind.clone();
            input["requestId"] = fresh_id().into();
            input["trusted"] = trusted.into();
            let input = serde_json::from_value(input).unwrap();
            let item = next.prepare(PROJECT_BIND, &input, None, "Change").unwrap();
            next.send(&item).await.unwrap();
        }
        let after = next.read_json(GIT_STATUS, &query(), Some(&project)).await;
        assert!(after.is_ok(), "files used before: {warm}, {after:?}");
    }
}

/// Someone else ended access before this app's own change did.
#[tokio::test]
async fn an_own_change_never_excuses_an_earlier_end() {
    let managed = Managed::new();
    let api = managed.connect().await.unwrap();
    let (project, bind) = bound(&managed, &api).await;
    files(&api, &project).await.unwrap();
    let other = managed.connect().await.unwrap();
    for (from, trusted) in [(&other, false), (&other, true), (&api, false), (&api, true)] {
        let mut input = bind.clone();
        input["requestId"] = fresh_id().into();
        input["trusted"] = trusted.into();
        let input = serde_json::from_value(input).unwrap();
        let item = from.prepare(PROJECT_BIND, &input, None, "Change").unwrap();
        from.send(&item).await.unwrap();
    }
    let answer = files(&api, &project).await;
    assert!(answer.is_err_and(|failure| failure.revoked()));
}

/// An older connection of this app that ends a folder change late.
#[tokio::test]
async fn a_late_folder_change_keeps_newer_renewals() {
    let managed = Managed::new();
    let old = managed.connect().await.unwrap();
    let (first, bind) = bound(&managed, &old).await;
    let folder = managed.dir.path().canonicalize().unwrap().join("second");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("a.txt"), "hello").unwrap();
    let input = serde_json::json!({"requestId": fresh_id(), "path": folder, "name": "second", "trusted": true});
    let input = serde_json::from_value(input).unwrap();
    let item = old.prepare(PROJECT_REGISTER, &input, None, "Add").unwrap();
    let second = old.send(&item).await.unwrap()["projectId"]
        .as_str()
        .unwrap()
        .to_owned();
    files(&old, &first).await.unwrap();

    // The app reconnects, and the new connection renews the second project.
    let new = managed.connect().await.unwrap();
    files(&new, &second).await.unwrap();
    for trusted in [false, true] {
        let input = serde_json::json!({"requestId": fresh_id(), "projectId": second, "path": folder, "trusted": trusted});
        let input = serde_json::from_value(input).unwrap();
        let item = new.prepare(PROJECT_BIND, &input, None, "Change").unwrap();
        new.send(&item).await.unwrap();
    }
    files(&new, &second).await.unwrap();

    // The old connection's change to the first project is answered only now.
    let mut input = bind.clone();
    input["requestId"] = fresh_id().into();
    input["trusted"] = false.into();
    let input = serde_json::from_value(input).unwrap();
    let item = old.prepare(PROJECT_BIND, &input, None, "Change").unwrap();
    old.send(&item).await.unwrap();

    let next = managed.connect().await.unwrap();
    files(&next, &second).await.unwrap();
}
