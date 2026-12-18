//! Real MCP stdio, a synthetic peer, isolated temporary directories and local HTTP.
mod support;
#[path = "support/tools.rs"]
mod tools;

use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
    time::Duration,
};
use support::Server;
use tokio::time::{sleep, timeout};

fn prerequisites() -> bool {
    if ["/usr/bin/node", "/bin/node", "/opt/homebrew/bin/node"]
        .iter()
        .any(|p| Path::new(p).is_file())
        && ["/usr/bin/sandbox-exec", "/usr/bin/bwrap", "/bin/bwrap"]
            .iter()
            .any(|p| Path::new(p).is_file())
    {
        true
    } else {
        eprintln!("Skipping MCP fixture. Requires Node and sandbox-exec or Bubblewrap.");
        false
    }
}

fn stage(dir: &Path) -> std::path::PathBuf {
    let exe = dir.join("sample.mjs");
    fs::write(&exe, include_str!("fixtures/mcp.mjs")).unwrap();
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o700)).unwrap();
    exe
}

async fn register(app: &Server, project: &Value, exe: &Path, access: &str) -> Value {
    let found = app
        .ok(
            "mcp.discover",
            json!({"projectId":project,"executable":exe,"access":access}),
        )
        .await;
    assert_eq!(found["tools"].as_array().unwrap().len(), 2);
    assert_eq!(found["tools"][1]["name"], "echo");
    let register = json!({"requestId":access,"projectId":project,"name":access,"access":access,"executable":exe,
                        "programDigest":found["programDigest"],"tools":[found["tools"][1]]});
    let server = app.ok("mcp.register", register.clone()).await;
    assert_eq!(server, app.ok("mcp.register", register).await);
    assert_eq!(server["tools"].as_array().unwrap().len(), 1);
    json!({"projectId":project,"serverId":server["serverId"],"tool":"echo","arguments":{"message":"hello"}})
}

#[tokio::test]
async fn owner_reviews_then_a_scoped_client_can_only_run_exact_approved_tools() {
    if !prerequisites() {
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let cwd = root.path().join("checkout");
    let profile = root.path().join("state");
    let exe = stage(root.path());
    fs::create_dir(&cwd).unwrap();
    fs::write(cwd.join("fixture"), "example").unwrap();
    fs::write(root.path().join("secret"), "private").unwrap();
    symlink(root.path().join("secret"), cwd.join("outside")).unwrap();
    let mut app = Server::new(&profile).await;
    let project = app.project(&cwd, true).await;
    let args = json!({"projectId":project});
    let client = app
        .ok(
            "client.issue",
            json!({"requestId":"new","scopes":["mcp"],"projectId":project}),
        )
        .await;
    let token = client["token"].as_str().unwrap();
    app.call(
        &app.owner,
        "client.issue",
        json!({"requestId":"bad","scopes":["mcp"]}),
        400,
    )
    .await;
    app.call(token, "mcp.discover", json!({}), 403).await;
    app.call(token, "mcp.register", json!({}), 403).await;
    app.call(token, "mcp.revoke", json!({}), 403).await;
    app.call(token, "mcp.list", json!({"projectId":"different"}), 403)
        .await;
    let basic = register(&app, &project, &exe, "isolated").await;
    let read = register(&app, &project, &exe, "projectRead").await;
    app.child.kill().await.unwrap();
    let app = Server::new(&profile).await;
    let list = app.call(token, "mcp.list", args.clone(), 200).await;
    assert_eq!(list["servers"].as_array().unwrap().len(), 2);
    assert!(!list.to_string().contains("sample.mjs"));
    let out = app.call(token, "mcp.call", basic.clone(), 200).await;
    assert_eq!(
        out,
        json!({"text":["hello"],"structuredContent":{"project":false},"isError":false})
    );
    let out = app.call(token, "mcp.call", read.clone(), 200).await;
    assert_eq!(out["structuredContent"]["project"], true);
    assert!(!cwd.join("forbidden").exists());
    let mut unapproved = read.clone();
    unapproved["tool"] = json!("other");
    app.call(token, "mcp.call", unapproved, 403).await;
    for invalid in ["oversized", "request", "failure"] {
        let mut bad = basic.clone();
        bad["arguments"][invalid] = json!(true);
        let err = app.call(token, "mcp.call", bad, 409).await;
        assert_eq!(err["error"]["code"], "mcp_failed");
    }
    fs::write(cwd.join("changed"), "new schema").unwrap();
    let stale = app.call(token, "mcp.call", read.clone(), 409).await;
    assert_eq!(stale["error"]["code"], "mcp_changed");
    let mut slow = basic.clone();
    slow["arguments"]["slow"] = json!(true);
    let result = app.call(token, "mcp.call", slow, 403);
    let revoke = async {
        // Wait for the peer to enter tools/call before revoking, even on slow CI.
        loop {
            let running = fs::read_dir(&profile)
                .unwrap()
                .flatten()
                .filter(|f| f.file_name().to_string_lossy().starts_with("tool-"))
                .flat_map(|f| fs::read_dir(f.path()).into_iter().flatten().flatten())
                .any(|f| f.path().join("in-flight").is_file());
            if running {
                break;
            }
            sleep(Duration::from_millis(20)).await;
        }
        let params = json!({"requestId":"disable","projectId":project,"serverId":basic["serverId"],"tool":"echo"});
        app.ok("mcp.revoke", params).await
    };
    timeout(Duration::from_secs(6), async {
        tokio::join!(result, revoke)
    })
    .await
    .expect("revocation must interrupt a running tool before it returns");
    app.call(token, "mcp.call", basic, 403).await;
    fs::write(&exe, "#!/bin/sh\nexit 1\n").unwrap();
    let changed = app.call(token, "mcp.call", read.clone(), 409).await;
    assert_eq!(changed["error"]["code"], "mcp_changed");
    app.ok(
        "mcp.revoke",
        json!({"requestId":"remove","projectId":project,"serverId":read["serverId"]}),
    )
    .await;
    assert_eq!(
        app.call(token, "mcp.list", args, 200).await["servers"],
        json!([])
    );
    assert!(!fs::read_dir(profile).unwrap().any(|f| {
        f.unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with("tool-")
    }));
}

#[tokio::test]
async fn scope_and_session_policy_reject_unknown_or_untrusted_projects() {
    let root = tempfile::tempdir().unwrap();
    let checkout = root.path().join("sample");
    fs::create_dir(&checkout).unwrap();
    let app = Server::new(&root.path().join("state")).await;
    let project = app.project(&checkout, false).await;
    let client = app
        .ok(
            "client.issue",
            json!({"requestId":"basic","projectId":project,"scopes":["read","run"]}),
        )
        .await;
    app.call(
        client["token"].as_str().unwrap(),
        "mcp.list",
        json!({"projectId":project}),
        403,
    )
    .await;
    let args = json!({"projectId":project,"access":"isolated","executable":"untrusted"});
    let denied = app.call(&app.owner, "mcp.discover", args, 409).await;
    assert_eq!(denied["error"]["code"], "untrusted");
    let missing = json!({"projectId":"missing","access":"isolated","executable":"unused"});
    app.call(&app.owner, "mcp.discover", missing, 404).await;
    app.call(
        &app.owner,
        "client.issue",
        json!({"requestId":"reject","projectId":project,"scopes":["mcp"]}),
        409,
    )
    .await;
}

#[tokio::test]
async fn programs_are_private_to_the_registering_host_and_the_reviewed_checkout() {
    if !prerequisites() {
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let cwd = root.path().join("checkout");
    let other = root.path().join("other");
    fs::create_dir(&cwd).unwrap();
    fs::create_dir(&other).unwrap();
    let exe = stage(root.path());
    let app = Server::new(&root.path().join("owner")).await;
    let peer = Server::new(&root.path().join("peer")).await;
    let project = app.project(&cwd, true).await;
    let basic = register(&app, &project, &exe, "isolated").await;
    let invite = app.ok("device.invite", json!({"requestId":"invite"})).await;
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
                .any(|p| p["projectId"] == project)
            {
                break;
            }
            sleep(Duration::from_millis(80)).await;
        }
    })
    .await
    .expect("Project replication");
    peer.ok(
        "project.bind",
        json!({"requestId":"local","projectId":project,"path":cwd,"trusted":true}),
    )
    .await;
    assert_eq!(
        peer.ok("mcp.list", json!({"projectId":project})).await["servers"],
        json!([])
    );
    peer.call(&peer.owner, "mcp.call", basic.clone(), 403).await;
    app.ok(
        "project.bind",
        json!({"requestId":"switch","projectId":project,"path":other,"trusted":true}),
    )
    .await;
    app.call(&app.owner, "mcp.call", basic.clone(), 403).await;
    app.ok(
        "mcp.revoke",
        json!({"requestId":"revoke","projectId":project,"serverId":basic["serverId"]}),
    )
    .await;
    let invalid = json!({"projectId":project,"access":"isolated","executable":"sample.mjs"});
    app.call(&app.owner, "mcp.discover", invalid, 400).await;
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o777)).unwrap();
    let bad = json!({"projectId":project,"access":"isolated","executable":exe});
    app.call(&app.owner, "mcp.discover", bad, 400).await;
}

#[tokio::test]
async fn external_agent_uses_only_the_selected_tools_via_stdio() {
    use std::process::Stdio;
    use tokio::{
        io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
        process::Command,
    };
    // Exercise the exact download from the docs. A standalone server checkout
    // has no website, but a missing download in the full repo is a failure.
    let site = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../site");
    if !site.is_dir() {
        eprintln!("Skipping the docs bridge check in a server-only checkout.");
        return;
    }
    let bridge = site.join("public/examples/mcp_stdio.py");
    assert!(bridge.is_file(), "Missing MCP download in the docs site");
    if !prerequisites()
        || Command::new("python3")
            .env_clear()
            .arg("--version")
            .output()
            .await
            .is_err()
    {
        eprintln!("The stdio bridge check also requires Python 3.9+.");
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let cwd = root.path().join("checkout");
    fs::create_dir(&cwd).unwrap();
    let exe = stage(root.path());
    let app = Server::new(&root.path().join("state")).await;
    let project = app.project(&cwd, true).await;
    let found = app
        .ok(
            "mcp.discover",
            json!({"projectId":project,"executable":exe,"access":"isolated"}),
        )
        .await;
    let registered = app.ok("mcp.register",json!({
        "requestId":"register","projectId":project,"name":"demo","access":"isolated","executable":exe,
        "programDigest":found["programDigest"],"tools":found["tools"]
    })).await;
    let server = &registered["serverId"];
    let grant = app
        .ok(
            "client.issue",
            json!({"requestId":"limited","scopes":["mcp"],"projectId":project}),
        )
        .await;
    let broad = app
        .ok(
            "client.issue",
            json!({"requestId":"broad","scopes":["mcp","read"],"projectId":project}),
        )
        .await;
    let launch = |token: &str, url: &str, id: &str| {
        let mut command = Command::new("python3");
        command
            .env_clear()
            .env("LIL_CODE_URL", url)
            .env("LIL_CODE_MCP_TOKEN", token)
            .env("HTTP_PROXY", "http://127.0.0.1:1")
            .args(["-I", "-S", "-B"])
            .arg(&bridge)
            .args([id, server.as_str().unwrap(), "echo"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        command
    };
    let token = grant["token"].as_str().unwrap();
    let id = project.as_str().unwrap();
    let alias = app.base.replace("127.0.0.1", "localhost");
    for (denied, url, project_id) in [
        (app.owner.as_str(), app.base.as_str(), id),
        (broad["token"].as_str().unwrap(), app.base.as_str(), id),
        (token, app.base.as_str(), "elsewhere"),
        (token, alias.as_str(), id),
    ] {
        let output = launch(denied, url, project_id).output().await.unwrap();
        assert!(!output.status.success() && output.stdout.is_empty());
        assert!(!String::from_utf8_lossy(&output.stderr).contains(denied));
    }
    let ambient = launch(token, &app.base, id)
        .env("LIL_CODE_TOKEN", "unrelated-token")
        .output()
        .await
        .unwrap();
    assert!(!ambient.status.success() && ambient.stdout.is_empty());
    let mut child = launch(token, &app.base, id).spawn().unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let receive = |line: String| {
        assert!(
            ![
                token,
                &app.owner,
                "private error",
                "private metadata",
                "Authorization",
                "Bearer "
            ]
            .iter()
            .any(|secret| line.contains(secret))
        );
        serde_json::from_str::<Value>(&line).unwrap()
    };
    let mut exchange = async |request: Value| {
        input
            .write_all(format!("{request}\n").as_bytes())
            .await
            .unwrap();
        if request.get("id").is_none() {
            return Value::Null;
        }
        let line = timeout(Duration::from_secs(18), lines.next_line())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let message = receive(line);
        assert_eq!(message["id"], request["id"]);
        message
    };
    let rpc = |n, method, params| json!({"jsonrpc":"2.0","id":n,"method":method,"params":params});
    let init = exchange(rpc(1,"initialize",json!({
        "protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"agent","version":"1"}
    }))).await;
    assert_eq!(init["result"]["capabilities"], json!({"tools":{}}));
    exchange(json!({"jsonrpc":"2.0","method":"notifications/initialized"})).await;
    let tools = exchange(rpc(2, "tools/list", json!({}))).await;
    assert_eq!(
        tools["result"]["tools"],
        json!([{"name":"echo","description":"sample","inputSchema":{"type":"object"}}])
    );
    for (n, method, params, code) in [
        (3, "client.issue", json!({}), -32601),
        (4, "tools/call", json!({"name":"other"}), -32602),
        (
            5,
            "tools/call",
            json!({"name":"echo","serverId":"elsewhere"}),
            -32602,
        ),
        (
            6,
            "tools/call",
            json!({"name":"echo","arguments":{"failure":true}}),
            -32603,
        ),
        (
            7,
            "tools/call",
            json!({"name":"echo","arguments":{"data":"x".repeat(65536)}}),
            -32602,
        ),
    ] {
        assert_eq!(
            exchange(rpc(n, method, params)).await["error"]["code"],
            code
        );
    }
    let call = |n| {
        rpc(
            n,
            "tools/call",
            json!({"name":"echo","arguments":{"message":"from agent"}}),
        )
    };
    let answer = exchange(call(8)).await;
    assert_eq!(
        answer["result"],
        json!({"content":[{"type":"text","text":"from agent"}],"structuredContent":{"project":false},"isError":false})
    );
    app.ok(
        "mcp.revoke",
        json!({"requestId":"remove","projectId":project,"serverId":server,"tool":"echo"}),
    )
    .await;
    assert_eq!(
        exchange(rpc(9, "tools/list", json!({}))).await["result"]["tools"],
        json!([])
    );
    assert!(exchange(call(10)).await["error"].is_object());
    app.ok(
        "client.revoke",
        json!({"requestId":"revoke","clientId":grant["clientId"]}),
    )
    .await;
    assert!(exchange(rpc(11, "tools/list", json!({}))).await["error"].is_object());
    // An oversized incomplete frame ends the session instead of treating its tail as another call.
    input.write_all(&vec![b' '; 128 * 1024 + 1]).await.unwrap();
    assert!(
        timeout(Duration::from_secs(5), lines.next_line())
            .await
            .unwrap()
            .unwrap()
            .is_none()
    );
    drop(input);
    let output = timeout(Duration::from_secs(5), child.wait_with_output())
        .await
        .unwrap()
        .unwrap();
    assert!(output.status.success() && output.stderr.is_empty());
}
