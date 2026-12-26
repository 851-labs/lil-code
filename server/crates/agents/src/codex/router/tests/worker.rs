//! Exercise the actual Worker, Peer, dynamic-tool callbacks and router
//! concurrently, with a scripted server at the other end of one pipe.
use super::*;
use crate::{
    Event, ProjectResult, ProjectTool, Provider, Runtime, Task,
    codex::session::{Conversation, Worker},
    peer::Pipes,
};
use futures_util::future::BoxFuture;
use miso_protocol::{Access, ToolState};
use zeroize::Zeroizing;

#[derive(Clone)]
struct Capture(&'static str, Arc<Mutex<String>>);

impl Runtime for Capture {
    fn emit(&mut self, event: Event) -> Result<()> {
        match event {
            Event::Session(session) => assert_eq!(session, crate::codex::PROJECT_REPLAY),
            Event::Text(text) | Event::Codex(_, _, text) => self.1.lock().unwrap().push_str(&text),
            Event::Entry(
                _,
                miso_protocol::EntryContent::Tool {
                    output: Some(text), ..
                },
            ) => assert_eq!(text, format!("Read {}", self.0)),
            Event::Entry(..) => {}
            Event::Steered { .. } => panic!("unexpected steering"),
        }
        Ok(())
    }

    fn project(&self, operation: ProjectTool) -> BoxFuture<'static, Result<ProjectResult>> {
        let name = self.0;
        assert!(matches!(operation, ProjectTool::ReadFile { path } if path == name));
        Box::pin(async move {
            Ok(ProjectResult {
                text: format!("contents of {name}"),
                exit_code: None,
                lines: None,
                summary: format!("Read {name}"),
                outcome: ToolState::Completed,
            })
        })
    }
}

fn task(name: &'static str) -> Task {
    Task {
        prompt: name.into(),
        image_urls: vec![],
        cwd: "empty".into(),
        access: Access::Read,
        session: None,
        model: Some("fixture".into()),
        effort: None,
        provider: Provider::CodexKey(Arc::new(Zeroizing::new("fake-key".into()))),
    }
}

async fn clients(init: Route, a: Route, b: Route) {
    let (left, right) = (task("a"), task("b"));
    let first = Capture("a", Arc::default());
    let second = Capture("b", Arc::default());
    let initialized = init.binding();
    let mut handshake = Pipes::Codex(init).attach(Box::new(first.clone()), &left);
    let worker = Worker::initialize(&mut handshake, &left).await.unwrap();
    initialized.finish();
    drop(handshake);

    let handles = [a.binding(), b.binding()];
    let mut pa = Pipes::Codex(a).attach(Box::new(first.clone()), &left);
    let mut pb = Pipes::Codex(b).attach(Box::new(second.clone()), &right);

    let run = async |i: usize, peer: &mut crate::Peer, task: &Task| {
        let mut chat = Conversation::default();
        let prepared = worker.begin(peer, task, &mut chat).await.unwrap();
        handles[i].bind(prepared.thread_id()).unwrap();
        prepared.run(Some("fixture-home")).await.unwrap();
        peer.finish().unwrap();
        handles[i].finish();
    };
    tokio::join!(biased; run(0, &mut pa, &left), run(1, &mut pb, &right));
    assert_eq!(*first.1.lock().unwrap(), "a");
    assert_eq!(*second.1.lock().unwrap(), "b");
}

fn config() -> Value {
    let mut c = json!({
        "cli_auth_credentials_store":"ephemeral", "model_provider":"openai",
        "sandbox_mode":"read-only", "approval_policy":"never", "web_search":"disabled"
    });
    for flag in [
        "shell_tool",
        "unified_exec",
        "view_image",
        "hooks",
        "apps",
        "plugins",
        "multi_agent",
        "code_mode",
        "js_repl",
        "memories",
        "image_generation",
        "browser_use",
        "computer_use",
    ] {
        c["features"][flag] = json!(false);
    }
    json!({"config":c})
}

async fn server(io: &mut Fixture) {
    let mut login = false;
    let mut starts = 0;
    while starts < 2 {
        let request = io.read().await;
        let id = request["id"].as_u64().unwrap_or_default();
        let thread = if id < 64 { "a" } else { "b" };
        let result = match request["method"].as_str().unwrap() {
            "initialize" => {
                assert_eq!(id, 1);
                json!({})
            }
            "initialized" => continue,
            "config/read" => config(),
            "account/login/start" => {
                assert!(!login);
                login = true;
                io.write(json!({"method":"account/login/completed","params":{"success":true}}))
                    .await;
                json!({"type":"apiKey"})
            }
            "account/read" => {
                assert!(login);
                json!({"account":{"type":"apiKey"},"requiresOpenaiAuth":true})
            }
            "thread/start" => {
                assert!(login);
                assert_eq!(request["params"]["ephemeral"], true);
                json!({"thread":{"id":thread},"isolatedDynamicTools":true,
                    "model":"fixture","modelProvider":"openai","cwd":"empty",
                    "approvalPolicy":"never","approvalsReviewer":"user",
                    "sandbox":{"type":"readOnly","networkAccess":false}})
            }
            "thread/read" => json!({"thread":{
                "id":thread,"ephemeral":true,"model":"fixture","modelProvider":"openai",
                "cwd":"empty","environments":[],"status":{"type":"idle"}}}),
            "turn/start" => {
                assert_eq!(request["params"]["input"][0]["text"], thread);
                assert_eq!(request["params"]["threadId"], thread);
                starts += 1;
                continue;
            }
            _ => panic!("unexpected request"),
        };
        io.write(json!({"id":id,"result":result})).await;
    }

    // Both native turns and tool items intentionally use the same IDs.
    // Interleave the callbacks before either start acknowledgement.
    for (thread, id) in [("b", 7), ("a", 71)] {
        io.write(json!({"method":"item/started","params":{
            "threadId":thread,"turnId":"t","item":{"type":"dynamicToolCall","id":"tool",
            "status":"inProgress","tool":"read_file","arguments":{"path":thread}}
        }}))
        .await;
        io.write(json!({"method":"item/tool/call","id":id,"params":{
            "threadId":thread,"turnId":"t","callId":"tool","tool":"read_file","arguments":{"path":thread}
        }})).await;
    }
    io.write(ack(69)).await;
    io.write(ack(5)).await;
    for _ in 0..2 {
        let response = io.read().await;
        let thread = match response["id"].as_u64() {
            Some(7) => "b",
            Some(71) => "a",
            _ => panic!("unexpected callback ID"),
        };
        assert_eq!(
            response["result"]["contentItems"][0]["text"],
            format!("contents of {thread}")
        );
        io.write(
            json!({"method":"item/completed","params":{"threadId":thread,
            "turnId":"t","item":{"type":"dynamicToolCall","id":"tool","status":"completed"}}}),
        )
        .await;
        io.write(delta(thread)).await;
        io.write(done(thread)).await;
    }
}

#[tokio::test]
async fn one_handshake_two_concurrent_project_turns_and_isolated_callbacks() {
    let mut io = Fixture::new();
    let init = io.router.route().unwrap();
    let (a, b) = (io.router.route().unwrap(), io.router.route().unwrap());
    timeout(Duration::from_secs(4), async {
        tokio::join!(clients(init, a, b), server(&mut io));
    })
    .await
    .unwrap();
    assert!(io.router.alive());
}
