//! Apply the public stream to a one-conversation workspace. Only the first
//! and final snapshots come from reads. Even prompts are answered from events.

use super::{Client, Empty, LIMIT, Server, Value, fs, json, timeout};
use miso_client::{Change, ChangeBatch, Changes};
use miso_protocol::{RemovedKind, methods::WORKSPACE_READ};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
struct Cache {
    project: Value,
    account: Value,
    sidebar: Value,
    thread: Value,
    turns: BTreeMap<u64, Value>,
    entries: BTreeMap<String, Value>,
    approval: Value,
    question: Value,
    seen: BTreeSet<String>,
}

impl Cache {
    fn apply(&mut self, changes: Vec<Change>) {
        let mut settled = false;
        for change in changes {
            self.seen
                .insert(json!(change)["type"].as_str().unwrap().into());
            if settled {
                assert!(matches!(change, Change::Question { question: None, .. }));
            }
            match change {
                Change::Project { project, position } => {
                    assert_eq!(position, 0);
                    self.project = json!(project);
                }
                Change::Account { account } => self.account = json!(account),
                Change::Sidebar { sidebar } => self.sidebar = json!(sidebar),
                Change::Thread { thread } => self.thread = json!(thread),
                Change::Turn { turn } => {
                    self.turns.insert(turn.number, json!(turn));
                }
                Change::Entry { entry } => {
                    if json!(entry)["kind"] == "question" {
                        assert_eq!(self.question["questionId"], entry.entry_id);
                        settled = true;
                    }
                    self.entries.insert(entry.entry_id.clone(), json!(entry));
                }
                Change::Text {
                    delta,
                    owner_id,
                    phase,
                } => {
                    let message = self.entries.entry(delta.entry_id.clone()).or_insert_with(|| {
                        json!({
                            "threadId":delta.thread_id, "ownerId":owner_id, "turnId":delta.turn_id,
                            "entryId":delta.entry_id, "position":delta.position, "kind":"message",
                            "role":"assistant", "text":""
                        })
                    });
                    if let Some(phase) = phase {
                        message["phase"] = json!(phase);
                    }
                    let old = message["text"].as_str().unwrap();
                    assert_eq!(old.len() as u64, delta.offset);
                    message["text"] = json!(format!("{old}{}", delta.text));
                }
                Change::Approval { approval, .. } => self.approval = json!(approval),
                Change::Question { question, .. } => {
                    assert_eq!(settled, question.is_none());
                    settled = false;
                    self.question = json!(question);
                }
                Change::Removed {
                    kind: RemovedKind::Account,
                    id,
                } => {
                    assert_eq!(self.account["accountId"], id);
                    self.account = Value::Null;
                }
                Change::Removed { .. } => panic!("unexpected removal"),
            }
        }
        assert!(!settled, "question entry and clear must share a commit");
    }

    fn compare(&self, workspace: &Value, snapshot: &Value) {
        assert_eq!(workspace["projects"], json!([self.project]));
        let accounts: Vec<_> = self.account.as_object().into_iter().collect();
        assert_eq!(workspace["accounts"], json!(accounts));
        assert_eq!(workspace["sidebar"], self.sidebar);
        assert_eq!(workspace["threads"], json!([self.thread]));
        assert_eq!(snapshot["thread"], self.thread);
        assert_eq!(snapshot["question"], self.question);
        let approvals: Vec<_> = self.approval.as_object().into_iter().collect();
        assert_eq!(snapshot["pending"], json!(approvals));
        assert_eq!(
            snapshot["turns"],
            json!(self.turns.values().collect::<Vec<_>>())
        );
        let mut ordered = Vec::new();
        for turn in self.turns.values() {
            let mut entries = self
                .entries
                .values()
                .filter(|e| e["turnId"] == turn["turnId"])
                .collect::<Vec<_>>();
            entries.sort_by_key(|e| e["position"].as_u64().unwrap());
            ordered.extend(entries);
        }
        assert_eq!(snapshot["entries"], json!(ordered));
    }
}

struct Follow<'a> {
    client: &'a Client,
    cursor: String,
    stream: Option<Changes>,
    cache: Cache,
    drops: usize,
}

impl Follow<'_> {
    async fn until(&mut self, done: impl Fn(&Cache) -> bool) {
        timeout(LIMIT, async {
            while !done(&self.cache) {
                if self.stream.is_none() {
                    self.stream = Some(self.client.events_after(&self.cursor).await.unwrap());
                }
                let Some(ChangeBatch::Saved { cursor, changes }) =
                    self.stream.as_mut().unwrap().next().await.unwrap()
                else {
                    panic!("unexpected reset or EOF")
                };
                assert_ne!(cursor, self.cursor);
                self.cache.apply(changes);
                self.cursor = cursor;
                if self.drops == 0 || uuid::Uuid::new_v4().as_bytes()[0] < 96 {
                    self.stream = None;
                    self.drops += 1;
                }
            }
        })
        .await
        .unwrap();
    }
}

#[tokio::test]
async fn random_reconnects_converge_across_every_change_kind() {
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("project");
    fs::create_dir(&project).unwrap();
    let mut server = Server::spawn(
        Server::command(&root.path().join("profile")),
        "change stream fixture",
        LIMIT,
    )
    .await;
    let client = Client::new(&server.base, server.owner.clone()).unwrap();
    let initial = client.request(WORKSPACE_READ, &Empty {}).await.unwrap();
    let mut follow = Follow {
        client: &client,
        cursor: initial.cursor,
        stream: None,
        cache: Cache::default(),
        drops: 0,
    };
    let project = client
        .call("project.register", &json!({"requestId":"p","path":project}))
        .await
        .unwrap();
    let account = client
        .call(
            "account.save",
            &json!({"requestId":"a","name":"Example","agent":"fake"}),
        )
        .await
        .unwrap();
    let receipt = client
        .call(
            "thread.start",
            &json!({
                "requestId":"start", "projectId":project["projectId"],
                "accountId":account["accountId"], "prompt":"entries"
            }),
        )
        .await
        .unwrap();
    let id = &receipt["threadId"];
    follow.until(|c| !c.question.is_null()).await;
    let answer = json!({
        "requestId":"answer", "threadId":id, "turnId":receipt["turnId"],
        "questionId":follow.cache.question["questionId"],
        "answers":[{"fieldId":"1","value":"Brief"}]
    });
    client.call("question.respond", &answer).await.unwrap();
    follow.until(|c| c.thread["status"] == "completed").await;
    let next = client
        .call(
            "turn.start",
            &json!({"requestId":"next","threadId":id,"prompt":"ask"}),
        )
        .await
        .unwrap();
    follow.until(|c| !c.approval.is_null()).await;
    client
        .call(
            "approval.respond",
            &json!({
                "requestId":"deny", "threadId":id, "turnId":next["turnId"],
                "approvalId":follow.cache.approval["approvalId"], "decision":"deny"
            }),
        )
        .await
        .unwrap();
    follow.until(|c| c.thread["status"] == "completed").await;
    client
        .call(
            "turn.start",
            &json!({"requestId":"stream","threadId":id,"prompt":"stream 8192 128 1"}),
        )
        .await
        .unwrap();
    follow
        .until(|c| c.turns.get(&3).is_some_and(|t| t["status"] == "completed"))
        .await;
    // The new stream has to carry whole user entries above the old 16 KiB frame limit.
    client
        .call(
            "turn.start",
            &json!({
                "requestId":"large","threadId":id,"prompt":"x".repeat(24*1024)
            }),
        )
        .await
        .unwrap();
    follow
        .until(|c| c.turns.get(&4).is_some_and(|t| t["status"] == "completed"))
        .await;
    client
        .call(
            "section.create",
            &json!({"requestId":"section","name":"Work"}),
        )
        .await
        .unwrap();
    client
        .call(
            "thread.update",
            &json!({"requestId":"pin","threadId":id,"pinned":true,"title":"Pinned"}),
        )
        .await
        .unwrap();
    follow.until(|c| c.thread["pinned"] == true).await;
    for deleted in [false, true] {
        if deleted {
            client
                .call(
                    "account.remove",
                    &json!({"requestId":"remove","accountId":account["accountId"]}),
                )
                .await
                .unwrap();
            follow.until(|c| c.account.is_null()).await;
        }
        let workspace = client.call("workspace.read", &json!({})).await.unwrap();
        let snapshot = client
            .call("thread.read", &json!({"threadId":id}))
            .await
            .unwrap();
        assert_eq!(workspace["cursor"], follow.cursor);
        assert_eq!(snapshot["cursor"], follow.cursor);
        assert_eq!(workspace["agents"], json!(initial.agents));
        follow.cache.compare(&workspace, &snapshot);
    }
    assert_eq!(follow.cache.seen.len(), 10);
    assert!(follow.drops > 0);
    let mut reset = client.events_after("unrecognized").await.unwrap();
    assert!(matches!(
        reset.next().await.unwrap(),
        Some(ChangeBatch::Reset)
    ));
    assert!(reset.next().await.unwrap().is_none());
    server.child.kill().await.unwrap();
}
