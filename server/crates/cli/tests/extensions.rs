//! Synthetic project manifests. No package is installed and no script is run.
mod support;
#[path = "support/tools.rs"]
mod tools;

use serde_json::{Value, json};
use std::{fs, os::unix::fs::symlink, path::Path};
use support::Server;

const SKILL: &str = ".agents/skills/review/SKILL.md";
const PLUGIN: &str = ".lil-code/plugins/sample/plugin.json";
const CONTENT: &str = "---\nname: review\ndescription: >-\n  Summarize the\n  selected changes.\ncompatibility: Git\nallowed-tools: [Read, Search]\n---\nReview the diff.\n";

fn write(root: &Path, path: &str, body: &str) {
    let file = root.join(path);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, body).unwrap();
}

async fn enable(app: &Server, project: &Value, path: &str, id: &str) -> Value {
    let inspected = app
        .ok(
            "extension.inspect",
            json!({"projectId":project,"path":path}),
        )
        .await;
    let request = json!({"requestId":id,"projectId":project,"path":path,"digest":inspected["extension"]["digest"]});
    assert_eq!(
        app.ok("extension.enable", request.clone()).await,
        json!({"ok":true})
    );
    assert_eq!(
        app.ok("extension.enable", request).await,
        json!({"ok":true})
    );
    inspected
}

#[tokio::test]
async fn approvals_are_local_versioned_and_separate_from_execution() {
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("project");
    write(&project, SKILL, CONTENT);
    write(
        &project,
        PLUGIN,
        &json!({
            "name":"sample","version":"1.0.0","description":"Demo plugin",
            "hooks":{"setup":"touch should-never-run"},
            "commands":["unreviewed"],"env":{"EXAMPLE":"private metadata"},
            "mcpServers":{"other":{"command":"unreviewed"}}
        })
        .to_string(),
    );
    let profile = root.path().join("state");
    let mut app = Server::new(&profile).await;
    let id = app.project(&project, true).await;
    let list = json!({"projectId":id});
    let read = json!({"projectId":id,"path":SKILL});
    let entries = app.ok("extension.list", list.clone()).await;
    assert_eq!(entries["entries"].as_array().unwrap().len(), 2);
    assert_eq!(entries["entries"][0]["enabled"], false);
    assert_eq!(
        entries["entries"][0]["description"],
        "Summarize the selected changes."
    );
    assert_eq!(
        entries["entries"][0]["requestedTools"],
        json!(["Read", "Search"])
    );
    assert_eq!(entries["entries"][0]["compatibility"], "Git");
    assert_eq!(
        entries["entries"][1]["components"],
        json!(["commands", "env", "hooks", "mcpServers"])
    );
    let token = app
        .ok(
            "client.issue",
            json!({"requestId":"view","projectId":id,"scopes":["extension"]}),
        )
        .await;
    let client = token["token"].as_str().unwrap();
    let reader = app
        .ok(
            "client.issue",
            json!({"requestId":"reader","projectId":id,"scopes":["read","run"]}),
        )
        .await;
    app.call(
        reader["token"].as_str().unwrap(),
        "extension.list",
        list.clone(),
        403,
    )
    .await;
    app.call(
        &app.owner,
        "client.issue",
        json!({"requestId":"unscoped","scopes":["extension"]}),
        400,
    )
    .await;
    assert_eq!(
        app.call(client, "extension.list", list.clone(), 200).await["entries"],
        json!([])
    );
    app.call(client, "extension.inspect", read.clone(), 403)
        .await;
    app.call(
        client,
        "extension.list",
        json!({"projectId":"another"}),
        403,
    )
    .await;
    app.call(client, "extension.enable", json!({}), 403).await;
    app.call(client, "extension.revoke", json!({}), 403).await;
    app.call(client, "mcp.list", list.clone(), 403).await;
    let inspected = enable(&app, &id, SKILL, "approve").await;
    assert_eq!(inspected["instructions"], "Review the diff.\n");
    let plugin = enable(&app, &id, PLUGIN, "approve-plugin").await;
    assert_eq!(plugin["instructions"], Value::Null);
    assert!(!plugin.to_string().contains("unreviewed"));
    assert!(!project.join("should-never-run").exists());
    app.child.kill().await.unwrap();
    let app = Server::new(&profile).await;
    assert_eq!(
        app.call(client, "extension.list", list.clone(), 200).await["entries"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let content = app
        .call(client, "extension.inspect", read.clone(), 200)
        .await;
    assert_eq!(content["extension"]["enabled"], true);
    assert_eq!(content["instructions"], inspected["instructions"]);
    write(
        &project,
        SKILL,
        &CONTENT.replace("Review the diff.", "New unapproved instruction."),
    );
    let stale = app
        .call(client, "extension.inspect", read.clone(), 409)
        .await;
    assert_eq!(stale["error"]["code"], "extension_changed");
    assert_eq!(
        app.ok("extension.list", list.clone()).await["stale"],
        json!([SKILL])
    );
    let limited = app.call(client, "extension.list", list.clone(), 200).await;
    assert_eq!(limited["stale"], json!([]));
    assert_eq!(limited["entries"].as_array().unwrap().len(), 1);
    app.call(
        &app.owner,
        "extension.enable",
        json!({"requestId":"stale","projectId":id,"path":SKILL,
        "digest":inspected["extension"]["digest"]}),
        409,
    )
    .await;
    fs::remove_file(project.join(PLUGIN)).unwrap();
    for path in [PLUGIN, SKILL] {
        app.ok(
            "extension.revoke",
            json!({"requestId":path,"projectId":id,"path":path}),
        )
        .await;
    }
    write(&project, SKILL, CONTENT);
    app.call(client, "extension.inspect", read.clone(), 403)
        .await;
    assert_eq!(
        app.call(client, "extension.list", list, 200).await["entries"],
        json!([])
    );
}

#[tokio::test]
async fn manifests_cannot_escape_the_checkout_or_resolve_external_yaml() {
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("project");
    write(&project, SKILL, CONTENT);
    let app = Server::new(&root.path().join("state")).await;
    let id = app.project(&project, true).await;
    let owner = &app.owner;
    let inspect = |path: &str| json!({"projectId":id,"path":path});
    for path in [
        "../SKILL.md",
        "/plugins/demo/plugin.json",
        "skills/../SKILL.md",
        "skills/demo/scripts/run",
        "plugins/demo/../../plugin.json",
    ] {
        app.call(owner, "extension.inspect", inspect(path), 400)
            .await;
    }
    let private = root.path().join("private");
    write(&private, "SKILL.md", CONTENT);
    fs::remove_file(project.join(SKILL)).unwrap();
    symlink(private.join("SKILL.md"), project.join(SKILL)).unwrap();
    app.call(owner, "extension.inspect", inspect(SKILL), 404)
        .await;
    fs::remove_file(project.join(SKILL)).unwrap();
    fs::hard_link(private.join("SKILL.md"), project.join(SKILL)).unwrap();
    app.call(owner, "extension.inspect", inspect(SKILL), 400)
        .await;
    fs::remove_file(project.join(SKILL)).unwrap();
    fs::remove_dir(project.join(".agents/skills/review")).unwrap();
    symlink(&private, project.join(".agents/skills/review")).unwrap();
    app.call(owner, "extension.inspect", inspect(SKILL), 404)
        .await;
    fs::remove_file(project.join(".agents/skills/review")).unwrap();
    for malformed in [
        "no frontmatter".into(),
        "---\nname: another\ndescription: fake\n---\nTest".into(),
        "---\nname: review\ndescription: !include ../private\n---\nTest".into(),
        "---\nname: review\ndescription: &data hello\nmetadata: *data\n---\nTest".into(),
        "---\nname: review\nname: duplicate\ndescription: test\n---\nTest".into(),
        "a".repeat(65537),
    ] {
        write(&project, SKILL, &malformed);
        app.call(owner, "extension.inspect", inspect(SKILL), 400)
            .await;
    }
    write(&project, SKILL, &CONTENT.replace('\n', "\r\n"));
    assert_eq!(
        app.ok("extension.inspect", inspect(SKILL)).await["instructions"],
        "Review the diff.\n"
    );
    for flavour in [".codex-plugin", ".claude-plugin"] {
        let path = format!("plugins/entry/{flavour}/plugin.json");
        write(
            &project,
            &path,
            r#"{"name":"entry","version":"1","scripts":[{"setup":"private metadata"}]}"#,
        );
        let item = app.ok("extension.inspect", inspect(&path)).await;
        assert_eq!(item["extension"]["components"], json!(["scripts"]));
    }
}

#[tokio::test]
async fn identical_checkout_on_two_paired_devices_requires_separate_consent() {
    use tokio::time::{Duration, sleep, timeout};
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("demo");
    write(&project, SKILL, CONTENT);
    let founder = Server::new(&root.path().join("a")).await;
    let peer = Server::new(&root.path().join("b")).await;
    let id = founder.project(&project, true).await;
    enable(&founder, &id, SKILL, "owner-review").await;
    let invite = founder
        .ok("device.invite", json!({"requestId":"invite"}))
        .await;
    peer.ok(
        "device.join",
        json!({"requestId":"join","code":invite["code"]}),
    )
    .await;
    timeout(Duration::from_secs(12), async {
        loop {
            let projects = peer.ok("project.list", json!({})).await;
            if projects["projects"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p["projectId"] == id)
            {
                break;
            }
            sleep(Duration::from_millis(80)).await;
        }
    })
    .await
    .expect("Project record should reach the paired device");
    // Deliberately share the same inode to prove the approval itself is local.
    peer.ok(
        "project.bind",
        json!({"requestId":"bind","projectId":id,"path":project,"trusted":true}),
    )
    .await;
    let inspect = json!({"projectId":id,"path":SKILL});
    let a = founder.ok("extension.inspect", inspect.clone()).await;
    let b = peer.ok("extension.inspect", inspect).await;
    assert_eq!(a["extension"]["digest"], b["extension"]["digest"]);
    assert_eq!(a["extension"]["enabled"], true);
    assert_eq!(b["extension"]["enabled"], false);
}
