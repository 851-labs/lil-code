//! Nothing runs twice, nothing typed is lost or misplaced, and text from
//! elsewhere can't hide what it says.

use super::*;
use crate::{features, shell};

const AGENT: &str = "What should the agent do?";
const HIDDEN: &str = "\u{202E}";
const SPELLED: &str = "\\u{202E}";

/// What a text field on screen holds.
fn value(ui: &mut Ui, name: &str) -> Option<String> {
    fn find(node: &Value, name: &str) -> Option<String> {
        let role = node["role"].as_str().unwrap_or_default();
        if role.contains("text-input") && node["name"] == name {
            return Some(node["value"].as_str().unwrap_or_default().into());
        }
        let mut children = node["children"].as_array()?.iter();
        children.find_map(|child| find(child, name))
    }
    find(&serde_json::from_str(&ui.tree()).unwrap(), name)
}

/// Every name and value on screen, as a person would read them.
fn says(ui: &mut Ui, words: &str) -> bool {
    fn any(node: &Value, words: &str) -> bool {
        let has = |field: &str| node[field].as_str().is_some_and(|s| s.contains(words));
        has("name")
            || has("value")
            || (node["children"].as_array()).is_some_and(|all| all.iter().any(|c| any(c, words)))
    }
    any(&serde_json::from_str(&ui.tree()).unwrap(), words)
}

fn children(ui: &Ui, parent: &str) -> usize {
    let threads = ui.call("thread.list", json!({"includeArchived": true}));
    let all = threads["threads"].as_array().unwrap().iter();
    all.filter(|t| t["parent"]["parentThreadId"] == parent)
        .count()
}

fn runs(ui: &Ui, task: &str) -> usize {
    let page = ui.call("task.runs", json!({"taskId": task}));
    page["runs"].as_array().unwrap().len()
}

fn visit(ui: &mut Ui, thread: &str) {
    let id = thread.to_owned();
    ui.act(move |app| app.open_thread(id));
}

/// Give a request nobody should have sent time to arrive.
fn linger(ui: &mut Ui) {
    for _ in 0..30 {
        ui.settle();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

fn reconnect(ui: &mut Ui) {
    let api = ui.tokio.block_on(ui.server.owner()).unwrap();
    ui.act(move |app| app.connected(api));
    ui.until("the refresh stream", |app| app.live);
}

/// Connect to another server, which must see nothing typed for this one.
fn move_away(ui: &mut Ui, other: &Server) {
    let api = ui.tokio.block_on(other.owner()).unwrap();
    ui.act(move |app| app.connected(api));
    ui.until("the other server", |app| app.live);
}

#[test]
fn a_lost_start_cant_run_the_agent_twice() {
    let (mut ui, proxy, _net) = lossy();
    let parent = start_thread(&ui, None, "none", "wait");
    let other = start_thread(&ui, None, "none", "wait");
    thread_is(&mut ui, &parent, "running");
    thread_is(&mut ui, &other, "running");
    open_agents(&mut ui, &parent);
    ui.until_shown("button", "Start agent");
    ui.fill(AGENT, "wait");
    proxy.lose_replies(true);
    ui.press("button", "Start agent");
    ui.until("the lost reply", |app| app.unresolved.len() == 1);
    proxy.lose_replies(false);
    ui.until("the window to catch up", |app| {
        let list = app.features.work.agents.list.as_ref();
        app.live && list.is_some_and(|list| list.children.len() == 1)
    });
    assert_eq!(value(&mut ui, AGENT).as_deref(), Some("wait"));

    // A fresh request would be a second agent, by mouse or by keyboard.
    ui.refuse("button", "Start agent");
    ui.act(agents::start);
    linger(&mut ui);
    assert_eq!(children(&ui, &parent), 1);
    assert!(says(&mut ui, "settle the notice at the top"));
    ui.audit();
    ui.snap("work-agents-unconfirmed");

    // It says nothing about another conversation.
    visit(&mut ui, &other);
    ui.until_shown("button", "Start agent");
    assert!(!says(&mut ui, "settle the notice at the top"));
    ui.fill(AGENT, "wait");
    ui.press("button", "Start agent");
    ui.until("the other agent", |app| {
        let list = app.features.work.agents.list.as_ref();
        list.is_some_and(|list| list.children.len() == 1)
    });

    ui.press("button", "Retry same request");
    ui.until("the original receipt", |app| app.unresolved.is_empty());
    assert_eq!((children(&ui, &parent), children(&ui, &other)), (1, 1));
    visit(&mut ui, &parent);
    ui.until_shown("button", "Start agent");
    assert!(!says(&mut ui, "settle the notice at the top"));
    // The confirmed prompt is gone, so the next press can't repeat it.
    assert_eq!(value(&mut ui, AGENT).as_deref(), Some(""));
}

#[test]
fn a_lost_run_cant_run_the_task_twice() {
    let (mut ui, proxy, _net) = lossy();
    let (site, docs) = (ui.project("Website"), ui.project("Docs"));
    enable(&ui);
    let task = event_task(&ui, &site, "wait");
    let other = event_task(&ui, &docs, "hello");
    open_tasks(&mut ui);
    proxy.lose_replies(true);
    ui.press("button", "Run now: wait");
    ui.until("the lost reply", |app| app.unresolved.len() == 1);
    proxy.lose_replies(false);
    ui.until("the window to catch up", |app| app.live);
    latest(&mut ui, &task, "running");
    // Free the project, so only the app stands between a press and a rerun.
    ui.press("button", "Show runs: wait");
    ui.press("button", "Stop run 1");
    latest(&mut ui, &task, "cancelled");
    ui.refuse("button", "Run now: wait");
    linger(&mut ui);
    assert_eq!(runs(&ui, &task), 1);
    assert!(says(&mut ui, "settle the notice at the top"));
    ui.audit();
    ui.snap("work-run-unconfirmed");

    // Other tasks and everything that stops work stay in reach.
    ui.press("button", "Run now: hello");
    latest(&mut ui, &other, "completed");
    ui.press("button", "Pause: wait");
    ui.until_shown("button", "Resume: wait");
    ui.press("button", "Resume: wait");
    ui.until_shown("button", "Pause: wait");

    ui.press("button", "Retry same request");
    ui.until("the original receipt", |app| app.unresolved.is_empty());
    assert_eq!(runs(&ui, &task), 1);
    // Settled, so another run is a new decision again.
    ui.press("button", "Run now: wait");
    latest(&mut ui, &task, "running");
    assert_eq!(runs(&ui, &task), 2);
}

#[test]
fn an_agent_prompt_stays_with_its_conversation() {
    let mut ui = Ui::unconnected(Server::start());
    let issued = ui.call(
        "client.issue",
        json!({"requestId": fresh_id(), "scopes": ["read", "run"]}),
    );
    let token = Zeroizing::new(issued["token"].as_str().unwrap().to_owned());
    let (url, dir) = (ui.server.url.clone(), ui.server.dir.path().to_owned());
    let narrow = (ui.tokio).block_on(connect_direct(&url, token, None, Some(&dir)));
    let narrow = narrow.unwrap();
    ui.act(move |app| app.connected(narrow));
    ui.until("the refresh stream", |app| app.live);
    let first = start_thread(&ui, None, "none", "wait");
    let second = start_thread(&ui, None, "none", "wait");
    thread_is(&mut ui, &first, "running");
    thread_is(&mut ui, &second, "running");
    open_agents(&mut ui, &first);
    ui.until_shown("button", "Start agent");
    assert_eq!(features::unsaved(ui.app()), None);
    ui.fill(AGENT, "for the first");

    // Through a view without the panel, which once lost track of the owner.
    ui.act(|app| app.go(Route::Settings(Section::General)));
    visit(&mut ui, &second);
    ui.until_shown("button", "Start agent");
    assert_eq!(value(&mut ui, AGENT).as_deref(), Some(""));
    assert_eq!(
        features::unsaved(ui.app()).as_deref(),
        Some("instructions for a new agent")
    );
    ui.fill(AGENT, "for the second");
    // And straight from one conversation to the other.
    visit(&mut ui, &first);
    ui.until_shown("button", "Start agent");
    assert_eq!(value(&mut ui, AGENT).as_deref(), Some("for the first"));

    ui.call(
        "client.revoke",
        json!({"requestId": fresh_id(), "clientId": issued["clientId"]}),
    );
    ui.until("access to end", |app| app.revoked && app.api.is_none());
    assert!(ui.app().features.work.agents.list.is_none());
    ui.act(|app| assert!(!shell::may_quit(app)));
    assert!(says(
        &mut ui,
        "You’ll lose instructions for new agents in 2 conversations"
    ));
    ui.press("button", "Cancel");
    reconnect(&mut ui);
    for (thread, words) in [(&second, "for the second"), (&first, "for the first")] {
        open_agents(&mut ui, thread);
        ui.until_shown("button", "Start agent");
        assert_eq!(value(&mut ui, AGENT).as_deref(), Some(words));
    }

    // The words outlast the turn, and the panel says so.
    let turn = ui.app().thread().unwrap().turn_id.clone();
    ui.call(
        "turn.cancel",
        json!({"requestId": fresh_id(), "threadId": first, "turnId": turn}),
    );
    thread_is(&mut ui, &first, "cancelled");
    assert!(says(&mut ui, "What you typed for a new agent is kept."));

    let elsewhere = Server::start();
    move_away(&mut ui, &elsewhere);
    assert_eq!(features::unsaved(ui.app()), None);
    reconnect(&mut ui);
    open_agents(&mut ui, &second);
    ui.until_shown("button", "Start agent");
    assert_eq!(value(&mut ui, AGENT).as_deref(), Some(""));
}

#[test]
fn a_new_task_survives_other_views_and_lost_access() {
    let mut ui = Ui::start();
    let project = ui.project("Website");
    enable(&ui);
    open_tasks(&mut ui);
    ui.press("button", "New task");
    assert_eq!(features::unsaved(ui.app()), None);
    ui.fill("Prompt", "hello");
    ui.press("combobox", "Agent");
    ui.press("option", "Test agent");
    ui.press("radio", "Read files");
    ui.press("radio", "On an event");
    ui.fill("Event name", "build.done");

    ui.act(|app| app.go(Route::Settings(Section::General)));
    ui.act(|app| app.go(Route::Settings(Section::Tasks)));
    assert_eq!(value(&mut ui, "Prompt").as_deref(), Some("hello"));

    // Only the owner sees tasks, and the owner's token can't be revoked here.
    // Losing it runs the same step.
    ui.act(|app| app.disconnect());
    assert!(ui.app().features.work.tasks.list.is_none());
    ui.act(|app| assert!(!shell::may_quit(app)));
    assert!(says(&mut ui, "You’ll lose a new task."));
    ui.press("button", "Cancel");
    // Someone turned tasks off meanwhile. The words wait for that too.
    let switch = |ui: &Ui, on: bool| {
        ui.call(
            "task.configure",
            json!({"requestId": fresh_id(), "enabled": on}),
        );
    };
    switch(&ui, false);
    reconnect(&mut ui);
    open_tasks(&mut ui);
    assert_eq!(value(&mut ui, "Prompt").as_deref(), Some("hello"));
    assert_eq!(value(&mut ui, "Event name").as_deref(), Some("build.done"));
    assert!(says(&mut ui, "Your words stay here."));
    ui.snap("work-form-kept");
    switch(&ui, true);
    ui.until("tasks to be on", |app| {
        (app.features.work.tasks.list.as_ref()).is_some_and(|list| list.enabled)
    });
    ui.press("button", "Create task");
    ui.until_shown("button", "Run now: hello");
    let made = ui.call("task.list", json!({}))["tasks"][0].clone();
    assert_eq!(
        (&made["projectId"], &made["access"]),
        (&json!(project), &json!("read"))
    );
    assert_eq!(features::unsaved(ui.app()), None);

    ui.press("button", "New task");
    ui.fill("Prompt", "only for this server");
    let elsewhere = Server::start();
    move_away(&mut ui, &elsewhere);
    assert_eq!(features::unsaved(ui.app()), None);
    reconnect(&mut ui);
    open_tasks(&mut ui);
    ui.until_shown("button", "New task");
    assert_eq!(value(&mut ui, "Prompt"), None);
}

#[test]
fn text_from_elsewhere_cant_hide_what_it_says() {
    let mut ui = Ui::start();
    let project = ui.project(&format!("Web{HIDDEN}site"));
    enable(&ui);
    let prompt = format!("hi{HIDDEN}there");
    let task = event_task(&ui, &project, &prompt);
    ui.call(
        "task.trigger",
        json!({"requestId": fresh_id(), "taskId": task, "eventType": "build.done",
            "eventId": format!("build{HIDDEN}1")}),
    );
    latest(&mut ui, &task, "completed");
    open_tasks(&mut ui);
    // Only this feature's own text from here on.
    ui.act(|app| app.sidebar_pane.set_open(false));
    let name = format!("hi{SPELLED}there");
    ui.press("button", &format!("Show runs: {name}"));
    ui.until_shown("button", "Open the conversation from run 1");
    for words in [
        &name,
        &format!("Web{SPELLED}site"),
        &format!("build{SPELLED}1"),
    ] {
        assert!(says(&mut ui, words), "{words}");
    }
    assert!(!says(&mut ui, HIDDEN));
    ui.snap("work-visible");
    ui.press("button", &format!("Delete: {name}"));
    assert!(says(&mut ui, &format!("“{name}” won’t run again")));
    assert!(!says(&mut ui, HIDDEN));
    ui.press("button", "Cancel");
    ui.press("button", "New task");
    assert!(says(&mut ui, &format!("Web{SPELLED}site")) && !says(&mut ui, HIDDEN));

    let parent = start_thread(&ui, None, "none", "wait");
    thread_is(&mut ui, &parent, "running");
    open_agents(&mut ui, &parent);
    ui.until_shown("button", "Start agent");
    delegate(&mut ui, &prompt);
    share(&mut ui);
    ui.until("the answer", |app| {
        let list = app.features.work.agents.list.as_ref();
        list.is_some_and(|list| list.children[0].result.is_some())
    });
    // The agent got exactly what was typed. Only the label is spelled out.
    let list = ui.app().features.work.agents.list.clone().unwrap();
    assert!(list.children[0].result.as_ref().unwrap().contains(HIDDEN));
    assert!(says(&mut ui, &name) && !says(&mut ui, HIDDEN));
    ui.press("button", "Open conversation of agent 1");
    ui.until_shown("button", "Open parent conversation");
}
