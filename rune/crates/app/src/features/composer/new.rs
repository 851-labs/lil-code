//! The page for starting a conversation: the message, who works on it, where,
//! and with what access.

use super::{
    drafts::{self, Draft, Place},
    parts::{self, Editor, Pick},
    send::{self, Act, Plan},
};
use crate::features::connection::{self, Missing};
use crate::ui::Says as _;
use crate::{
    App,
    app::Hint,
    features::accounts::{self, InspectedModel},
    ui,
};
use lil_rune_core::protocol::{
    Access, Account, Location, ReasoningEffort, StartThread,
    methods::{AGENT_INSPECT, DEVICE_LIST, REMOTE_THREAD_START, THREAD_START},
};
use rune::{Cx, El, TextEdit, Tx, col, row, text};
use rune_kit::{
    ButtonVariant, Callout, Kit, RadioGroup, RadioItem, RadioSurface, SelectOption, TextInput,
};

/// Menu IDs for choices that aren't server IDs.
const NOBODY: &str = "";
const HERE: &str = "";

/// The draft's choices after applying defaults and dropping any that no
/// longer exist.
struct Choice<'a> {
    agent: Option<String>,
    needs_account: bool,
    account: Option<&'a Account>,
    /// The chosen account isn't listed any more. No other one replaces it.
    gone: bool,
    model: Option<String>,
    effort: Option<ReasoningEffort>,
    host: Host<'a>,
}

/// Where the conversation runs.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Host<'a> {
    Here,
    Device(&'a str),
    /// Chosen before, but not known to be paired now. Nothing starts until
    /// it is, because access was given for that device.
    Missing(&'a str),
}

impl<'a> Host<'a> {
    fn id(self) -> Option<&'a str> {
        match self {
            Self::Here => None,
            Self::Device(id) | Self::Missing(id) => Some(id),
        }
    }
}

/// Agents by name, with whether this device can run each and whether it
/// needs an account.
fn agents(app: &App) -> Vec<(String, bool, bool)> {
    let mut agents: Vec<_> = app
        .shared
        .agents
        .iter()
        .map(|agent| (agent.agent.clone(), agent.available, agent.requires_account))
        .collect();
    // A narrow reader may see its account but no agent list.
    for account in &app.shared.accounts {
        if !agents.iter().any(|(name, ..)| *name == account.agent) {
            agents.push((account.agent.clone(), true, true));
        }
    }
    agents
}

fn choice<'a>(app: &'a App, draft: &'a Draft) -> Choice<'a> {
    let start = &draft.start;
    let agents = agents(app);
    let preferences = app.shared.preferences.as_ref();
    let known = |name: &&str| agents.iter().any(|(agent, ..)| agent == name);
    let preferred = preferences.and_then(|p| p.default_agent.as_deref());
    let devices = &app.features.composer.devices;
    let host = match start.host.as_deref() {
        None => Host::Here,
        Some(id) if devices.iter().any(|device| device.device_id == id) => Host::Device(id),
        Some(id) => Host::Missing(id),
    };
    // A chosen agent is kept when it isn't listed, so another never takes its
    // place unasked.
    let agent = start
        .agent
        .as_deref()
        .or_else(|| preferred.filter(known))
        .map(str::to_owned)
        .or_else(|| {
            let ready = agents.iter().find(|(_, available, _)| *available);
            ready.or(agents.first()).map(|(name, ..)| name.clone())
        });
    let needs_account = agents
        .iter()
        .any(|(name, _, needs)| Some(name) == agent.as_ref() && *needs);
    let matching: Vec<_> = app
        .shared
        .accounts
        .iter()
        .filter(|account| Some(&account.agent) == agent.as_ref())
        .collect();
    let find = |id: Option<&str>| {
        let id = id?;
        matching.iter().find(|a| a.account_id == id).copied()
    };
    // An account that bills separately is only ever used by choosing it. The
    // server doesn't fall back to one either, but can't tell who chose.
    let gone = start.account.as_ref().is_some_and(|id| {
        !matching.is_empty() && !app.shared.accounts.iter().any(|a| a.account_id == *id)
    });
    let usual = || {
        find(preferences.and_then(|p| p.default_account_id.as_deref()))
            .or(match matching[..] {
                [only] => Some(only),
                _ => None,
            })
            .filter(|account| !parts::billed(account))
    };
    let account = find(start.account.as_deref()).or_else(|| (!gone).then(usual).flatten());
    let typed = start.model.text.trim();
    let model = if typed.is_empty() {
        default_model(app, agent.as_deref()).map(str::to_owned)
    } else {
        Some(typed.to_owned())
    };
    let known = models(app, agent.as_deref(), account);
    let effort = start
        .effort
        .filter(|effort| efforts(agent.as_deref(), known, model.as_deref()).contains(effort));
    Choice {
        agent,
        needs_account,
        account,
        gone,
        model,
        effort,
        host,
    }
}

/// The saved default belongs to the default agent.
fn default_model<'a>(app: &'a App, agent: Option<&str>) -> Option<&'a str> {
    let preferences = app.shared.preferences.as_ref()?;
    let model = preferences.default_model.as_deref()?;
    (agent.is_some() && agent == preferences.default_agent.as_deref() && !model.is_empty())
        .then_some(model)
}

/// What the last check of this agent and account listed, if there was one.
fn models<'a>(
    app: &'a App,
    agent: Option<&str>,
    account: Option<&Account>,
) -> &'a [InspectedModel] {
    let account = account.map(|account| account.account_id.as_str());
    agent.map_or(&[], |agent| app.features.accounts.models(agent, account))
}

/// The levels this model takes, or every level of the agent when that isn't
/// known.
pub fn efforts(
    agent: Option<&str>,
    known: &[InspectedModel],
    model: Option<&str>,
) -> Vec<ReasoningEffort> {
    use ReasoningEffort::*;
    let all: &[_] = match agent {
        Some("codex") => &[None, Minimal, Low, Medium, High, Xhigh],
        Some("claude") => &[Low, Medium, High, Xhigh, Max],
        _ => &[],
    };
    let listed = match model {
        Some(model) => known.iter().find(|found| found.id == model),
        Option::None => known.iter().find(|found| found.default == Some(true)),
    };
    let takes = |level: &ReasoningEffort| {
        listed.is_none_or(|found| {
            found.reasoning_efforts.is_empty()
                || found.reasoning_efforts.iter().any(|e| e == level.as_str())
        })
    };
    all.iter().copied().filter(takes).collect()
}

fn effort_name(effort: ReasoningEffort) -> &'static str {
    match effort {
        ReasoningEffort::None => "None",
        ReasoningEffort::Minimal => "Minimal",
        ReasoningEffort::Low => "Low",
        ReasoningEffort::Medium => "Medium",
        ReasoningEffort::High => "High",
        ReasoningEffort::Xhigh => "Extra high",
        ReasoningEffort::Max => "Maximum",
    }
}

/// Change a choice, then save the draft.
fn set(app: &mut App, change: impl FnOnce(&mut Draft)) {
    change(&mut app.features.composer.drafts.new);
    drafts::touch(app);
}

/// Access was granted for one project, so another starts at none.
fn choose_project(draft: &mut Draft, id: &str) {
    let project = (id != NOBODY).then(|| id.to_owned());
    if draft.start.project != project {
        draft.start.project = project;
        draft.access = Access::None;
        draft.start.worktree = false;
    }
}

/// The same project can be a different folder on another device.
fn choose_host(draft: &mut Draft, id: &str) {
    let host = (id != HERE).then(|| id.to_owned());
    if draft.start.host != host {
        draft.start.host = host;
        draft.access = Access::None;
        draft.start.worktree = false;
    }
}

/// Why the chosen device can't be used, and what to do.
fn missing(app: &App, host: &str) -> String {
    let device = parts::device_name(host);
    let state = &app.features.composer;
    if !app.allows(REMOTE_THREAD_START, None) || !app.allows(DEVICE_LIST, None) {
        format!("This connection can’t start conversations on {device}. Choose where this runs.")
    } else if state.devices_listed {
        format!("{device} isn’t paired any more. Choose where this runs.")
    } else if state.devices_failure.is_some() {
        format!("Can’t check that {device} is still paired. Wait, or choose where this runs.")
    } else {
        format!("Checking that {device} is still paired.")
    }
}

/// Why agents or accounts may be missing here though the server has them.
fn unread(app: &App) -> Option<&'static str> {
    match accounts::known(app) {
        Some(true) => None,
        Some(false) => Some("The list of agents didn’t load."),
        None => Some("Loading agents…"),
    }
}

/// Why this can't start yet. Empty when there's simply nothing written.
fn problem(app: &App, draft: &Draft, choice: &Choice) -> Option<String> {
    let project = draft.start.project.as_deref();
    let allowed = match choice.host {
        Host::Missing(host) => return Some(missing(app, host)),
        Host::Device(_) => app.allows(REMOTE_THREAD_START, None),
        Host::Here => app.allows(THREAD_START, project),
    };
    if !allowed {
        return Some("This connection can’t start conversations here.".into());
    }
    if choice.host == Host::Here
        && project.is_none()
        && app.api.as_ref().is_some_and(|api| api.one_project())
    {
        return Some("This connection is limited to one project. Choose it.".into());
    }
    let Some(agent) = choice.agent.as_deref() else {
        return Some(
            unread(app)
                .unwrap_or("No agent is available yet. Add an account in Settings.")
                .into(),
        );
    };
    if let Some(words) = parts::outdated(app) {
        return Some(words);
    }
    if !agents(app).iter().any(|(name, ..)| name == agent) {
        return Some(unread(app).map_or_else(
            || {
                format!(
                    "{} isn’t available. Choose another agent.",
                    parts::agent_name(agent)
                )
            },
            Into::into,
        ));
    }
    let known = models(app, Some(agent), choice.account);
    let model = known
        .iter()
        .find(|found| Some(&found.id) == choice.model.as_ref());
    if let Some(words) = send::problem(draft, Some(agent), model, project) {
        return Some(words);
    }
    // The usual agent isn't known, so don't quietly start another.
    if draft.start.agent.is_none()
        && let Some(words) = unread(app)
    {
        return Some(words.into());
    }
    let name = parts::agent_name(agent);
    if choice.gone {
        return Some("The account you chose was removed. Choose another.".into());
    }
    if choice.needs_account && choice.account.is_none() {
        let any = app.shared.accounts.iter().any(|a| a.agent == agent);
        if let Some(words) = unread(app).filter(|_| !any) {
            return Some(words.into());
        }
        return Some(if any {
            format!("Choose an account for {name}.")
        } else {
            format!("Add a {name} account in Settings first.")
        });
    }
    if draft.access != Access::None && choice.host == Host::Here {
        let known = project.and_then(|id| app.project(id));
        if project.is_some() && known.is_none() {
            return Some(
                "This project isn’t listed here. Choose another, or wait a moment.".into(),
            );
        }
        if known.is_some_and(|project| !project.trusted || project.path.is_none()) {
            return Some(
                "This project has no trusted folder on this device. Set it up in Settings, or choose no project access."
                    .into(),
            );
        }
    }
    let model = choice.model.as_deref();
    match agent {
        // Another device takes these only from its own owner.
        "gemini" | "antigravity" if matches!(choice.host, Host::Device(_)) => Some(format!(
            "{name} runs only on this device. Choose it, or another agent."
        )),
        "opencode" if !model.is_some_and(|model| model.starts_with("openai/")) => {
            Some("OpenCode needs a model that starts with “openai/”.".into())
        }
        "gemini" | "antigravity" if model.is_none() => {
            Some(format!("{name} needs a Gemini model."))
        }
        "gemini" | "antigravity" if project.is_some() => Some(format!(
            "{name} works without a project. Choose “No project”."
        )),
        _ => None,
    }
}

/// `None` while the chosen device isn't known to be paired.
fn plan(draft: &Draft, choice: &Choice) -> Option<Plan> {
    let host = match choice.host {
        Host::Here => None,
        Host::Device(id) => Some(id.to_owned()),
        Host::Missing(_) => return None,
    };
    let base = draft.start.base.text.trim();
    let input = StartThread {
        request_id: String::new(),
        project_id: draft.start.project.clone(),
        location: if draft.start.worktree && draft.access != Access::None {
            Location::NewWorktree {
                base: if base.is_empty() { "HEAD" } else { base }.into(),
            }
        } else {
            Location::Local
        },
        agent: choice.agent.clone(),
        account_id: choice.account.map(|account| account.account_id.clone()),
        model: choice.model.clone(),
        effort: choice.effort,
        access: draft.access,
        prompt: String::new(),
        attachment_ids: vec![],
    };
    Some(Plan {
        place: Place::New,
        project: draft.start.project.clone(),
        label: "Start a conversation".into(),
        act: Act::Start {
            input: Box::new(input),
            host,
        },
    })
}

pub fn page(app: &App, k: &Kit, _: &mut Cx<App>, layer: &mut Vec<El>) -> El {
    let Some(drafts) = drafts::current(app) else {
        return ui::loading(k, "Loading your draft");
    };
    let draft = &drafts.new;
    let choice = choice(app, draft);
    let problem = problem(app, draft, &choice);
    let ready = problem.is_none().then(|| plan(draft, &choice)).flatten();
    let submit = ready.map(parts::plan);
    let (name, variant) = if draft.access == Access::Edit {
        ("Start with edit access", ButtonVariant::Warning)
    } else {
        ("Start", ButtonVariant::Contrast)
    };
    let project = draft.start.project.as_deref();
    let editor = parts::editor(
        app,
        k,
        Editor {
            place: Place::New,
            draft,
            label: "Message",
            placeholder: "Describe what you want done",
            rows: (4, 12),
            project,
            submit: submit.clone(),
            controls: vec![],
            actions: vec![parts::primary(k, draft, name, variant, submit)],
        },
    );
    let mut body = col()
        .w_full()
        .max_w(720.0)
        .gap(16.0)
        .children(parts::problems(app, k, &Place::New, draft));
    let mut top = col().key("new-message").w_full().gap(6.0).child(editor);
    let words = problem.filter(|words| !words.is_empty());
    let hint = words.unwrap_or_else(|| "Return starts, Shift-Return adds a line".into());
    top = top.child(
        text(hint)
            .font(k.ty.small)
            .color(k.c.text_muted)
            .px(4.0)
            .w_full()
            .wrap()
            .key("composer-note")
            .role("status"),
    );
    if accounts::known(app) == Some(false) {
        top = top.child(ui::button(
            k,
            "composer-reload",
            "Load agents again",
            ButtonVariant::Neutral,
            true,
            |app, _| app.refresh(&Hint::Everything),
        ));
    }
    body = body.child(top).child(setup(app, k, layer, draft, &choice));
    if project.is_some() {
        body = body.child(access(app, k, layer, draft, &choice));
    }
    col()
        .key("new-conversation")
        .w_full()
        .h_full()
        .items_center()
        .child(
            row()
                .w_full()
                .justify_center()
                .padding(24.0)
                .child(body.grow(1.0).shrink().min_w(0.0)),
        )
        .scroll(rune::ScrollSpec::default())
        .scroll_margin(ui::ROOM)
}

/// Two fields side by side, or stacked when there's no room.
fn pair(key: &str, left: El, right: Option<El>) -> El {
    let cell = |key: &str, field: El| field.key(key).grow(1.0).shrink().min_w(200.0);
    row()
        .key(key)
        .w_full()
        .gap(12.0)
        .flex_wrap()
        .items_start()
        .child(cell("left", left))
        .children(right.map(|right| cell("right", right)))
}

fn setup(app: &App, k: &Kit, layer: &mut Vec<El>, draft: &Draft, choice: &Choice) -> El {
    let menus = &app.features.composer.menus;
    let enabled = draft.sending.is_none();
    let start = &draft.start;

    let mut projects = vec![SelectOption::new(NOBODY, "No project")];
    projects.extend(app.shared.projects.iter().map(|project| {
        let detail = match project.path.as_deref().map(ui::visible) {
            Some(path) if project.trusted => path,
            Some(path) => format!("{path} · Not trusted"),
            None => "No folder on this device".into(),
        };
        SelectOption::new(&project.project_id, ui::visible(&project.name)).detail(detail)
    }));
    let project = Pick {
        key: "new-project",
        label: "Project",
        placeholder: "Choose a project",
        options: projects,
        current: Some(start.project.as_deref().unwrap_or(NOBODY)),
        enabled,
        inline: false,
    };
    let project = parts::pick(
        k,
        layer,
        project,
        &menus.project,
        |app| &mut app.features.composer.menus.project,
        |app, id| choose_project(&mut app.features.composer.drafts.new, id),
    );

    let devices = &app.features.composer.devices;
    let host = (!devices.is_empty() || choice.host != Host::Here).then(|| {
        let mut options = vec![SelectOption::new(HERE, "This device")];
        options.extend(devices.iter().map(|device| {
            SelectOption::new(&device.device_id, parts::device_name(&device.device_id))
                .detail(device.address.clone())
        }));
        if let Host::Missing(id) = choice.host {
            // Show the choice as it stands, so changing it is deliberate.
            options.push(
                SelectOption::new(id, parts::device_name(id))
                    .detail("Not available")
                    .disabled(true),
            );
        }
        let host = Pick {
            key: "new-host",
            label: "Runs on",
            placeholder: "Choose a device",
            options,
            current: Some(choice.host.id().unwrap_or(HERE)),
            enabled,
            inline: false,
        };
        let menu = parts::pick(
            k,
            layer,
            host,
            &menus.host,
            |app| &mut app.features.composer.menus.host,
            |app, id| choose_host(&mut app.features.composer.drafts.new, id),
        );
        ui::field(k, "Runs on", menu)
    });

    let options = agents(app).into_iter().map(|(name, available, _)| {
        let option = SelectOption::new(&name, parts::agent_name(&name));
        // Another device has its own agents.
        if available || choice.host != Host::Here {
            option
        } else {
            option.detail("Not set up").disabled(true)
        }
    });
    let agent = Pick {
        key: "new-agent",
        label: "Agent",
        placeholder: if options.len() == 0 {
            "No agents yet"
        } else {
            "Choose an agent"
        },
        options: options.collect(),
        current: choice.agent.as_deref(),
        enabled,
        inline: false,
    };
    let agent = parts::pick(
        k,
        layer,
        agent,
        &menus.agent,
        |app| &mut app.features.composer.menus.agent,
        |app, id| app.features.composer.drafts.new.start.agent = Some(id.to_owned()),
    );
    // With only the test agent, say how to get a real one.
    let bare = choice.host == Host::Here
        && !app.shared.agents.is_empty()
        && app
            .shared
            .agents
            .iter()
            .all(|agent| !agent.available || agent.agent == "fake");
    let setup = bare.then(|| {
        ui::note(
            k,
            &format!(
                "To use Codex, Claude Code or another agent, it has to be set up first. {}",
                connection::how_to_add(app, Missing::AnyAgent)
            ),
        )
        .key("agent-setup")
    });

    let accounts: Vec<_> = app
        .shared
        .accounts
        .iter()
        .filter(|account| Some(&account.agent) == choice.agent.as_ref())
        .map(|account| {
            SelectOption::new(&account.account_id, ui::visible(&account.name))
                .detail(billing(account))
        })
        .collect();
    let account = (choice.needs_account || !accounts.is_empty()).then(|| {
        let account = Pick {
            key: "new-account",
            label: "Account",
            placeholder: if accounts.is_empty() {
                "No accounts yet"
            } else {
                "Choose an account"
            },
            enabled: enabled && !accounts.is_empty(),
            options: accounts,
            current: choice.account.map(|account| account.account_id.as_str()),
            inline: false,
        };
        let menu = parts::pick(
            k,
            layer,
            account,
            &menus.account,
            |app| &mut app.features.composer.menus.account,
            |app, id| app.features.composer.drafts.new.start.account = Some(id.to_owned()),
        );
        let field = ui::Field::new("Account", menu);
        match choice.account.filter(|account| parts::billed(account)) {
            Some(_) => field.hint("Uses an API key, which is billed separately."),
            None => field,
        }
        .build(k)
    });

    let fallback = default_model(app, choice.agent.as_deref()).unwrap_or("Default");
    let typed = TextInput::new(&start.model)
        .height(28.0)
        .label("Model")
        .placeholder(fallback)
        .read_only(!enabled)
        .on_edit(|app: &mut App| &mut app.features.composer.drafts.new.start.model)
        .on_change(|app: &mut App, _: &mut Tx| drafts::touch(app))
        .build(k)
        .key("new-model")
        .w_full();
    let known = models(app, choice.agent.as_deref(), choice.account);
    let model = if known.is_empty() {
        let (agent, id) = (
            choice.agent.clone().unwrap_or_default(),
            choice.account.map(|account| account.account_id.clone()),
        );
        let state = &app.features.accounts;
        let busy = state.inspecting(&agent, id.as_deref());
        let failed = state.inspection_failure(&agent, id.as_deref()).is_some();
        let empty = state.inspection(&agent, id.as_deref()).is_some();
        let words = match (failed, empty) {
            _ if busy => None,
            (true, _) => Some("The agent didn’t answer. You can still type a model."),
            (_, true) => Some("The agent didn’t list any. You can still type a model."),
            _ => None,
        };
        let ready = !busy && enabled && !agent.is_empty() && app.allows(AGENT_INSPECT, None);
        col()
            .w_full()
            .gap(6.0)
            .child(typed)
            .child(row().key("new-check-models-row").child(ui::button(
                k,
                "new-check-models",
                if busy { "Checking…" } else { "Check models" },
                ButtonVariant::Ghost,
                ready,
                move |app, _| accounts::inspect(app, &agent, id.as_deref(), false),
            )))
            .children(words.map(|words| ui::note(k, words).role("status")))
    } else {
        // The list doesn't make other models wrong, so typing stays possible.
        let mut options = vec![SelectOption::new("", fallback)];
        options.extend(known.iter().map(|model| {
            let option = SelectOption::new(&model.id, ui::visible(&model.id));
            match model.default {
                Some(true) => option.detail("Agent’s default"),
                _ => option,
            }
        }));
        let pick = Pick {
            key: "new-models",
            label: "Listed models",
            placeholder: "Not listed",
            options,
            current: Some(start.model.text.trim()),
            enabled,
            inline: false,
        };
        let menu = parts::pick(
            k,
            layer,
            pick,
            &menus.model,
            |app| &mut app.features.composer.menus.model,
            |app, id| {
                app.features
                    .composer
                    .drafts
                    .new
                    .start
                    .model
                    .replace_text(id)
            },
        );
        col().w_full().gap(6.0).child(menu).child(typed)
    };
    let levels = efforts(choice.agent.as_deref(), known, choice.model.as_deref());
    let effort = (!levels.is_empty()).then(|| {
        let mut options = vec![SelectOption::new("", "Default")];
        options.extend(
            levels
                .iter()
                .map(|level| SelectOption::new(level.as_str(), effort_name(*level))),
        );
        let effort = Pick {
            key: "new-effort",
            label: "Effort",
            placeholder: "Default",
            options,
            current: Some(choice.effort.map_or("", ReasoningEffort::as_str)),
            enabled,
            inline: false,
        };
        let menu = parts::pick(
            k,
            layer,
            effort,
            &menus.effort,
            |app| &mut app.features.composer.menus.effort,
            move |app, id| {
                app.features.composer.drafts.new.start.effort =
                    levels.iter().find(|level| level.as_str() == id).copied();
            },
        );
        ui::field(k, "Effort", menu)
    });

    let mut fields = [
        Some(ui::field(k, "Agent", agent)),
        account,
        Some(ui::field(k, "Model", model)),
        effort,
    ]
    .into_iter()
    .flatten();
    let mut rest = vec![];
    while let Some(left) = fields.next() {
        rest.push(pair(
            &format!("new-pair-{}", rest.len()),
            left,
            fields.next(),
        ));
    }
    col()
        .key("new-setup")
        .w_full()
        .gap(14.0)
        .child(pair("new-where", ui::field(k, "Project", project), host))
        .children(rest)
        .children(setup)
}

fn billing(account: &Account) -> String {
    use lil_rune_core::protocol::AccountAuth;
    match account.auth {
        AccountAuth::Subscription => "Subscription",
        AccountAuth::ApiKey => "API key, billed separately",
        AccountAuth::None => "No sign-in",
    }
    .into()
}

fn access(app: &App, k: &Kit, layer: &mut Vec<El>, draft: &Draft, choice: &Choice) -> El {
    let enabled = draft.sending.is_none();
    let mut group = RadioGroup::new()
        .key("new-access")
        .label("Access")
        .hide_label()
        .surface(RadioSurface::Layer1)
        .gap(10.0)
        .disabled(!enabled);
    for level in [Access::None, Access::Read, Access::Edit] {
        group = group.item(
            RadioItem::new(parts::access_name(level), draft.access == level)
                .key(format!("new-access-{}", parts::access_id(level)))
                .description(parts::access_detail(level))
                .on_select(move |app: &mut App| {
                    set(app, |draft| {
                        draft.access = level;
                        if level == Access::None {
                            draft.start.worktree = false;
                        }
                    });
                }),
        );
    }
    let mut body = col()
        .key("new-access-area")
        .w_full()
        .gap(14.0)
        .child(ui::field(k, "Access", group.build(k)));
    if draft.access == Access::None {
        return body;
    }
    if draft.access == Access::Edit {
        body = body.child(
            Callout::warning()
                .wrap_anywhere()
                .says(
                    "The agent can change files and run commands",
                    format!(
                        "{} Each edit and command waits for your approval.",
                        place(app, draft, choice)
                    ),
                )
                .wrap_anywhere()
                .build(k)
                .key("new-access-warning")
                .role("status"),
        );
    } else {
        body = body.child(ui::note(k, &place(app, draft, choice)).key("new-place"));
    }
    body.child(location(app, k, layer, draft))
}

/// Exactly who gets access to what.
fn place(app: &App, draft: &Draft, choice: &Choice) -> String {
    let project = draft
        .start
        .project
        .as_deref()
        .and_then(|id| app.project(id));
    let name = project.map_or_else(|| "the project".into(), |p| ui::visible(&p.name));
    let who = choice
        .account
        .map_or_else(
            || choice.agent.as_deref().map(parts::agent_name),
            |account| Some(ui::visible(&account.name)),
        )
        .unwrap_or_else(|| "The agent".into());
    match (
        choice.host.id(),
        project.and_then(|p| p.path.as_deref().map(ui::visible)),
    ) {
        (Some(host), _) if draft.start.worktree => format!(
            "{who} works in a new worktree of {name} on {}. That device decides whether it’s trusted.",
            parts::device_name(host)
        ),
        (Some(host), _) => format!(
            "{who} works in {name}’s folder on {}. That device decides whether it’s trusted.",
            parts::device_name(host)
        ),
        (None, Some(path)) if draft.start.worktree => {
            format!("{who} works in a new worktree of {path}.")
        }
        (None, Some(path)) => format!("{who} works in {path}."),
        (None, None) => format!("{name} has no folder on this device."),
    }
}

fn location(app: &App, k: &Kit, layer: &mut Vec<El>, draft: &Draft) -> El {
    let start = &draft.start;
    let enabled = draft.sending.is_none();
    let menu = Pick {
        key: "new-location",
        label: "Location",
        placeholder: "Location",
        options: vec![
            SelectOption::new("local", "Project folder").detail("Uses the files as they are"),
            SelectOption::new("worktree", "New worktree")
                .detail("Works on a separate copy from a commit"),
        ],
        current: Some(if start.worktree { "worktree" } else { "local" }),
        enabled,
        inline: false,
    };
    let menu = parts::pick(
        k,
        layer,
        menu,
        &app.features.composer.menus.location,
        |app| &mut app.features.composer.menus.location,
        |app, id| app.features.composer.drafts.new.start.worktree = id == "worktree",
    );
    let base = start.worktree.then(|| {
        let input = TextInput::new(&start.base)
            .height(28.0)
            .label("Start from")
            .placeholder("HEAD")
            .read_only(!enabled)
            .on_edit(|app: &mut App| -> &mut TextEdit {
                &mut app.features.composer.drafts.new.start.base
            })
            .on_change(|app: &mut App, _: &mut Tx| drafts::touch(app))
            .build(k)
            .key("new-base")
            .w_full();
        ui::field(k, "Start from", input)
    });
    pair("new-location-row", ui::field(k, "Location", menu), base)
}
