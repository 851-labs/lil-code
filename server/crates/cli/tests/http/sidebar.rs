//! Exercise the sidebar through the public listener and delegated tokens.

use super::{Events, Server, StatusCode as Http, Value, json, tempdir};

async fn start(server: &Server, id: &str, project: &Value) -> Value {
    let mut events = Events::open(&server.client, &server.base, &server.token).await;
    let receipt = server
        .ok(
            "thread.start",
            json!({
                "requestId": id,"projectId":project,"agent":"fake","prompt":id
            }),
        )
        .await;
    events
        .until(server, &receipt, |v| v["thread"]["status"] == "completed")
        .await;
    receipt["threadId"].clone()
}

#[tokio::test]
async fn delegated_cli_and_stream_recover_missed_changes_then_lose_access_on_revocation() {
    let root = tempdir().unwrap();
    let mut server = Server::start(&root.path().join("profile")).await;
    let grant = server
        .ok(
            "client.issue",
            json!({
                "requestId":"grant","scopes":["read","organize"]
            }),
        )
        .await;
    let token = grant["token"].as_str().unwrap();
    let description = server
        .cli_as(token, &["describe", "section.create", "--json"], None)
        .await;
    assert_eq!(description["method"]["grant"], "organize");
    let submit = description["example"].to_string();
    let mut events = Events::open(&server.client, &server.base, token).await;
    let created = server
        .cli_as(token, &["call", "section.create", "-"], Some(&submit))
        .await;
    let group = events.next().await.unwrap();
    assert_eq!(
        group[0]["sidebar"]["sections"][0]["sectionId"],
        created["sectionId"]
    );
    let cursor = group[0]["cursor"].as_str().unwrap();
    drop(events);

    // Replay a missed rename even if no more changes arrive.
    server
        .ok(
            "section.rename",
            json!({
                "requestId":"rename","sectionId":created["sectionId"],"name":"Inbox"
            }),
        )
        .await;
    let mut events = Events::after(&server.client, &server.base, token, cursor).await;
    let replay = events.next().await.unwrap();
    let cli = server.cli_as(token, &["call", "sidebar.read"], None).await;
    assert_eq!(replay[0]["sidebar"], cli);
    assert_eq!(cli["sections"][0]["name"], "Inbox");
    assert_eq!(
        cli,
        server
            .request(token, "sidebar.read", json!({}), Http::OK)
            .await
    );
    assert_eq!(
        created,
        server
            .request(
                token,
                "section.create",
                description["example"].clone(),
                Http::OK
            )
            .await
    );
    server
        .ok(
            "client.revoke",
            json!({"requestId":"revoke","clientId":grant["clientId"]}),
        )
        .await;
    assert!(events.next().await.is_none());
    for (method, params) in [
        ("sidebar.read", json!({})),
        ("thread.list", json!({"includeArchived":true})),
        ("section.create", description["example"].clone()),
    ] {
        server
            .request(token, method, params, Http::UNAUTHORIZED)
            .await;
    }
    assert_eq!(server.ok("sidebar.read", json!({})).await, cli);
    server.process.kill().await.unwrap();
}

#[tokio::test]
async fn pin_archive_and_restore_preserve_section_and_execution_scope() {
    let root = tempdir().unwrap();
    let profile = root.path().join("profile");
    let mut server = Server::start(&profile).await;
    let grant = server
        .grant(&Value::Null, "organizer", &["read", "organize"])
        .await;
    let call = |method: &'static str, params| server.request(&grant, method, params, Http::OK);
    let layout = || call("sidebar.read", json!({}));
    assert_eq!(
        layout().await,
        json!({"sections":[],"pinnedThreadIds":[],"groupBy":"none"})
    );
    let project = server
        .project(&root.path().join("project"), "project")
        .await;
    let a = start(&server, "first", &project).await;
    let b = start(&server, "second", &Value::Null).await;
    let original = call("thread.list", json!({"includeArchived":true})).await;
    let create = json!({"requestId":"section","name":"Review"});
    let created = call("section.create", create.clone()).await;
    let x = &created["sectionId"];
    let y = call(
        "section.create",
        json!({"requestId":"section-2","name":"Next"}),
    )
    .await["sectionId"]
        .clone();
    call(
        "section.move",
        json!({"requestId":"first-2","sectionId":y,"beforeSectionId":x}),
    )
    .await;
    call(
        "section.rename",
        json!({"requestId":"rename","sectionId":x,"name":"Work"}),
    )
    .await;
    let place = |request: &'static str, thread: &Value, target: Value| {
        call(
            "thread.update",
            json!({"requestId":request,"threadId":thread,"placement":target}),
        )
    };
    place("a", &a, json!({"kind":"section","sectionId":x})).await;
    place(
        "b",
        &b,
        json!({"kind":"section","sectionId":x,"beforeThreadId":a}),
    )
    .await;
    assert_eq!(
        layout().await["sections"],
        json!([
            {"sectionId":y,"name":"Next","threadIds":[]},
            {"sectionId":x,"name":"Work","threadIds":[b,a]}
        ])
    );
    call("section.move", json!({"requestId":"last-2","sectionId":y})).await;
    for group in ["project", "none", "host"] {
        call(
            "sidebar.group",
            json!({"requestId":format!("group-{group}"),"groupBy":group}),
        )
        .await;
        assert_eq!(layout().await["groupBy"], group);
    }
    place("pin-b", &b, json!({"kind":"pinned"})).await;
    place("pin-a", &a, json!({"kind":"pinned","beforeThreadId":b})).await;
    let pinned = layout().await;
    assert_eq!(pinned["pinnedThreadIds"], json!([a, b]));
    assert_eq!(pinned["sections"][0]["threadIds"], json!([]));
    call(
        "thread.update",
        json!({"requestId":"archive","threadId":b,"archived":true}),
    )
    .await;
    assert_eq!(layout().await["pinnedThreadIds"], json!([a]));
    call(
        "thread.update",
        json!({"requestId":"restore","threadId":b,"archived":false}),
    )
    .await;
    assert_eq!(layout().await, pinned);
    call(
        "thread.update",
        json!({"requestId":"unpin","threadId":b,"pinned":false}),
    )
    .await;
    assert_eq!(layout().await["sections"][0]["threadIds"], json!([b]));
    place("return", &a, json!({"kind":"section","sectionId":x})).await;
    place("clear", &b, json!({"kind":"default"})).await;
    call(
        "section.delete",
        json!({"requestId":"remove","sectionId":x}),
    )
    .await;
    assert_eq!(call("section.create", create.clone()).await, created);
    let expected = json!({"sections":[{"sectionId":y,"name":"Next","threadIds":[]}],
        "pinnedThreadIds":[],"groupBy":"host"});
    assert_eq!(layout().await, expected);
    server.process.kill().await.unwrap();
    let mut reopened = Server::start(&profile).await;
    let read = |method: &'static str, params| reopened.request(&grant, method, params, Http::OK);
    assert_eq!(read("section.create", create).await, created);
    assert_eq!(read("sidebar.read", json!({})).await, expected);
    assert_eq!(
        read("thread.list", json!({"includeArchived":true})).await,
        original
    );
    reopened.process.kill().await.unwrap();
}

#[tokio::test]
async fn restricted_clients_cannot_read_guess_move_or_watch_other_sections() {
    let root = tempdir().unwrap();
    let mut server = Server::start(&root.path().join("profile")).await;
    let project = server
        .project(&root.path().join("project"), "project")
        .await;
    let account = server
        .ok(
            "account.save",
            json!({
                "requestId":"account","agent":"fake","name":"Test","auth":"none"
            }),
        )
        .await["accountId"]
        .clone();
    let t = start(&server, "first", &project).await;
    let narrow = server
        .grant(&project, "project-only", &["read", "organize"])
        .await;
    let limited = server
        .ok(
            "client.issue",
            json!({
                "requestId":"account-only","accountId":account,"scopes":["read","organize"]
            }),
        )
        .await;
    let reader = server.grant(&Value::Null, "reader", &["read"]).await;
    let runner = server.grant(&Value::Null, "runner", &["read", "run"]).await;
    let mut local = Events::open(&server.client, &server.base, &narrow).await;
    let mut global = Events::open(&server.client, &server.base, &reader).await;
    let created = server
        .ok(
            "section.create",
            json!({"requestId":"added","name":"Private name"}),
        )
        .await;
    let id = &created["sectionId"];
    assert_eq!(
        global.next().await.unwrap()[0]["sidebar"]["sections"][0]["sectionId"],
        *id
    );
    assert_eq!(
        server
            .request(&reader, "sidebar.read", json!({}), Http::OK)
            .await["sections"][0]["sectionId"],
        *id
    );
    let account_token = limited["token"].as_str().unwrap();
    for token in [&narrow, account_token] {
        server
            .request(token, "sidebar.read", json!({}), Http::FORBIDDEN)
            .await;
    }
    for token in [&narrow, account_token, &reader, &runner] {
        for (method, body) in [
            ("section.create", json!({"requestId":"add","name":"Bad"})),
            (
                "section.rename",
                json!({"requestId":"rename","sectionId":id,"name":"Bad"}),
            ),
            ("section.move", json!({"requestId":"move","sectionId":id})),
            (
                "section.delete",
                json!({"requestId":"delete","sectionId":id}),
            ),
            (
                "sidebar.group",
                json!({"requestId":"group","groupBy":"host"}),
            ),
            (
                "thread.update",
                json!({"requestId":"place","threadId":t,"placement":{"kind":"section","sectionId":id}}),
            ),
        ] {
            let error = server.request(token, method, body, Http::FORBIDDEN).await;
            assert!(!error.to_string().contains("Private name"));
        }
    }
    // A known visible event after the section event removes the need for
    // a sleep or a negative timeout when checking the filtered stream.
    server
        .request(
            &narrow,
            "thread.update",
            json!({
                "requestId":"allowed","threadId":t,"pinned":true
            }),
            Http::OK,
        )
        .await;
    let group = local.next().await.unwrap();
    assert_eq!(group.len(), 1);
    assert_eq!(group[0]["thread"]["projectId"], project);
    assert_eq!(group[0]["thread"]["threadId"], t);
    assert_eq!(group[0]["thread"]["pinned"], true);
    server.process.kill().await.unwrap();
}

#[tokio::test]
async fn layout_rejects_unsafe_labels_and_non_string_grouping_without_echoing_input() {
    let root = tempdir().unwrap();
    let mut server = Server::start(&root.path().join("profile")).await;
    let id = start(&server, "first", &Value::Null).await;
    let marker = "never-valid-at-a-provider";
    server
        .ok(
            "account.save",
            json!({
                "requestId":"fixture","agent":"fake","name":"Fixture","credential":marker
            }),
        )
        .await;
    let grant = server
        .grant(&Value::Null, "organizer", &["read", "organize"])
        .await;
    let original = server.ok("thread.list", json!({})).await;
    for (method, params) in [
        (
            "thread.update",
            json!({"requestId":"title","threadId":id,"title":marker}),
        ),
        (
            "section.create",
            json!({"requestId":"create","name":marker}),
        ),
        (
            "section.create",
            json!({"requestId":"create","name":"x".repeat(121)}),
        ),
        (
            "section.create",
            json!({"requestId":"create","name":"\u{202e}Hidden"}),
        ),
        ("section.create", json!({"requestId":"create","name":" \n"})),
        (
            "sidebar.group",
            json!({"requestId":"group","groupBy":{"host":null}}),
        ),
        (
            "sidebar.group",
            json!({"requestId":"group","groupBy":"provider"}),
        ),
    ] {
        let error = server
            .request(&grant, method, params, Http::BAD_REQUEST)
            .await;
        assert!(!error.to_string().contains(marker));
    }
    assert_eq!(server.ok("thread.list", json!({})).await, original);
    assert_eq!(
        server.ok("sidebar.read", json!({})).await,
        json!({"groupBy":"none","sections":[],"pinnedThreadIds":[]})
    );
    server.process.kill().await.unwrap();
}

#[tokio::test]
async fn stale_or_malformed_drag_requests_never_apply_partial_changes() {
    let root = tempdir().unwrap();
    let mut server = Server::start(&root.path().join("profile")).await;
    let id = start(&server, "move", &Value::Null).await;
    let anchor = start(&server, "anchor", &Value::Null).await;
    let s = server
        .ok(
            "section.create",
            json!({"requestId":"section","name":"Work"}),
        )
        .await["sectionId"]
        .clone();
    server
        .ok(
            "thread.update",
            json!({"requestId":"pin","threadId":id,"pinned":true}),
        )
        .await;
    server
        .ok(
            "thread.update",
            json!({"requestId":"archive","threadId":anchor,"archived":true}),
        )
        .await;
    let layout = server.ok("sidebar.read", json!({})).await;
    let all = server
        .ok("thread.list", json!({"includeArchived":true}))
        .await;
    let target = json!({"kind":"section","sectionId":s});
    for placement in [
        json!({"kind":"section"}),
        json!({"kind":"pinned","sectionId":s}),
        json!({"kind":"default","beforeThreadId":anchor}),
        json!({"kind":"section","sectionId":s,"beforeThreadId":id}),
        json!({"kind":"host","ownerId":"other"}),
        json!(["section", s]),
        json!(null),
    ] {
        server
            .request(
                &server.token,
                "thread.update",
                json!({
                    "requestId":"drag","threadId":id,"placement":placement
                }),
                Http::BAD_REQUEST,
            )
            .await;
    }
    server
        .request(
            &server.token,
            "thread.update",
            json!({
                "requestId":"drag","threadId":id,"placement":target,"pinned":false
            }),
            Http::BAD_REQUEST,
        )
        .await;
    for (method, params) in [
        (
            "section.move",
            json!({"requestId":"drag","sectionId":s,"beforeSectionId":"missing"}),
        ),
        (
            "thread.update",
            json!({"requestId":"drag","threadId":id,
            "placement":{"kind":"section","sectionId":s,"beforeThreadId":anchor}}),
        ),
        (
            "thread.update",
            json!({"requestId":"drag","threadId":anchor,"placement":target}),
        ),
        (
            "thread.update",
            json!({"requestId":"drag","threadId":id,
            "placement":{"kind":"pinned","beforeThreadId":"missing"}}),
        ),
    ] {
        let error = server
            .request(&server.token, method, params, Http::CONFLICT)
            .await;
        assert_eq!(error["error"]["code"], "stale_placement");
    }
    assert_eq!(server.ok("sidebar.read", json!({})).await, layout);
    assert_eq!(
        server
            .ok("thread.list", json!({"includeArchived":true}))
            .await,
        all
    );
    server
        .ok(
            "thread.update",
            json!({"requestId":"drag","threadId":id,"placement":target}),
        )
        .await;
    assert_eq!(
        server.ok("sidebar.read", json!({})).await["sections"][0]["threadIds"],
        json!([id])
    );
    server.process.kill().await.unwrap();
}
