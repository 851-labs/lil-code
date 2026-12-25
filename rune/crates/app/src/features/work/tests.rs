use super::{agents, tasks};
use crate::{Pane, Route, Section, testing::Ui};
use lil_rune_core::{
    connect_direct, fresh_id,
    model::{self, Activity, Open, Threads},
    protocol::{ConfigureTasks, Projects, Status, methods::TASK_CONFIGURE},
    testing::{LossyProxy, Server},
};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use zeroize::Zeroizing;

mod safety;

fn read<T: DeserializeOwned>(value: Value) -> T {
    model::read(&value).unwrap()
}

/// Wait until the lists other features load have caught up with the server.
/// Placing them by hand would race with those features' own replies.
#[track_caller]
fn share(ui: &mut Ui) {
    let threads: Threads = read(ui.call("thread.list", json!({"includeArchived": true})));
    let projects: Projects = read(ui.call("project.list", json!({})));
    ui.until("the shared lists", |app| {
        let shared = &app.shared;
        let threads = threads.threads.iter().all(|thread| {
            let mut mine = shared.threads.iter();
            mine.any(|t| t.thread_id == thread.thread_id)
        });
        let projects = projects.projects.iter().all(|project| {
            let mut mine = shared.projects.iter();
            mine.any(|p| p.project_id == project.project_id)
        });
        threads && projects && !shared.agents.is_empty()
    });
}

/// Press a control that may be below the fold, scrolling to it first.
#[track_caller]
fn tap(ui: &mut Ui, role: &str, name: &str) {
    ui.until_shown(role, name);
    let key = ui.rt().find_all_by_role(role, name)[0].key.clone();
    if let Some(key) = key {
        ui.rt().update(move |_, tx| tx.scroll_into_view(key));
    }
    for _ in 0..90 {
        ui.rt().frame(1.0 / 60.0);
    }
    ui.press(role, name);
}

fn open_tasks(ui: &mut Ui) {
    share(ui);
    ui.act(|app| app.go(Route::Settings(Section::Tasks)));
    ui.until("the task list", |app| {
        app.features.work.tasks.list.is_some()
    });
}

fn enable(ui: &Ui) {
    ui.call(
        "task.configure",
        json!({"requestId": fresh_id(), "enabled": true}),
    );
}

fn event_task(ui: &Ui, project: &str, prompt: &str) -> String {
    let task = ui.call(
        "task.create",
        json!({"requestId": fresh_id(), "projectId": project, "agent": "fake", "prompt": prompt,
            "trigger": {"kind": "event", "eventType": "build.done"}}),
    );
    task["taskId"].as_str().unwrap().into()
}

/// Wait for the newest run of a task to reach a status on the server.
#[track_caller]
fn latest(ui: &mut Ui, task: &str, status: &str) -> Value {
    for _ in 0..500 {
        ui.settle();
        let page = ui.call("task.runs", json!({"taskId": task}));
        if page["runs"][0]["status"] == status {
            return page["runs"][0].clone();
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    panic!("the run never became {status}\n{}", ui.tree());
}

#[test]
fn a_task_is_set_up_run_stopped_and_deleted() {
    let mut ui = Ui::start();
    let project = ui.project("Website");
    open_tasks(&mut ui);
    ui.until_shown("switch", "Run tasks on this computer");
    ui.audit();
    ui.snap("work-off");
    assert!(ui.tree().contains("No tasks yet"));

    // Nothing may run until the person agrees to it.
    ui.refuse("button", "New task");
    assert!(!ui.app().features.work.tasks.draft.open);
    tap(&mut ui, "switch", "Run tasks on this computer");
    ui.snap("work-consent");
    assert!(ui.app().confirm.is_some() && !ui.sent("task.configure"));
    tap(&mut ui, "button", "Turn on tasks");
    ui.until("tasks to be on", |app| {
        (app.features.work.tasks.list.as_ref()).is_some_and(|list| list.enabled)
    });
    assert!(ui.sent("task.configure"));

    tap(&mut ui, "button", "New task");
    tap(&mut ui, "button", "Create task");
    assert!(ui.tree().contains("Say what the agent should do."));
    assert!(!ui.sent("task.create"));
    ui.fill("Prompt", "wait");
    tap(&mut ui, "combobox", "Agent");
    tap(&mut ui, "option", "Test agent");
    tap(&mut ui, "radio", "On an event");
    tap(&mut ui, "button", "Create task");
    assert!(ui.tree().contains("Use up to 96 letters"));
    ui.fill("Event name", "build.done");
    ui.audit();
    ui.snap("work-form-event");
    tap(&mut ui, "button", "Create task");
    ui.until_shown("button", "Run now: wait");
    let list = ui.call("task.list", json!({}));
    let task = list["tasks"][0]["taskId"].as_str().unwrap().to_owned();
    assert_eq!(list["tasks"][0]["projectId"], project);
    assert_eq!(list["tasks"][0]["access"], "none");
    assert_eq!(list["tasks"][0]["trigger"]["eventType"], "build.done");

    tap(&mut ui, "button", "Run now: wait");
    let run = latest(&mut ui, &task, "running");
    tap(&mut ui, "button", "Show runs: wait");
    ui.until_shown("button", "Stop run 1");
    ui.act(|app| app.notices.clear());
    ui.audit();
    ui.snap("work-running");
    tap(&mut ui, "button", "Stop run 1");
    let stopped = latest(&mut ui, &task, "cancelled");
    assert_eq!(stopped["turnId"], run["turnId"]);
    ui.until("the stopped run on screen", |app| {
        let tasks = &app.features.work.tasks;
        (tasks.latest.values()).any(|run| run.status.activity() == Activity::Finished)
    });
    assert!(ui.tree().contains("Canceled"));
    for method in ["task.create", "task.trigger", "task.runs", "task.cancel"] {
        assert!(ui.sent(method), "{method}");
    }

    tap(&mut ui, "button", "Pause: wait");
    ui.until_shown("button", "Resume: wait");
    assert_eq!(ui.call("task.list", json!({}))["tasks"][0]["paused"], true);
    // A paused task can't be started.
    ui.refuse("button", "Run now: wait");
    assert_eq!(ui.call("task.list", json!({}))["tasks"][0]["runCount"], 1);
    tap(&mut ui, "button", "Resume: wait");
    ui.until_shown("button", "Pause: wait");

    tap(&mut ui, "button", "Delete: wait");
    tap(&mut ui, "button", "Cancel");
    assert!(!ui.sent("task.delete"));
    tap(&mut ui, "button", "Delete: wait");
    tap(&mut ui, "button", "Delete task");
    ui.until("the task to go", |app| {
        (app.features.work.tasks.list.as_ref()).is_some_and(|list| list.tasks.is_empty())
    });
    assert!(ui.sent("task.delete") && ui.sent("task.pause"));

    tap(&mut ui, "switch", "Run tasks on this computer");
    ui.until("tasks to be off", |app| {
        (app.features.work.tasks.list.as_ref()).is_some_and(|list| !list.enabled)
    });
}

#[test]
fn a_failed_run_explains_itself_and_opens_its_conversation() {
    let mut ui = Ui::start();
    let project = ui.project("Website");
    enable(&ui);
    let task = event_task(&ui, &project, "crash");
    open_tasks(&mut ui);
    tap(&mut ui, "button", "Run now: crash");
    let run = latest(&mut ui, &task, "failed");
    tap(&mut ui, "button", "Show runs: crash");
    ui.until_shown("listitem", "Run 1, Failed");
    assert!(ui.tree().contains("The agent stopped unexpectedly."));
    // The notice belongs to the shell.
    ui.act(|app| app.notices.clear());
    ui.audit();
    ui.snap("work-failed");
    tap(&mut ui, "button", "Open the conversation from run 1");
    let thread = run["threadId"].as_str().unwrap();
    assert_eq!(ui.app().route, Route::Thread(thread.into()));
}

#[test]
fn a_schedule_is_checked_previewed_and_kept_exactly() {
    let mut ui = Ui::start();
    ui.project("Website");
    enable(&ui);
    open_tasks(&mut ui);
    tap(&mut ui, "button", "New task");
    ui.fill(
        "Prompt",
        "Summarize what changed since yesterday\nKeep it short.",
    );
    tap(&mut ui, "combobox", "Agent");
    tap(&mut ui, "option", "Test agent");
    tap(&mut ui, "radio", "Read only");
    tap(&mut ui, "switch", "Repeat");
    ui.act(|app| {
        tasks::state(app).draft.every = Default::default();
        tasks::state(app).draft.runs = Default::default();
    });
    ui.fill("Repeat every", "0");
    ui.fill("Total runs", "1001");
    tap(&mut ui, "button", "Create task");
    let tree = ui.tree();
    assert!(tree.contains("Enter a whole number") && tree.contains("from 2 to 1000"));
    ui.snap("work-form-errors");
    ui.act(|app| {
        tasks::state(app).draft.every = Default::default();
        tasks::state(app).draft.runs = Default::default();
    });
    ui.fill("Repeat every", "2");
    ui.fill("Total runs", "3");
    tap(&mut ui, "combobox", "Unit");
    tap(&mut ui, "option", "Hours");
    assert!(
        ui.tree()
            .contains("then every 2 hours. The last of 3 runs is")
    );
    ui.audit();
    ui.snap("work-form");
    let due = ui.app().features.work.tasks.draft.start.value().unwrap();
    let due = super::words::instant(due).unwrap();
    tap(&mut ui, "button", "Create task");
    ui.until("the new task", |app| {
        (app.features.work.tasks.list.as_ref()).is_some_and(|list| list.tasks.len() == 1)
    });
    let task = ui.call("task.list", json!({}))["tasks"][0].clone();
    assert_eq!(
        task["trigger"],
        json!({"kind": "schedule", "dueAt": due, "repeat": {"intervalSeconds": 7200, "maxRuns": 3}})
    );
    assert_eq!(
        (&task["access"], &task["nextDueAt"]),
        (&json!("read"), &json!(due))
    );
    assert!(
        ui.tree().contains(&super::words::at(due, true))
            || ui.tree().contains(&super::words::at(due, false))
    );
    // The server starts schedules. The app doesn't pretend otherwise.
    assert!(!ui.tree().contains("Run now"));
    tap(
        &mut ui,
        "button",
        "Show runs: Summarize what changed since yesterday",
    );
    ui.until("no runs", |app| {
        let open = app.features.work.tasks.history.as_ref();
        open.is_some_and(|open| open.page.is_some())
    });
    ui.act(|app| app.notices.clear());
    ui.audit();
    ui.snap("work-schedule");
}

#[test]
fn a_due_task_runs_alone_and_a_blocked_one_says_why() {
    let mut ui = Ui::start();
    let project = ui.project("Website");
    enable(&ui);
    let holder = ui.call(
        "thread.start",
        json!({"requestId": fresh_id(), "projectId": project, "location": {"kind": "local"},
            "agent": "fake", "access": "none", "prompt": "wait"}),
    );
    let make = |ui: &Ui, prompt: &str| -> String {
        let task = ui.call(
            "task.create",
            json!({"requestId": fresh_id(), "projectId": project, "agent": "fake",
                "prompt": prompt, "paused": true, "trigger": {"kind": "schedule", "dueAt": 1000}}),
        );
        task["taskId"].as_str().unwrap().into()
    };
    let blocked = make(&ui, "blocked");
    open_tasks(&mut ui);
    // Its time has passed, so resuming starts it. Say so first.
    tap(&mut ui, "button", "Resume: blocked");
    tap(&mut ui, "button", "Resume");
    let run = latest(&mut ui, &blocked, "failed");
    assert_eq!(
        (&run["error"], &run["threadId"]),
        (&json!("busy"), &Value::Null)
    );
    ui.until("the finished schedule", |app| {
        !app.features.work.tasks.latest.is_empty()
    });
    tap(&mut ui, "button", "Show runs: blocked");
    ui.until_shown("listitem", "Run 1, Failed");
    let tree = ui.tree();
    assert!(tree.contains("Another conversation was using this project."));
    assert!(tree.contains("there is no conversation") && tree.contains("Finished"));
    ui.snap("work-blocked");

    ui.call(
        "turn.cancel",
        json!({"requestId": fresh_id(), "threadId": holder["threadId"], "turnId": holder["turnId"]}),
    );
    for _ in 0..200 {
        let list = ui.call("thread.list", json!({}));
        if list["threads"][0]["status"] == "cancelled" {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let free = make(&ui, "hello");
    tap(&mut ui, "button", "Resume: hello");
    tap(&mut ui, "button", "Resume");
    latest(&mut ui, &free, "completed");
    // The change arrives without anyone asking.
    ui.until("the result on screen", |app| {
        let run = app.features.work.tasks.latest.get(&free);
        run.is_some_and(|run| run.status.activity() == Activity::Finished)
    });
}

#[test]
fn long_histories_load_in_pages() {
    let mut ui = Ui::start();
    let project = ui.project("Website");
    enable(&ui);
    let task = event_task(&ui, &project, "hello");
    for n in 1..=23 {
        ui.call(
            "task.trigger",
            json!({"requestId": fresh_id(), "taskId": task, "eventType": "build.done",
                "eventId": format!("build-{n}")}),
        );
        latest(&mut ui, &task, "completed");
    }
    open_tasks(&mut ui);
    tap(&mut ui, "button", "Show runs: hello");
    let shown = |app: &crate::App| {
        let open = app.features.work.tasks.history.as_ref();
        open.and_then(|open| open.page.as_ref())
            .map_or(0, |page| page.runs.len())
    };
    ui.until("the first page", |app| shown(app) == 20);
    assert!(ui.tree().contains("event build-23"));
    tap(&mut ui, "button", "Show earlier runs");
    ui.until("every run", |app| shown(app) == 23);
    assert!(!ui.shows("button", "Show earlier runs"));
    // A refresh keeps the pages already open.
    ui.act(|app| app.refresh(&crate::Hint::Everything));
    ui.until("the refresh", |app| {
        app.api
            .as_ref()
            .is_some_and(|api| api.log().iter().filter(|c| c.method == "task.runs").count() >= 4)
    });
    assert_eq!(shown(ui.app()), 23);
}

#[test]
fn unfamiliar_schedules_and_results_stay_unknown() {
    let mut ui = Ui::start();
    let project = ui.project("Website");
    enable(&ui);
    open_tasks(&mut ui);
    let list = json!({"enabled": true, "later": 1, "tasks": [{
        "taskId": "k", "projectId": project, "agent": "robot", "accountId": null, "model": null,
        "access": "root", "prompt": "Odd", "trigger": {"kind": "lunar", "phase": 3},
        "paused": false, "nextDueAt": null, "runCount": 1
    }]});
    let run = json!({"taskId": "k", "runNumber": 1, "startedAt": 1000, "eventId": null, "dueAt": null,
        "threadId": "t", "turnId": "u", "status": "hibernating", "error": "solar_flare"});
    let (list, run): (tasks::TaskList, tasks::Run) = (read(list), read(run));
    ui.hold();
    ui.act(move |app| {
        let state = tasks::state(app);
        state.latest.insert("k".into(), run);
        state.list = Some(list);
    });
    let tree = ui.tree();
    for words in [
        "Unknown schedule (lunar)",
        "Unknown access (root)",
        "Unknown (hibernating)",
        "robot",
    ] {
        assert!(tree.contains(words), "{words}\n{tree}");
    }
    assert!(!tree.contains("Run now") && !tree.contains("Finished"));
    ui.audit();
    ui.snap("work-unknown");
}

/// A window whose server's replies can be lost. Keep the runtime alive.
fn lossy() -> (Ui, LossyProxy, tokio::runtime::Runtime) {
    let server = Server::start();
    let net = tokio::runtime::Runtime::new().unwrap();
    let proxy = net.block_on(LossyProxy::start(&server));
    let (url, token) = (proxy.url.clone(), Zeroizing::new(server.token.clone()));
    let ui = Ui::with(server, move |server| {
        Box::pin(async move { connect_direct(&url, token, None, Some(server.dir.path())).await })
    });
    (ui, proxy, net)
}

#[test]
fn a_lost_reply_never_makes_a_second_task() {
    let (mut ui, proxy, _net) = lossy();
    ui.project("Website");
    enable(&ui);
    open_tasks(&mut ui);
    tap(&mut ui, "button", "New task");
    ui.fill("Prompt", "hello");
    tap(&mut ui, "combobox", "Agent");
    tap(&mut ui, "option", "Test agent");
    proxy.lose_replies(true);
    tap(&mut ui, "button", "Create task");
    ui.until("the lost reply", |app| app.unresolved.len() == 1);
    proxy.lose_replies(false);
    let draft = &ui.app().features.work.tasks.draft;
    assert!(draft.open && draft.prompt.text == "hello" && !draft.sending);
    ui.snap("work-unconfirmed");
    ui.refuse("button", "Create task");
    tap(&mut ui, "button", "Retry same request");
    ui.until("the original receipt", |app| app.unresolved.is_empty());
    let list = ui.call("task.list", json!({}));
    assert_eq!(list["tasks"].as_array().unwrap().len(), 1);
    let draft = &ui.app().features.work.tasks.draft;
    assert!(!draft.open && draft.prompt.text.is_empty());
}

#[test]
fn a_narrow_token_sees_why_tasks_are_closed() {
    let mut ui = Ui::with(Server::start(), |server| {
        Box::pin(server.scoped(&["read", "run"], None))
    });
    ui.act(|app| app.go(Route::Settings(Section::Tasks)));
    assert!(ui.tree().contains("Tasks need owner access"));
    assert!(!ui.sent("task.list"));
    ui.audit();
    ui.snap("work-denied");
}

// Agents

fn start_thread(ui: &Ui, project: Option<&str>, access: &str, prompt: &str) -> String {
    let receipt = ui.call(
        "thread.start",
        json!({"requestId": fresh_id(), "projectId": project, "location": {"kind": "local"},
            "agent": "fake", "access": access, "prompt": prompt}),
    );
    receipt["threadId"].as_str().unwrap().into()
}

/// Wait on the server for a conversation's status, then for the window to show it.
#[track_caller]
fn thread_is(ui: &mut Ui, id: &str, status: &str) {
    for _ in 0..500 {
        let list = ui.call("thread.list", json!({}));
        let found = list["threads"].as_array().unwrap().iter();
        if found
            .clone()
            .any(|t| t["threadId"] == id && t["status"] == status)
        {
            let status: Open<Status> = serde_json::from_value(json!(status)).unwrap();
            return ui.until("the window to show it", |app| {
                let mut mine = app.shared.threads.iter();
                mine.any(|t| t.thread_id == id && t.status == status)
            });
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    panic!("the conversation never became {status}");
}

fn open_agents(ui: &mut Ui, id: &str) {
    share(ui);
    let id = id.to_owned();
    ui.act(move |app| {
        app.open_thread(id);
        app.show_pane(Pane::Agents);
    });
}

fn delegate(ui: &mut Ui, prompt: &str) {
    ui.fill("What should the agent do?", prompt);
    let before = ui.app().features.work.agents.list.as_ref();
    let before = before.map_or(0, |list| list.children.len());
    tap(ui, "button", "Start agent");
    ui.until("the new agent", |app| {
        let list = app.features.work.agents.list.as_ref();
        list.is_some_and(|list| list.children.len() == before + 1)
    });
}

fn waits(ui: &mut Ui) -> usize {
    let api = ui.app().api.clone().unwrap();
    let log = api.log();
    log.iter().filter(|c| c.method == "subagent.wait").count()
}

#[test]
fn agents_start_report_stop_and_reach_their_limit() {
    let mut ui = Ui::start();
    let project = ui.project("Website");
    let parent = start_thread(&ui, Some(&project), "read", "wait");
    thread_is(&mut ui, &parent, "running");
    open_agents(&mut ui, &parent);
    ui.until_shown("button", "Start agent");
    ui.audit();
    ui.snap("work-agents-empty");
    assert!(ui.tree().contains("never change them"));
    // Nothing is running, so nothing waits.
    assert!(!ui.app().features.work.agents.waiting());

    delegate(&mut ui, "wait");
    ui.until("a bounded wait", |app| app.features.work.agents.waiting());
    delegate(&mut ui, "crash");
    delegate(&mut ui, &"long answer ".repeat(1000));
    share(&mut ui);
    ui.until("two results", |app| {
        let list = app.features.work.agents.list.as_ref();
        list.is_some_and(|list| {
            let done = |c: &&agents::Child| c.status.activity() == Activity::Finished;
            list.children.iter().filter(done).count() == 2
        })
    });
    let tree = ui.tree();
    assert!(tree.contains("Failed") && tree.contains("The result is cut short here"));
    tap(&mut ui, "button", "Show all of the result from agent 3");
    tap(&mut ui, "button", "Show less of the result from agent 3");
    ui.audit();
    ui.snap("work-agents");

    delegate(&mut ui, "hello");
    ui.until_shown(
        "status",
        "This turn has started all 4 agents it can. Finished ones count too.",
    );
    assert!(!ui.shows("button", "Start agent"));

    // The wait ends when the last one does.
    tap(&mut ui, "button", "Stop agent 1");
    ui.until("everything to finish", |app| {
        let agents = &app.features.work.agents;
        !agents.waiting() && agents.list.as_ref().is_some_and(|list| list.complete)
    });
    for method in [
        "subagent.start",
        "subagent.list",
        "subagent.wait",
        "subagent.cancel",
    ] {
        assert!(ui.sent(method), "{method}");
    }
    assert!(waits(&mut ui) <= 3, "waits must not spin");
    let children = ui.app().features.work.agents.list.clone().unwrap().children;
    let child = children[0].thread_id.clone();
    share(&mut ui);
    let access = |ui: &Ui, id: &str| {
        let list = ui.call("thread.list", json!({}));
        let found = list["threads"].as_array().unwrap().iter();
        found.clone().find(|t| t["threadId"] == id).unwrap()["access"].clone()
    };
    assert_eq!(access(&ui, &child), "read");

    // A delegated conversation links back and offers nothing more.
    tap(&mut ui, "button", "Open conversation of agent 1");
    assert_eq!(ui.app().route, Route::Thread(child));
    ui.until_shown("button", "Open parent conversation");
    assert!(!ui.shows("button", "Start agent"));
    ui.audit();
    ui.snap("work-agents-child");
    tap(&mut ui, "button", "Open parent conversation");
    assert_eq!(ui.app().route, Route::Thread(parent));
}

#[test]
fn a_wait_ends_with_its_subject_or_its_panel() {
    let mut ui = Ui::start();
    let first = start_thread(&ui, None, "none", "wait");
    let second = start_thread(&ui, None, "none", "wait");
    thread_is(&mut ui, &first, "running");
    thread_is(&mut ui, &second, "running");
    open_agents(&mut ui, &first);
    ui.until_shown("button", "Start agent");
    delegate(&mut ui, "wait");
    ui.until("the wait", |app| app.features.work.agents.waiting());
    ui.fill("What should the agent do?", "only for the first");

    // Another conversation gets neither the wait, the list nor the words.
    let id = second.clone();
    ui.act(move |app| app.open_thread(id));
    ui.until("the second list", |app| {
        app.features.work.agents.list.is_some()
    });
    let agents = &ui.app().features.work.agents;
    assert!(!agents.waiting() && !agents.has_words(&second));
    assert!(agents.list.as_ref().unwrap().children.is_empty());

    let id = first.clone();
    ui.act(move |app| app.open_thread(id));
    ui.until("the wait again", |app| app.features.work.agents.waiting());
    assert!(ui.tree().contains("only for the first"));
    // Hiding the panel ends it, whichever control hides it.
    tap(&mut ui, "button", "Hide panel");
    assert!(!ui.app().features.work.agents.waiting());
    tap(&mut ui, "button", "Show panel");
    ui.until("the wait after showing", |app| {
        app.features.work.agents.waiting()
    });
    ui.act(|app| app.show_pane(Pane::Files));
    assert!(!ui.app().features.work.agents.waiting());
    ui.act(|app| app.show_pane(Pane::Agents));
    ui.until("the wait once more", |app| {
        app.features.work.agents.waiting()
    });
    // Until the list is known, neither is the limit.
    ui.act(|app| agents::state(app).list = None);
    assert!(!ui.shows("button", "Start agent") && ui.tree().contains("Loading agents"));
    ui.act(|app| app.go(Route::New));
    assert!(!ui.app().features.work.agents.waiting());
    assert_eq!(waits(&mut ui), 0, "abandoned waits leave no reply");
}

#[test]
fn earlier_turns_keep_their_agents_in_reach() {
    let mut ui = Ui::start();
    let parent = start_thread(&ui, None, "none", "wait");
    thread_is(&mut ui, &parent, "running");
    open_agents(&mut ui, &parent);
    ui.until_shown("button", "Start agent");
    delegate(&mut ui, "wait");
    // The parent finishes on its own and starts another turn. Its agent runs on.
    let turn = ui.app().thread().unwrap().turn_id.clone();
    ui.call(
        "turn.steer",
        json!({"requestId": fresh_id(), "threadId": parent, "turnId": turn, "prompt": "go on"}),
    );
    thread_is(&mut ui, &parent, "completed");
    ui.until_says("while this conversation is working");
    ui.call(
        "turn.start",
        json!({"requestId": fresh_id(), "threadId": parent, "prompt": "wait", "access": "none",
            "expectedHeadTurnId": turn}),
    );
    thread_is(&mut ui, &parent, "running");
    ui.until("the new turn's list", |app| {
        let list = app.features.work.agents.list.as_ref();
        list.is_some_and(|list| list.children.is_empty())
    });
    // The shared list, which the sidebar loads on its own time, names it.
    ui.until_shown("heading", "From earlier turns");
    ui.audit();
    ui.snap("work-agents-earlier");
    tap(&mut ui, "button", "Stop “wait”");
    ui.until("the stop", |app| {
        app.features.work.agents.stopping.is_empty()
    });
    assert!(ui.sent("subagent.cancel"));
}

#[test]
fn remote_and_read_only_conversations_offer_no_controls() {
    let server = Server::start();
    let mut ui = Ui::with(server, |server| Box::pin(server.scoped(&["read"], None)));
    let parent = start_thread(&ui, None, "none", "wait");
    thread_is(&mut ui, &parent, "running");
    open_agents(&mut ui, &parent);
    ui.until("the list", |app| app.features.work.agents.list.is_some());
    assert!(ui.tree().contains("can’t start agents"));
    ui.audit();
    ui.hold();
    ui.act(|app| {
        for thread in &mut app.shared.threads {
            thread.owner_id = "elsewhere".into();
        }
    });
    ui.act(agents::sync);
    assert!(ui.tree().contains("runs on another device"));
    assert!(ui.app().features.work.agents.list.is_none());
    ui.audit();
}

/// Leave the main column as wide as it is in the smallest window.
fn squeeze(ui: &mut Ui, sidebar: f32, panel: f32) {
    ui.act(move |app| {
        let pane = |width: f32| rune_kit::PaneState::new(width).range(200.0, 900.0);
        app.sidebar_pane = pane(sidebar);
        let open = app.inspector.is_open();
        app.inspector = pane(panel);
        app.inspector.set_open(open);
    });
}

#[test]
fn long_names_fit_the_smallest_window() {
    let mut ui = Ui::start();
    let long = "An unreasonably long project name that keeps going well past any sensible width";
    let project = ui.project(long);
    enable(&ui);
    let prompt = "Averyveryveryveryveryveryveryveryveryveryverylongwordwithoutspaces and then a sentence that also goes on for quite some time";
    let task = event_task(&ui, &project, prompt);
    open_tasks(&mut ui);
    squeeze(&mut ui, 744.0, 440.0);
    let name = super::words::brief(prompt);
    tap(&mut ui, "button", &format!("Run now: {name}"));
    latest(&mut ui, &task, "completed");
    // In a window this small the notice covers the task's own buttons.
    ui.act(|app| app.notices.clear());
    tap(&mut ui, "button", &format!("Show runs: {name}"));
    ui.until_shown("button", "Open the conversation from run 1");
    ui.audit();
    ui.snap("work-narrow");
    tap(&mut ui, "button", "New task");
    ui.audit();
    ui.snap("work-narrow-form");

    let parent = start_thread(&ui, Some(&project), "edit", "wait");
    thread_is(&mut ui, &parent, "running");
    open_agents(&mut ui, &parent);
    squeeze(&mut ui, 264.0, 320.0);
    ui.until_shown("button", "Start agent");
    ui.audit();
    delegate(&mut ui, prompt);
    delegate(&mut ui, "wait");
    share(&mut ui);
    ui.until("the answer", |app| {
        let list = app.features.work.agents.list.as_ref();
        list.is_some_and(|list| list.children[0].result.is_some())
    });
    ui.audit();
    ui.snap("work-agents-narrow");
}

/// Tests have no provider key, so the server must refuse the made-up account.
#[test]
fn an_account_task_needs_a_key_and_a_refusal_keeps_the_draft() {
    let mut ui = Ui::start();
    ui.project("Website");
    enable(&ui);
    open_tasks(&mut ui);
    ui.hold();
    ui.act(|app| {
        let mut codex = app.shared.agents[0].clone();
        codex.agent = "codex".into();
        codex.available = true;
        app.shared.agents = vec![codex];
        app.shared.accounts = read(json!([
            {"accountId": "0b8f4c1e-6d2a-4f3b-9c57-1a2b3c4d5e6f", "name": "Work key", "agent": "codex", "provider": "openai",
                "auth": "apiKey", "credentialStatus": "apiKey"},
            {"accountId": "plan", "name": "My plan", "agent": "codex", "provider": "openai",
                "auth": "subscription", "credentialStatus": "localLogin"},
        ]));
    });
    tap(&mut ui, "button", "New task");
    ui.fill("Prompt", "hello");
    if ui.app().features.work.tasks.draft.agent.is_none() {
        tap(&mut ui, "combobox", "Agent");
        tap(&mut ui, "option", "Codex");
    }
    tap(&mut ui, "button", "Create task");
    assert!(ui.tree().contains("Choose an account with an API key."));
    assert!(!ui.sent("task.create"));
    tap(&mut ui, "combobox", "Account");
    assert!(!ui.shows("option", "My plan"));
    tap(&mut ui, "option", "Work key");
    ui.fill("Model", "some-model");
    let app = ui.app();
    let request = app.features.work.tasks.draft.input(app, 0).ok().unwrap();
    assert_eq!(
        request.account_id.as_deref(),
        Some("0b8f4c1e-6d2a-4f3b-9c57-1a2b3c4d5e6f")
    );
    assert_eq!(request.model.as_deref(), Some("some-model"));
    tap(&mut ui, "button", "Create task");
    ui.until("the refusal", |app| {
        app.features.work.tasks.draft.failure.is_some()
    });
    let log = ui.app().api.clone().unwrap().log();
    let call = log.iter().find(|call| call.method == "task.create");
    assert!(call.unwrap().failure.is_some());
    let draft = &ui.app().features.work.tasks.draft;
    assert!(draft.open && draft.prompt.text == "hello" && !draft.sending);
    assert!(ui.app().unresolved.is_empty());
    ui.audit();
    ui.snap("work-form-refused");
}

#[test]
fn earlier_runs_arrive_even_when_a_new_one_appears() {
    let mut ui = Ui::start();
    let project = ui.project("Website");
    enable(&ui);
    let task = event_task(&ui, &project, "hello");
    let run = |ui: &mut Ui, n: usize| {
        ui.call(
            "task.trigger",
            json!({"requestId": fresh_id(), "taskId": task, "eventType": "build.done",
                "eventId": format!("build-{n}")}),
        );
        latest(ui, &task, "completed");
    };
    for n in 1..=22 {
        run(&mut ui, n);
    }
    open_tasks(&mut ui);
    tap(&mut ui, "button", "Show runs: hello");
    let shown = |app: &crate::App| {
        let open = app.features.work.tasks.history.as_ref();
        open.and_then(|open| open.page.as_ref())
            .map_or(0, |page| page.runs.len())
    };
    ui.until("the first page", |app| shown(app) == 20);
    ui.hold();
    run(&mut ui, 23);
    // The refresh lands before the answer to the press.
    ui.rt().update(|app, _| super::tasks::load_history(app));
    std::thread::sleep(std::time::Duration::from_millis(300));
    ui.rt().update(|app, _| super::tasks::load_earlier(app));
    ui.until("every run", |app| shown(app) == 23);
}

/// A confirmed "off" must not be undone by an old "on" that got no answer.
#[test]
fn a_newer_choice_replaces_an_unconfirmed_one() {
    let mut ui = Ui::start();
    let api = ui.app().api.clone().unwrap();
    let choice = |enabled| ConfigureTasks {
        request_id: fresh_id(),
        enabled,
    };
    let item = api
        .prepare(TASK_CONFIGURE, &choice(true), None, "Turn on tasks")
        .unwrap();
    ui.act(|app| {
        app.unresolved.push(crate::app::Unresolved {
            item,
            failure: None,
            retrying: false,
        });
        app.send(
            TASK_CONFIGURE,
            choice(false),
            None,
            "Turn off tasks",
            |_, _| {},
        );
    });
    ui.until("the newer choice", |app| app.unresolved.is_empty());
    assert_eq!(ui.call("task.list", json!({}))["enabled"], false);
}

#[test]
fn stopping_a_run_is_announced_and_never_opens_it() {
    let mut ui = Ui::start();
    let project = ui.project("Website");
    enable(&ui);
    event_task(&ui, &project, "wait");
    open_tasks(&mut ui);
    ui.space("button", "Run now: wait");
    ui.space("button", "Show runs: wait");
    ui.until_shown("button", "Stop run 1");
    ui.said();
    ui.space("button", "Stop run 1");
    ui.until_focused("Hide runs: wait");
    let said = ui.said();
    assert!(
        said.iter().any(|words| words == "Run 1 stopped"),
        "{said:?}"
    );
}

#[test]
fn the_last_earlier_runs_take_focus_from_their_button() {
    let mut ui = Ui::start();
    let project = ui.project("Website");
    enable(&ui);
    let task = event_task(&ui, &project, "hello");
    for n in 1..=22 {
        ui.call(
            "task.trigger",
            json!({"requestId": fresh_id(), "taskId": task, "eventType": "build.done",
                "eventId": format!("build-{n}")}),
        );
        latest(&mut ui, &task, "completed");
    }
    open_tasks(&mut ui);
    ui.space("button", "Show runs: hello");
    ui.space("button", "Show earlier runs");
    ui.until_focused("Open the conversation from run 2");
}

#[test]
fn agents_lead_to_their_conversations() {
    let mut ui = Ui::start();
    let project = ui.project("Website");
    let parent = start_thread(&ui, Some(&project), "read", "wait");
    thread_is(&mut ui, &parent, "running");
    open_agents(&mut ui, &parent);
    ui.until_shown("button", "Start agent");
    for (number, prompt) in [(1, "wait"), (2, "hello"), (3, "hello"), (4, "hello")] {
        ui.fill("What should the agent do?", prompt);
        ui.space("button", "Start agent");
        ui.until_shown("button", &format!("Open conversation of agent {number}"));
    }
    // There's no room for a fifth, so the form is gone.
    ui.until_focused("Open conversation of agent 4");
    ui.leads("Stop agent 1", "Open conversation of agent 1");
    ui.space("button", "Open conversation of agent 1");
    // Nothing can be sent there, so Tab goes on in it.
    ui.until_shown("button", "Open parent conversation");
    ui.settle();
    ui.key(rune::Key::Tab);
    let start = std::time::Instant::now();
    while ui.focused().is_empty() {
        assert!(start.elapsed().as_secs() < 10, "Tab did nothing");
        std::thread::sleep(std::time::Duration::from_millis(10));
        ui.settle();
    }
    ui.leads("Open parent conversation", "Message");
}

#[test]
fn a_run_leads_to_its_conversation() {
    let mut ui = Ui::start();
    let project = ui.project("Website");
    enable(&ui);
    let task = event_task(&ui, &project, "hello");
    open_tasks(&mut ui);
    ui.space("button", "Run now: hello");
    if ui.app().confirm.is_some() {
        ui.space("button", "Run now");
    }
    latest(&mut ui, &task, "completed");
    ui.space("button", "Show runs: hello");
    ui.leads("Open the conversation from run 1", "Message");
}

#[test]
fn return_in_the_agents_prompt_keeps_focus() {
    let mut ui = Ui::start();
    let project = ui.project("Website");
    let parent = start_thread(&ui, Some(&project), "read", "wait");
    thread_is(&mut ui, &parent, "running");
    open_agents(&mut ui, &parent);
    ui.until_shown("button", "Start agent");
    let box_ = "What should the agent do?";
    for number in 1..=4 {
        ui.fill(box_, "hello");
        ui.rt().focus_by_role("textbox", box_);
        ui.key(rune::Key::Enter);
        ui.until_shown("button", &format!("Open conversation of agent {number}"));
        ui.until_focused(if number < 4 {
            box_
        } else {
            "Open conversation of agent 4"
        });
    }
}

#[test]
fn every_field_of_a_task_is_in_sight_when_it_has_focus() {
    let mut ui = Ui::start();
    ui.project("Website");
    enable(&ui);
    open_tasks(&mut ui);
    tap(&mut ui, "button", "New task");
    for (width, height) in [(1240.0, 800.0), (900.0, 540.0), (760.0, 480.0)] {
        ui.resize(width, height);
        ui.act(|app| app.notices.clear());
        ui.tabs_in_sight();
    }
}

#[test]
fn the_prompt_for_an_agent_is_in_sight_when_it_has_focus() {
    let mut ui = Ui::start();
    let project = ui.project("Website");
    let parent = start_thread(&ui, Some(&project), "edit", "wait");
    thread_is(&mut ui, &parent, "running");
    open_agents(&mut ui, &parent);
    for prompt in ["one", "two", "three"] {
        delegate(&mut ui, prompt);
    }
    // An agent that finishes takes its Stop button with it.
    ui.until("three finished agents", |app| {
        let list = app.features.work.agents.list.as_ref().unwrap();
        let mut statuses = list.children.iter().map(|child| child.status.activity());
        statuses.all(|activity| activity == Activity::Finished)
    });
    for (width, height) in [(1240.0, 800.0), (900.0, 540.0), (760.0, 480.0)] {
        ui.resize(width, height);
        ui.act(|app| app.notices.clear());
        ui.tabs_in_sight();
    }
}

#[test]
fn a_restart_goes_on_with_the_prompt_for_an_agent() {
    let mut ui = Ui::start();
    let project = ui.project("Website");
    let parent = start_thread(&ui, Some(&project), "edit", "wait");
    thread_is(&mut ui, &parent, "running");
    open_agents(&mut ui, &parent);
    let field = "What should the agent do?";
    ui.until_shown("textbox", field);
    ui.rt().focus_by_role("textbox", field);
    ui.settle();
    ui.type_out("one ");
    ui.come_back();
    ui.until_focused(field);
    ui.type_out("two");
    assert!(ui.tree().contains("one two"), "{}", ui.tree());
}

#[test]
fn a_confirmed_run_is_no_longer_called_unconfirmed() {
    let (mut ui, proxy, _net) = lossy();
    let project = ui.project("Website");
    enable(&ui);
    let _task = event_task(&ui, &project, "hello");
    open_tasks(&mut ui);
    proxy.lose_replies(true);
    ui.act(|app| {
        let task = app.features.work.tasks.list.as_ref().unwrap().tasks[0].clone();
        tasks::trigger(app, &task);
    });
    ui.until("the lost reply", |app| app.unresolved.len() == 1);
    proxy.lose_replies(false);
    tap(&mut ui, "button", "Retry same request");
    ui.until("the receipt", |app| app.unresolved.is_empty());
    assert!(ui.app().features.work.tasks.problem.is_none());
    ui.settle();
    assert!(!ui.tree().contains("Not confirmed"));
}

#[test]
fn changes_made_after_a_lost_reply_stay_in_the_form() {
    let (mut ui, proxy, _net) = lossy();
    ui.project("Website");
    enable(&ui);
    open_tasks(&mut ui);
    tap(&mut ui, "button", "New task");
    ui.fill("Prompt", "hello");
    tap(&mut ui, "combobox", "Agent");
    tap(&mut ui, "option", "Test agent");
    proxy.lose_replies(true);
    tap(&mut ui, "button", "Create task");
    ui.until("the lost reply", |app| app.unresolved.len() == 1);
    proxy.lose_replies(false);
    tap(&mut ui, "switch", "Create it paused");
    ui.act(|app| {
        let draft = &mut app.features.work.tasks.draft;
        draft.model.insert("another-model");
    });
    tap(&mut ui, "button", "Retry same request");
    ui.until("the original receipt", |app| app.unresolved.is_empty());
    let draft = &ui.app().features.work.tasks.draft;
    assert!(draft.open && draft.paused && draft.model.text == "another-model");
    let mut notices = ui.app().notices.iter();
    assert!(notices.any(|notice| notice.text.contains("later changes are still in the form")));
}

#[test]
fn a_refused_task_leaves_focus_by_the_reason() {
    let mut ui = Ui::start();
    ui.resize(900.0, 540.0);
    ui.project("Website");
    enable(&ui);
    open_tasks(&mut ui);
    ui.hold();
    // The server doesn't know this account.
    ui.act(|app| {
        let mut codex = app.shared.agents[0].clone();
        codex.agent = "codex".into();
        codex.available = true;
        app.shared.agents = vec![codex];
        app.shared.accounts = read(json!([{
            "accountId": fresh_id(), "name": "Work key", "agent": "codex",
            "provider": "openai", "auth": "apiKey", "credentialStatus": "apiKey"
        }]));
    });
    ui.space("button", "New task");
    ui.fill("Prompt", "hello");
    if ui.app().features.work.tasks.draft.agent.is_none() {
        tap(&mut ui, "combobox", "Agent");
        tap(&mut ui, "option", "Codex");
    }
    tap(&mut ui, "combobox", "Account");
    tap(&mut ui, "option", "Work key");
    ui.fill("Model", "some-model");
    ui.space("button", "Create task");
    ui.until("the refusal", |app| {
        app.features.work.tasks.draft.failure.is_some()
    });
    ui.until_focused("Create task");
    ui.until_in_sight();
    ui.audit();
}

#[test]
fn the_last_agents_result_doesnt_push_focus_away() {
    let mut ui = Ui::start();
    let project = ui.project("Website");
    let parent = start_thread(&ui, Some(&project), "read", "wait");
    thread_is(&mut ui, &parent, "running");
    open_agents(&mut ui, &parent);
    ui.resize(900.0, 540.0);
    for prompt in ["one", "two", "three"] {
        delegate(&mut ui, prompt);
    }
    ui.fill("What should the agent do?", "crash");
    ui.space("button", "Start agent");
    ui.until("four results", |app| {
        let list = app.features.work.agents.list.as_ref().unwrap();
        let mut all = list.children.iter();
        list.children.len() == 4 && all.all(|c| c.status.activity() == Activity::Finished)
    });
    ui.until_focused("Open conversation of agent 4");
    ui.until_in_sight();
    ui.audit();
}

fn write_task(ui: &mut Ui, words: &str) {
    tap(ui, "button", "New task");
    ui.fill("Prompt", words);
    tap(ui, "combobox", "Agent");
    tap(ui, "option", "Test agent");
}

#[test]
fn a_confirmed_task_is_no_longer_called_unconfirmed() {
    let (mut ui, proxy, _net) = lossy();
    ui.project("Website");
    enable(&ui);
    open_tasks(&mut ui);
    write_task(&mut ui, "hello");
    proxy.lose_replies(true);
    tap(&mut ui, "button", "Create task");
    ui.until("the lost reply", |app| app.unresolved.len() == 1);
    proxy.lose_replies(false);
    tap(&mut ui, "switch", "Create it paused");
    tap(&mut ui, "button", "Retry same request");
    ui.until("the receipt", |app| app.unresolved.is_empty());
    ui.act(|app| app.notices.clear());
    ui.settle();
    let says = ui.tree().contains("It may already have happened");
    assert!(!says, "a confirmed task is still called unconfirmed");
}

#[test]
fn a_late_answer_never_clears_another_task() {
    use crate::recovery::{Act, tapped};
    let (mut ui, relay) = tapped(Server::start());
    ui.project("Website");
    enable(&ui);
    open_tasks(&mut ui);
    write_task(&mut ui, "first");
    relay.set("first", Act::HoldReply);
    tap(&mut ui, "button", "Create task");
    std::thread::sleep(std::time::Duration::from_millis(500));
    ui.settle();
    let url = relay.url.clone();
    let (token, dir) = (
        ui.server.token.clone().into(),
        ui.server.dir.path().to_owned(),
    );
    let api = ui
        .tokio
        .block_on(connect_direct(&url, token, None, Some(&dir)))
        .unwrap();
    ui.act(move |app| app.connected(api));
    ui.until("the stream", |app| app.live);
    open_tasks(&mut ui);
    assert_eq!(ui.app().unresolved.len(), 1);
    tap(&mut ui, "button", "I checked it");
    ui.until("settled", |app| app.unresolved.is_empty());
    // Other words now, in the same form, on their way.
    ui.act(|app| {
        app.features
            .work
            .tasks
            .draft
            .prompt
            .replace_text("second, long instructions")
    });
    // Tasks were turned off elsewhere a moment ago, so this one is refused.
    ui.call(
        "task.configure",
        json!({"requestId": "off", "enabled": false}),
    );
    ui.act(super::draft::create);
    ui.until("the refusal", |app| {
        app.features.work.tasks.draft.failure.is_some()
    });
    relay.pass();
    ui.until("the late answer", |app| {
        app.notices
            .iter()
            .any(|n| n.text.contains("Confirmed: Create"))
    });
    ui.settle();
    let draft = &ui.app().features.work.tasks.draft;
    assert_eq!(draft.prompt.text, "second, long instructions");
}

#[test]
fn the_calendar_closes_when_focus_leaves_it() {
    let mut ui = Ui::start();
    ui.project("Website");
    enable(&ui);
    open_tasks(&mut ui);
    ui.space("button", "New task");
    ui.space("button", "Choose date");
    ui.until_shown("button", "Next month");
    ui.said();
    let picker = ui.app().features.work.tasks.draft.start.picker().unwrap();
    let (year, month) = (picker.year(), picker.month());
    let (year, month) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    ui.space("button", "Next month");
    ui.hears(&super::words::month(year, month));
    for _ in 0..12 {
        ui.key(rune::Key::Tab);
        ui.settle();
        if !ui.shows("button", "Next month") {
            break;
        }
    }
    assert!(!ui.shows("button", "Next month"));
    ui.until_focused("Choose date");
    // Escape works from its own buttons as well as from a day.
    ui.space("button", "Choose date");
    ui.until_shown("button", "Next month");
    ui.rt().focus_by_role("button", "Next month");
    ui.settle();
    ui.key(rune::Key::Escape);
    ui.until_focused("Choose date");
    assert!(!ui.shows("button", "Next month"));
    // A restart closes it too, and leads back to its button.
    ui.space("button", "Choose date");
    ui.until_shown("button", "Next month");
    ui.come_back();
    ui.until_focused("Choose date");
    assert!(!ui.shows("button", "Next month"));
}

#[test]
fn an_old_result_never_scrolls_the_agents_back() {
    let mut ui = Ui::start();
    let project = ui.project("Website");
    let parent = start_thread(&ui, Some(&project), "read", "wait");
    thread_is(&mut ui, &parent, "running");
    open_agents(&mut ui, &parent);
    delegate(&mut ui, "one");
    ui.until("the result", |app| {
        let list = app.features.work.agents.list.as_ref().unwrap();
        list.children.iter().all(|child| child.result.is_some())
    });
    tap(&mut ui, "button", "Stop");
    ui.until("the end", |app| {
        let thread = app.thread();
        thread.is_some_and(|thread| thread.status.activity() == Activity::Finished)
    });
    for _ in 0..3 {
        ui.act(agents::load);
        ui.hold();
        assert!(!ui.app().features.work.agents.landed);
    }
}

fn once(ui: &Ui, project: &str, prompt: &str, due: u64, paused: bool) -> String {
    let task = ui.call(
        "task.create",
        json!({"requestId": fresh_id(), "projectId": project, "agent": "fake",
            "prompt": prompt, "paused": paused, "trigger": {"kind": "schedule", "dueAt": due}}),
    );
    task["taskId"].as_str().unwrap().into()
}

fn asked(ui: &mut Ui) -> String {
    let question = ui.app().confirm.as_ref().unwrap();
    format!("{}\n{}", question.title, question.body)
}

/// A one-time task that can't start uses up its only run. The question before
/// it says that it runs.
#[test]
fn resuming_into_a_busy_project_warns_that_the_run_is_lost() {
    let mut ui = Ui::start();
    let project = ui.project("Website");
    enable(&ui);
    let holder = start_thread(&ui, Some(&project), "none", "wait");
    let task = once(&ui, &project, "only once", 1000, true);
    open_tasks(&mut ui);
    let known = ui
        .app()
        .shared
        .threads
        .iter()
        .any(|t| t.thread_id == holder && t.status.activity() != Activity::Finished);
    assert!(known, "the app knows that the project is in use");
    tap(&mut ui, "button", "Resume: only once");
    let words = asked(&mut ui);
    tap(&mut ui, "button", "Resume");
    let run = latest(&mut ui, &task, "failed");
    assert_eq!(run["error"], "busy");
    let list = ui.call("task.list", json!({}));
    assert_eq!(list["tasks"][0]["nextDueAt"], Value::Null, "none left");
    assert!(
        !words.contains("it runs as soon as you resume it"),
        "it never ran, and never will: {words}"
    );
}

#[test]
fn turning_tasks_on_doesnt_promise_runs_that_cant_happen() {
    let mut ui = Ui::start();
    let project = ui.project("Website");
    enable(&ui);
    let first = once(&ui, &project, "wait", 1000, true);
    let second = once(&ui, &project, "wait", 1000, true);
    ui.call(
        "task.configure",
        json!({"requestId": fresh_id(), "enabled": false}),
    );
    for task in [&first, &second] {
        ui.call(
            "task.pause",
            json!({"requestId": fresh_id(), "taskId": task, "paused": false}),
        );
    }
    open_tasks(&mut ui);
    tap(&mut ui, "switch", "Run tasks on this computer");
    let words = asked(&mut ui);
    tap(&mut ui, "button", "Turn on tasks");
    let ended = |ui: &Ui, task: &str| {
        let page = ui.call("task.runs", json!({"taskId": task}));
        page["runs"][0].clone()
    };
    let mut runs = vec![];
    for _ in 0..500 {
        ui.settle();
        runs = vec![ended(&ui, &first), ended(&ui, &second)];
        if runs.iter().all(|run| !run.is_null()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let failed = runs.iter().filter(|run| run["error"] == "busy").count();
    assert_eq!(failed, 1, "{runs:?}");
    assert!(
        !words.contains("2 are past their start time and will run right away"),
        "one never ran, and never will: {words}"
    );
}

fn focus_after(ui: &mut Ui) -> String {
    for _ in 0..200 {
        ui.settle();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    ui.focused()
}

#[test]
fn deleting_with_the_form_open_keeps_focus() {
    let mut ui = Ui::start();
    let project = ui.project("Website");
    enable(&ui);
    event_task(&ui, &project, "hello");
    open_tasks(&mut ui);
    ui.space("button", "New task");
    ui.until_focused("Prompt");
    ui.fill("Prompt", "half written");
    ui.space("button", "Delete: hello");
    ui.space("button", "Delete task");
    ui.until("the task to go", |app| {
        (app.features.work.tasks.list.as_ref()).is_some_and(|list| list.tasks.is_empty())
    });
    let at = focus_after(&mut ui);
    assert!(!at.is_empty());
}

#[test]
fn earlier_runs_that_fail_say_so_in_sight() {
    let mut ui = Ui::start();
    let project = ui.project("Website");
    enable(&ui);
    let task = event_task(&ui, &project, "hello");
    for n in 1..=22 {
        ui.call(
            "task.trigger",
            json!({"requestId": fresh_id(), "taskId": task,
            "eventType": "build.done", "eventId": format!("build-{n}")}),
        );
        latest(&mut ui, &task, "completed");
    }
    open_tasks(&mut ui);
    ui.resize(760.0, 480.0);
    ui.space("button", "Show runs: hello");
    ui.until_shown("button", "Show earlier runs");
    ui.rt().focus_by_role("button", "Show earlier runs");
    ui.settle();
    ui.pause();
    assert!(ui.tab_reaches("Show earlier runs"));
    ui.pause();
    ui.server.stop();
    ui.until("offline", |app| !app.live);
    ui.pause();
    ui.key(rune::Key::Text(" ".into()));
    ui.until("the refusal", |app| {
        app.features
            .work
            .tasks
            .history
            .as_ref()
            .is_some_and(|open| open.earlier_failure.is_some())
    });
    ui.pause();
    ui.snap("earlier-failed");
    assert_eq!(ui.focused(), "Show earlier runs");
    let alerts = ui.rt().elements();
    let alert = alerts
        .iter()
        .find(|e| e.key.as_deref() == Some("earlier-failure"));
    assert!(alert.is_some_and(|e| e.rect[1] > 0.0 && e.rect[1] + e.rect[3] < 480.0));
}

#[test]
fn a_lost_agent_keeps_focus() {
    use crate::recovery::{Act, tapped};
    let (mut ui, tap) = tapped(Server::start());
    ui.rt().poll = crate::shell::spec().poll;
    let project = ui.project("Website");
    let parent = start_thread(&ui, Some(&project), "read", "wait");
    thread_is(&mut ui, &parent, "running");
    open_agents(&mut ui, &parent);
    ui.until_shown("button", "Start agent");
    ui.fill("What should the agent do?", "hello");
    tap.set("subagent.start", Act::LoseReply);
    ui.space("button", "Start agent");
    ui.until("the loss", |app| app.unresolved.len() == 1);
    ui.pause();
    ui.settle();
    ui.snap("agent-lost");
    assert!(!ui.focused().is_empty());
}

/// The same, with a real reply that was lost.
#[test]
fn a_lost_refresh_keeps_the_place_on_the_tasks_page() {
    use crate::recovery::{Act, tapped};
    let (mut ui, tap) = tapped(Server::start());
    let project = ui.project("Website");
    enable(&ui);
    event_task(&ui, &project, "hello");
    open_tasks(&mut ui);
    ui.until_shown("button", "New task");
    ui.rt().focus_by_role("button", "New task");
    ui.settle();
    tap.set("task.list", Act::LoseReply);
    // As when an event says that tasks changed.
    ui.act(|app| app.refresh(&crate::Hint::Everything));
    ui.until("the failure", |app| {
        app.features.work.tasks.failure.is_some()
    });
    ui.pause();
    ui.snap("tasks-lost");
    assert_eq!(ui.focused(), "New task");
}

#[test]
fn projects_that_share_a_name_differ_in_the_task_form() {
    let mut ui = Ui::start();
    ui.twins();
    enable(&ui);
    open_tasks(&mut ui);
    ui.press("button", "New task");
    ui.press("combobox", "Project");
    ui.pause();
    ui.snap("task-projects");
    ui.distinct();
}
