//! Run one approved tool. A call isn't a recorded change: the server keeps no
//! receipt, so a lost reply can't be looked up or safely repeated. Each run
//! follows one confirmed press.

use super::{
    blocked,
    mcp::{self, Connection},
    problem,
    schema::{self, Errors, Kind, Node, Values, join},
    text, visible,
};
use crate::choices::Choices;
use crate::ui::Says as _;
use crate::{App, app::Confirm, ui};
use lil_rune_core::{
    Failure,
    model::Open,
    protocol::{
        McpAccess, McpCall, McpTool,
        methods::{MCP_CALL, MCP_REVOKE},
    },
};
use rune::{El, TextEdit, Tx, col, row, text as words};
use rune_kit::{
    ButtonVariant, Callout, Checkbox, Kit, SegmentedControl, SelectAppearance, SelectOption,
    TextArea, TextAreaMetrics, TextInput,
};
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;

/// What a tool returned, including parts this build doesn't recognize.
#[derive(Clone, Deserialize)]
pub struct Reply {
    #[serde(default)]
    text: Vec<Value>,
    #[serde(default, rename = "structuredContent")]
    structured: Option<Value>,
    /// `None` when the server didn't say, which isn't success.
    #[serde(default, rename = "isError")]
    is_error: Option<bool>,
    #[serde(flatten)]
    more: BTreeMap<String, Value>,
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Target {
    project: String,
    server: String,
    tool: String,
    /// Fingerprint, so a draft never moves to a different tool.
    version: String,
}

/// The arguments being written for one tool.
struct Draft {
    target: Target,
    node: Node,
    values: Values,
    /// Arguments as JSON instead of the form.
    raw: Option<TextEdit>,
    errors: Errors,
}

impl Draft {
    /// The connection ended. Say so when it took something typed.
    fn forget(&mut self) {
        let typed = |draft: &Self| {
            let fields = draft.values.text.values();
            let raw = draft.raw.as_ref().map(|raw| raw.text.clone());
            (fields.filter(|edit| !edit.text.is_empty()).count(), raw)
        };
        let before = typed(self);
        self.wipe();
        if typed(self) != before {
            let words = "The connection ended, so secrets were cleared. Enter them again.";
            self.errors = Errors::from([(String::new(), words.into())]);
        }
    }

    /// Secrets are used once and never kept for another run.
    fn wipe(&mut self) {
        if self.values.clear_secrets(&self.node)
            && let Some(raw) = &mut self.raw
        {
            raw.replace_text("{}");
        }
    }
}

struct Run {
    id: u64,
    target: Target,
    outcome: Option<Result<Reply, Failure>>,
}

#[derive(Default)]
pub struct State {
    draft: Option<Draft>,
    run: Option<Run>,
    runs: u64,
    /// The open choice menu, by path.
    menu: Option<String>,
}

impl State {
    #[cfg(test)]
    pub(super) fn run_mut(&mut self) -> &mut Option<Result<Reply, Failure>> {
        &mut self.run.as_mut().unwrap().outcome
    }

    /// Another project was picked. A running tool keeps running, so its
    /// result still has somewhere to go.
    pub fn leave(&mut self) {
        self.draft = None;
        self.menu = None;
    }

    /// The connection ended. Secrets and results go, and a tool that was
    /// running may have finished or not.
    pub fn forget(&mut self) {
        self.menu = None;
        if let Some(draft) = &mut self.draft {
            draft.forget();
        }
        self.run = self.run.take().and_then(|run| {
            let failure = match run.outcome {
                None => Failure::Unconfirmed,
                Some(Err(failure)) => failure,
                Some(Ok(_)) => return None,
            };
            Some(Run {
                outcome: Some(Err(failure)),
                ..run
            })
        });
    }

    pub fn running_tool(&self) -> Option<&str> {
        let run = self.run.as_ref().filter(|run| run.outcome.is_none())?;
        Some(&run.target.tool)
    }

    fn running(&self) -> bool {
        self.run.as_ref().is_some_and(|run| run.outcome.is_none())
    }

    fn run_of(&self, target: &Target) -> Option<&Run> {
        self.run.as_ref().filter(|run| run.target == *target)
    }

    pub(super) fn values(&mut self) -> Option<&mut Values> {
        self.draft.as_mut().map(|draft| &mut draft.values)
    }
}

fn state(app: &mut App) -> &mut State {
    &mut app.features.tools.call
}

fn target(app: &App, item: &Connection, tool: &McpTool) -> Option<Target> {
    Some(Target {
        project: app.features.tools.project.clone()?,
        server: item.server_id.clone(),
        tool: tool.name.clone(),
        version: tool.version.clone(),
    })
}

/// Ask for the project's access again, because the person said to go on. The
/// tool isn't run again.
fn resume(app: &mut App) {
    if let Some(project) = app.features.tools.project.clone() {
        app.renew_project(&project);
    }
    state(app).run = None;
    super::load(app);
}

/// Whether a failed call certainly never reached the program.
fn never_ran(failure: &Failure) -> bool {
    match failure {
        Failure::Offline
        | Failure::NotPermitted(_)
        | Failure::Missing(_)
        | Failure::Invalid(_)
        | Failure::Unsupported(_)
        | Failure::Service(_) => true,
        Failure::Unconfirmed | Failure::Unreadable | Failure::Superseded => false,
        // The server checks permission and trust again after the tool runs,
        // so those codes say nothing about whether it ran.
        Failure::Rejected { status, code, .. } => {
            matches!(status, 400 | 413) || matches!(code.as_str(), "busy" | "method_not_found")
        }
    }
}

fn open(app: &mut App, target: Target, node: Node) {
    let state = state(app);
    state.menu = None;
    if state
        .draft
        .as_ref()
        .is_some_and(|draft| draft.target == target)
    {
        state.draft = None;
        return;
    }
    let raw = matches!(node.kind, Kind::Json { .. }).then(|| TextEdit::new("{}"));
    state.draft = Some(Draft {
        target,
        node,
        values: Values::default(),
        raw,
        errors: Errors::new(),
    });
}

fn arguments(draft: &Draft) -> Result<BTreeMap<String, Value>, Errors> {
    match &draft.raw {
        Some(raw) => schema::read_json(&draft.node, &raw.text),
        None => schema::read(&draft.node, &draft.values),
    }
}

fn ask(app: &mut App) {
    let state = state(app);
    if state.running() {
        return;
    }
    let Some(draft) = &mut state.draft else {
        return;
    };
    let arguments = match arguments(draft) {
        Ok(arguments) => arguments,
        Err(errors) => {
            draft.errors = errors;
            return;
        }
    };
    draft.errors.clear();
    let target = draft.target.clone();
    let unsure = state
        .run_of(&target)
        .is_some_and(|run| matches!(&run.outcome, Some(Err(failure)) if !never_ran(failure)));
    let Some((connection, _)) = app.features.tools.mcp.tool(&target.server, &target.tool) else {
        return;
    };
    let reads = match connection.access {
        Open::Known(McpAccess::Isolated) => "It can read only this input.",
        Open::Known(McpAccess::ProjectRead) => {
            "It can read this input and the whole project, including ignored files."
        }
        Open::Unknown(_) => "This build doesn’t know what else it can read.",
    };
    let mut body = format!(
        "“{}” gets the input you entered and runs once, in a sandbox without network access. {reads}",
        text::reveal(&connection.name)
    );
    if unsure {
        body = format!(
            "The last run wasn’t confirmed and may already have finished. This runs it again. {body}"
        );
    }
    app.ask(Confirm {
        title: format!("Run “{}”?", text::reveal(&target.tool)),
        body,
        action: if unsure { "Run again" } else { "Run tool" }.into(),
        danger: false,
        run: Box::new(move |app| run(app, target, arguments)),
    });
}

fn run(app: &mut App, target: Target, arguments: BTreeMap<String, Value>) {
    let state = state(app);
    if state.running() {
        return;
    }
    state.runs += 1;
    let id = state.runs;
    state.run = Some(Run {
        id,
        target: target.clone(),
        outcome: None,
    });
    if let Some(draft) = &mut state.draft
        && draft.target == target
    {
        draft.wipe();
    }
    let input = McpCall {
        project_id: target.project.clone(),
        server_id: target.server.clone(),
        tool: target.tool.clone(),
        arguments,
    };
    let project = target.project.clone();
    app.load(
        MCP_CALL,
        input,
        Some(&project),
        move |app, outcome: Result<Reply, Failure>| {
            let state = self::state(app);
            let Some(run) = state.run.as_mut().filter(|run| run.id == id) else {
                return;
            };
            let failed = outcome.is_err();
            let worked = matches!(&outcome, Ok(reply) if reply.is_error == Some(false));
            let became = match &outcome {
                Ok(reply) => match reply.is_error {
                    Some(false) => "finished",
                    Some(true) => "reported a problem",
                    None => "answered without saying whether it worked",
                },
                Err(failure) if failure.uncertain() => "may or may not have run",
                Err(_) => "didn’t finish",
            };
            run.outcome = Some(outcome);
            let seen = state.draft.as_ref().is_some_and(|d| d.target == target);
            if !(seen && visible(app)) {
                app.notify(format!(
                    "“{}” {became}. Open it in Settings › Tools to see more.",
                    text::line(&target.tool, 60)
                ));
            } else if worked {
                // A result that isn't a problem has no alert of its own.
                app.say
                    .push(format!("{} finished", text::line(&target.tool, 60)));
            }
            // The approval may have been changed or withdrawn meanwhile.
            if failed && visible(app) {
                mcp::load(app);
            }
        },
    );
}

fn use_json(app: &mut App, on: bool) {
    let Some(draft) = &mut state(app).draft else {
        return;
    };
    // Start from the form when it's complete.
    let words = match schema::read(&draft.node, &draft.values) {
        Ok(map) => text::pretty(&Value::Object(map.into_iter().collect())),
        Err(_) => "{}".into(),
    };
    if on {
        draft.errors.clear();
        draft.raw = Some(TextEdit::new(words));
        return;
    }
    let edited = draft.raw.as_ref().is_some_and(|raw| raw.text != words);
    if !edited {
        return use_form(app);
    }
    app.ask(Confirm {
        title: "Discard this JSON?".into(),
        body: "The form shows what you entered in it before. It doesn’t take over your JSON."
            .into(),
        action: "Discard JSON".into(),
        danger: true,
        run: Box::new(use_form),
    });
}

fn use_form(app: &mut App) {
    if let Some(draft) = &mut state(app).draft {
        draft.errors.clear();
        draft.raw = None;
    }
}

// Views

pub fn toggle(app: &App, item: &Connection, tool: &McpTool, usable: bool, k: &Kit) -> El {
    let state = &app.features.tools.call;
    let Some(target) = target(app, item, tool) else {
        return col();
    };
    let shown = state.draft.as_ref().is_some_and(|d| d.target == target);
    let busy = state
        .run_of(&target)
        .is_some_and(|run| run.outcome.is_none());
    let allowed = blocked(app, MCP_CALL, &target.project).is_none();
    let label = match (shown, busy) {
        (true, _) => "Close",
        (_, true) => "Running…",
        _ => "Use",
    };
    let key = format!("mcp-use-{}-{}", target.server, target.tool);
    let name = format!("{} {}", if shown { "Close" } else { "Use" }, target.tool);
    let input = tool.input_schema.clone();
    ui::button(
        k,
        &key,
        label,
        ButtonVariant::Neutral,
        shown || (usable && allowed),
        move |app, _| {
            let node = schema::plan(&input);
            open(app, target.clone(), node);
        },
    )
    .label(name)
}

/// The form and the latest result, under the tool they belong to.
pub fn panel(
    app: &App,
    item: &Connection,
    tool: &McpTool,
    usable: bool,
    k: &Kit,
    layer: &mut Vec<El>,
) -> Option<El> {
    let state = &app.features.tools.call;
    let target = target(app, item, tool)?;
    let draft = state.draft.as_ref().filter(|d| d.target == target)?;
    let running = state.running();
    let mut panel = col()
        .key(format!("mcp-call-{}-{}", target.server, target.tool))
        .w_full()
        .gap(16.0)
        .role("group")
        .label(format!("Input for {}", tool.name));
    if let Some(claims) = mcp::claims(tool) {
        panel = panel.child(text::said(k, &claims).key("mcp-claims"));
    }
    if let Some(raw) = &draft.raw {
        panel = panel.child(json_editor(draft, raw, running, k).key("mcp-json-editor"));
    } else {
        let form = Form {
            draft,
            menu: state.menu.as_deref(),
            off: running,
            k,
        };
        let Kind::Group(fields) = &draft.node.kind else {
            return Some(panel);
        };
        if fields.is_empty() {
            panel = panel.child(ui::note(k, "This tool describes no input.").key("mcp-no-input"));
        }
        for field in fields {
            panel = panel.child(form.field(field, "", "", "", layer));
        }
        if let Some(message) = draft.errors.get("") {
            panel = panel.child(mistake(k, message).key("mistake"));
        }
        if !draft.errors.is_empty() {
            panel =
                panel.child(mistake(k, "Check the marked input, then run it.").key("mcp-check"));
        }
    }
    let mut actions = row()
        .key("mcp-run-row")
        .w_full()
        .gap(8.0)
        .items_center()
        .child(ui::button(
            k,
            "mcp-run",
            if running { "Running…" } else { "Run…" },
            ButtonVariant::Contrast,
            usable && !running,
            |app, _| ask(app),
        ));
    // JSON would show a secret as it's typed.
    if !matches!(draft.node.kind, Kind::Json { .. }) && !draft.node.has_secret() {
        let json = draft.raw.is_some();
        actions = actions.child(ui::button(
            k,
            "mcp-json",
            if json { "Use the form" } else { "Edit as JSON" },
            ButtonVariant::Ghost,
            !running,
            move |app, _| use_json(app, !json),
        ));
    }
    panel = panel.child(actions.key("mcp-actions"));
    match state.run_of(&target).map(|run| &run.outcome) {
        Some(None) => {
            let mut hint = "Tools are stopped after 10 seconds.".to_owned();
            if app.allows(MCP_REVOKE, Some(&target.project)) {
                hint.push_str(" Revoking this tool stops it now.");
            }
            panel = panel
                .child(ui::loading(k, &format!("Running {}", tool.name)).key("mcp-running"))
                .child(ui::note(k, &hint).key("hint"));
        }
        Some(Some(Ok(reply))) => panel = panel.child(result(k, reply).key("mcp-result")),
        Some(Some(Err(failure))) => {
            panel = panel.child(unanswered(k, failure).key("mcp-unanswered"))
        }
        None if running => {
            panel = panel.child(ui::note(
                k,
                "Another tool is running. Wait for it to finish.",
            ));
        }
        None => {}
    }
    Some(panel)
}

fn mistake(k: &Kit, message: &str) -> El {
    words(message.to_owned())
        .font(k.ty.ui)
        .color(k.c.danger.fg)
        .w_full()
        .wrap_anywhere()
        .role("alert")
}

fn json_editor(draft: &Draft, raw: &TextEdit, off: bool, k: &Kit) -> El {
    let editor = TextArea::new(raw)
        .label("Input as JSON")
        .width(None)
        .auto_grow(4, 14)
        .return_inserts_newline(true)
        .indent_with_tab(false)
        .invalid(!draft.errors.is_empty())
        .read_only(off)
        .on_edit_opt(|app: &mut App| state(app).draft.as_mut()?.raw.as_mut())
        .on_change(|app: &mut App, _: &mut Tx| {
            if let Some(draft) = &mut state(app).draft {
                draft.errors.clear();
            }
        })
        .build(&code(k));
    let editor = ui::area(editor, "mcp-raw");
    let schema = text::pretty(&draft.node.schema);
    let mut view = col()
        .w_full()
        .gap(10.0)
        .child(ui::field(k, "Input as JSON", editor));
    if draft.node.has_secret() {
        view = view.child(
            ui::note(
                k,
                "This tool asks for a secret, and what you type here can be read on screen. \
                 It’s cleared after each run.",
            )
            .key("mcp-secret"),
        );
    }
    for (at, message) in draft.errors.iter().take(8) {
        view = view.child(mistake(k, &located(at, message)).key(text::key("mcp-wrong", at)));
    }
    view.child(
        ui::field(
            k,
            "What the tool accepts",
            text::block(k, "mcp-accepts", "What the tool accepts", &schema),
        )
        .key("mcp-accepts-field"),
    )
}

/// The same kit with text areas in the code font.
fn code(k: &Kit) -> Kit {
    let mut code = k.clone();
    code.metrics.text_area = Some(TextAreaMetrics {
        style: k.ty.mono,
        ..TextAreaMetrics::kit(k)
    });
    code
}

fn located(at: &str, message: &str) -> String {
    if at.is_empty() {
        message.to_owned()
    } else {
        format!("{}: {message}", text::line(at, 80))
    }
}

/// Where a field's text lives, made on its first edit.
fn entered(path: &str) -> impl for<'a> Fn(&'a mut App) -> Option<&'a mut TextEdit> + 'static {
    let path = path.to_owned();
    move |app| Some(state(app).values()?.text.entry(path.clone()).or_default())
}

/// An edit answers the message about that field.
fn corrected(at: &str) -> impl Fn(&mut App, &mut Tx) + 'static {
    let at = at.to_owned();
    move |app, _| fixed(app, &at)
}

fn fixed(app: &mut App, at: &str) {
    if let Some(draft) = &mut state(app).draft {
        let inside = join(at, "");
        (draft.errors).retain(|spot, _| spot != at && !spot.starts_with(&inside));
    }
}

/// One tool's form. `path` finds what was entered, `at` finds its error and
/// `said` is the spoken name, which includes the names around it.
struct Form<'a> {
    draft: &'a Draft,
    menu: Option<&'a str>,
    off: bool,
    k: &'a Kit,
}

impl Form<'_> {
    fn field(
        &self,
        field: &schema::Field,
        path: &str,
        at: &str,
        said: &str,
        layer: &mut Vec<El>,
    ) -> El {
        let k = self.k;
        let (path, at) = (join(path, &field.name), join(at, &field.name));
        let name = text::line(&field.name, 80);
        let said = format!("{said} {name}").trim().to_owned();
        let mut title = row().w_full().gap(8.0).items_center().child(
            words(name)
                .font(k.ty.ui_medium)
                .color(k.c.text_base)
                .truncate()
                .shrink()
                .min_w(0.0),
        );
        if !field.required {
            title = title.child(words("Optional").font(k.ty.small).color(k.c.text_muted));
        }
        let mut view = col()
            .key(text::key("mcp-field", &path))
            .w_full()
            .gap(6.0)
            .child(title);
        if let Some(says) = field.node.description() {
            view = view.child(text::said(k, &text::line(says, 600)).key("says"));
        }
        let hint = field.node.hint();
        let mistaken = self.mistaken(&field.node, &at);
        let mistaken = mistaken.as_ref();
        let input = self.input(&field.node, field.required, &path, &at, &said, layer);
        view = view.child(input.append_control_description(mistaken.unwrap_or(&hint)));
        if !hint.is_empty() {
            view = view.child(ui::note(k, &hint).key("hint"));
        }
        if let Some(message) = mistaken {
            view = view.child(mistake(k, message).key("mistake"));
        }
        view
    }

    /// What's wrong with an input. One for JSON answers for all that's in it.
    fn mistaken(&self, node: &Node, at: &str) -> Option<String> {
        let errors = &self.draft.errors;
        if let Some(message) = errors.get(at) {
            return Some(message.clone());
        }
        if !matches!(node.kind, Kind::Json { .. }) {
            return None;
        }
        let inside = join(at, "");
        let mut all = errors.iter();
        let (spot, message) = all.find(|(spot, _)| spot.starts_with(&inside))?;
        let spot = &spot[inside.len()..];
        // “name” is required says where it is already.
        if message.contains(&format!("“{spot}”")) {
            return Some(message.clone());
        }
        Some(located(spot, message))
    }

    fn input(
        &self,
        node: &Node,
        required: bool,
        path: &str,
        at: &str,
        said: &str,
        layer: &mut Vec<El>,
    ) -> El {
        let (k, off) = (self.k, self.off);
        let values = &self.draft.values;
        let wrong = self.mistaken(node, at).is_some();
        let key = text::key("mcp-in", path);
        let blank = TextEdit::default();
        let edit = values.text.get(path).unwrap_or(&blank);
        match &node.kind {
            Kind::Text { secret: false } => ui::area(
                TextArea::new(edit)
                    .label(said.to_owned())
                    .width(None)
                    .auto_grow(1, 8)
                    .return_inserts_newline(true)
                    .indent_with_tab(false)
                    .invalid(wrong)
                    .read_only(off)
                    .on_edit_opt(entered(path))
                    .on_change(corrected(at))
                    .build(k),
                key,
            ),
            Kind::Text { secret: true } | Kind::Number { secret: true, .. } => TextInput::new(edit)
                .label(said.to_owned())
                .placeholder("Cleared after each run")
                .width(None)
                .secure()
                .invalid(wrong)
                .read_only(off)
                .on_edit_opt(entered(path))
                .on_change(corrected(at))
                .build(k)
                .key(key),
            Kind::Number { .. } => TextInput::new(edit)
                .label(said.to_owned())
                .width(None)
                .invalid(wrong)
                .read_only(off)
                .on_edit_opt(entered(path))
                .on_change(corrected(at))
                .build(k)
                .key(key),
            Kind::Json { secret: true } => TextInput::new(edit)
                .label(format!("{said} as JSON"))
                .placeholder("JSON, cleared after each run")
                .width(None)
                .secure()
                .invalid(wrong)
                .read_only(off)
                .on_edit_opt(entered(path))
                .on_change(corrected(at))
                .build(k)
                .key(key),
            Kind::Json { secret: false } => ui::area(
                TextArea::new(edit)
                    .label(format!("{said} as JSON"))
                    .placeholder("JSON")
                    .width(None)
                    .auto_grow(2, 10)
                    .return_inserts_newline(true)
                    .indent_with_tab(false)
                    .invalid(wrong)
                    .read_only(off)
                    .on_edit_opt(entered(path))
                    .on_change(corrected(at))
                    .build(&code(k)),
                key,
            ),
            Kind::Flag => self.flag(required, path, at, said, key),
            Kind::Choice(options) => self.choice(options, required, path, at, said, layer),
            Kind::List(item) => self.list(item, path, at, said, layer),
            Kind::Group(fields) => self.group(fields, required, path, at, said, layer),
        }
    }

    fn flag(&self, required: bool, path: &str, at: &str, said: &str, key: String) -> El {
        let names: &[&str] = if required {
            &["Yes", "No"]
        } else {
            &["Yes", "No", "Not set"]
        };
        let picked = self.draft.values.pick.get(path).copied();
        let (owned, spot) = (path.to_owned(), at.to_owned());
        let control = SegmentedControl::new(names, picked.or((!required).then_some(2)))
            .label(said.to_owned())
            .fit()
            .aria_disabled(self.off)
            .on_pick(move |app: &mut App, index: usize, _| {
                fixed(app, &spot);
                if let Some(values) = state(app).values() {
                    if index < 2 {
                        values.pick.insert(owned.clone(), index);
                    } else {
                        values.pick.remove(&owned);
                    }
                }
            })
            .build(self.k)
            .key(key);
        row().child(control)
    }

    fn choice(
        &self,
        options: &[Value],
        required: bool,
        path: &str,
        at: &str,
        said: &str,
        layer: &mut Vec<El>,
    ) -> El {
        let name = |value: &Value| match value {
            Value::String(words) if !words.is_empty() => text::line(words, 400),
            other => text::line(&other.to_string(), 400),
        };
        let mut items = vec![];
        if !required {
            items.push(SelectOption::new("unset", "Not set"));
        }
        for (index, value) in options.iter().enumerate() {
            items.push(SelectOption::new(index.to_string(), name(value)));
        }
        let picked = self.draft.values.pick.get(path).map(ToString::to_string);
        let current = picked.as_deref().or((!required).then_some("unset"));
        // The button has room for one line of it.
        let long = (self.draft.values.pick.get(path))
            .and_then(|index| options.get(*index))
            .map(name)
            .filter(|words| words.chars().count() > 30);
        let (toggled, chosen, spot) = (path.to_owned(), path.to_owned(), at.to_owned());
        let menu = Choices::options(text::key("mcp-in", path), items)
            .label(said.to_owned())
            .placeholder("Choose one")
            .appearance(SelectAppearance::Field)
            .fill()
            .invalid(self.draft.errors.contains_key(at))
            .disabled(self.off)
            .current(current)
            .open(self.menu == Some(path))
            .on_toggle(move |app: &mut App| {
                let menu = &mut state(app).menu;
                *menu = (menu.as_ref() != Some(&toggled)).then(|| toggled.clone());
            })
            .on_close(|app: &mut App| state(app).menu = None)
            .on_choose(move |app: &mut App, id: &str, _| {
                fixed(app, &spot);
                let state = state(app);
                state.menu = None;
                if let Some(values) = state.values() {
                    match id.parse() {
                        Ok(index) => values.pick.insert(chosen.clone(), index),
                        Err(_) => values.pick.remove(&chosen),
                    };
                }
            })
            .build(self.k, layer);
        col()
            .w_full()
            .gap(4.0)
            .child(menu)
            .children(long.map(|words| ui::note(self.k, &words)))
    }

    fn list(&self, item: &Node, path: &str, at: &str, said: &str, layer: &mut Vec<El>) -> El {
        let k = self.k;
        let ids = self
            .draft
            .values
            .items
            .get(path)
            .map_or(&[][..], Vec::as_slice);
        let mut view = col().w_full().gap(8.0);
        for (index, id) in ids.iter().enumerate() {
            let (inner, spot) = (join(path, &id.to_string()), join(at, &index.to_string()));
            let name = format!("{said} {}", index + 1);
            let (list, id) = (path.to_owned(), *id);
            let remove = ui::button(
                k,
                &text::key("mcp-remove", &inner),
                "Remove",
                ButtonVariant::GhostMuted,
                !self.off,
                move |app, _| {
                    if let Some(values) = state(app).values() {
                        values.remove(&list, id);
                    }
                    app.focus = Some(text::key("mcp-add", &list));
                },
            )
            .label(format!("Remove {name}"));
            let mistaken = self.mistaken(item, &spot);
            let input = self.input(item, true, &inner, &spot, &name, layer);
            let input = input.append_control_description(mistaken.as_deref().unwrap_or(""));
            let mut entry = col().w_full().gap(4.0).child(
                row()
                    .w_full()
                    .gap(8.0)
                    .items_center()
                    .child(col().grow(1.0).shrink().min_w(0.0).child(input))
                    .child(remove),
            );
            if let Some(message) = &mistaken {
                entry = entry.child(mistake(k, message).key("mistake"));
            }
            view = view.child(entry.key(text::key("mcp-item", &inner)));
        }
        let list = path.to_owned();
        view.child(
            row().key("add").child(
                ui::button(
                    k,
                    &text::key("mcp-add", path),
                    "Add item",
                    ButtonVariant::Neutral,
                    !self.off && !self.draft.values.full(path),
                    move |app, _| {
                        if let Some(values) = state(app).values() {
                            values.add(&list);
                        }
                    },
                )
                .label(format!("Add item to {said}")),
            ),
        )
    }

    fn group(
        &self,
        fields: &[schema::Field],
        required: bool,
        path: &str,
        at: &str,
        said: &str,
        layer: &mut Vec<El>,
    ) -> El {
        let k = self.k;
        let included = required || self.draft.values.included.contains(path);
        let mut view = col().w_full().gap(10.0);
        if !required {
            let owned = path.to_owned();
            view = view.child(
                Checkbox::new(included)
                    .label(format!("Include {said}"))
                    .disabled(self.off)
                    .on_toggle(move |app: &mut App| {
                        if let Some(values) = state(app).values()
                            && !values.included.remove(&owned)
                        {
                            values.included.insert(owned.clone());
                        }
                    })
                    .build(k)
                    .key(text::key("mcp-include", path)),
            );
        }
        if included {
            let mut inner = col().w_full().gap(12.0).padding(12.0).radius(k.radius.sm);
            inner = inner.border(1.0, k.c.border_weak);
            for field in fields {
                inner = inner.child(self.field(field, path, at, said, layer));
            }
            if fields.is_empty() {
                inner = inner.child(ui::note(k, "Nothing to fill in."));
            }
            view = view.child(inner);
        }
        view
    }
}

/// Everything the tool sent back, as plain text.
fn result(k: &Kit, reply: &Reply) -> El {
    let mut view = col()
        .key("mcp-result")
        .w_full()
        .gap(10.0)
        .role("group")
        .label("Result");
    view = view.child(match reply.is_error {
        Some(false) => ui::heading(
            k,
            "Result",
            "The tool wrote this. Check it before using it.",
        ),
        Some(true) => Callout::danger()
            .wrap_anywhere()
            .says(
                "The tool reported an error",
                "It ran, and it may have done part of its work. Its own words are below.",
            )
            .build(k)
            .role("alert"),
        None => Callout::warning()
            .wrap_anywhere()
            .says(
                "The result is unclear",
                "The server didn’t say whether the tool worked.",
            )
            .build(k)
            .role("status"),
    });
    for (index, part) in reply.text.iter().enumerate() {
        let key = format!("mcp-part-{index}");
        view = view.child(match part {
            Value::String(says) if says.trim().is_empty() => ui::note(k, "Empty text."),
            Value::String(says) => text::block(k, &key, &format!("Text {}", index + 1), says),
            other => unfamiliar(k, &key, other),
        });
    }
    if let Some(data) = reply.structured.as_ref().filter(|data| !data.is_null()) {
        view = view.child(ui::field(
            k,
            "Structured data",
            text::block(k, "mcp-structured", "Structured data", &text::pretty(data)),
        ));
    }
    for (name, value) in &reply.more {
        let title = format!("Unrecognized: {}", text::line(name, 60));
        let block = text::block(k, &format!("mcp-more-{name}"), &title, &text::pretty(value));
        view = view.child(ui::field(k, &title, block));
    }
    if reply.text.is_empty() && reply.structured.is_none() && reply.more.is_empty() {
        view = view.child(ui::note(k, "It returned nothing."));
    }
    view
}

/// A part that isn't text. Images are described, never decoded: this server
/// only passes text on, so anything else is unexpected.
fn unfamiliar(k: &Kit, key: &str, part: &Value) -> El {
    let get = |name: &str| part.get(name).and_then(Value::as_str);
    if get("type") == Some("image") {
        let kind = get("mimeType").map_or("unknown type".into(), |kind| text::line(kind, 60));
        let size = get("data").map_or(0, |data| data.len() / 4 * 3 / 1024);
        return ui::note(
            k,
            &format!("An image ({kind}, about {size} KB). This build doesn’t show tool images."),
        );
    }
    let title = "Content this build doesn’t recognize";
    ui::field(k, title, text::block(k, key, title, &text::pretty(part)))
}

/// A call without a usable reply. Says plainly whether it may have run.
fn unanswered(k: &Kit, failure: &Failure) -> El {
    let maybe = "Check for its effects before running it again. It won’t be repeated for you.";
    let (title, body) = match failure.code() {
        Some("mcp_changed") => (
            "This tool changed",
            "The program or its description isn’t what was approved. Revoke this connection, \
             then review the program again."
                .to_owned(),
        ),
        Some("mcp_timeout") => (
            "Stopped after 10 seconds",
            "The tool didn’t finish in time. It may have done part of its work. Check before \
             running it again."
                .to_owned(),
        ),
        Some("mcp_failed") => (
            "No usable reply",
            "The program stopped or sent something Lil Code doesn’t support. It may have done \
             part of its work. Check before running it again."
                .to_owned(),
        ),
        Some("forbidden") => (
            "This tool isn’t approved anymore",
            "Its approval was withdrawn or the project’s folder changed. If it was already \
             running, it was stopped but may have done part of its work."
                .to_owned(),
        ),
        Some("unauthorized") => (
            "This app’s access to the project ended",
            format!("Its folder or trust may have changed. Check that, then continue. {maybe}"),
        ),
        _ if never_ran(failure) => return problem(k, failure),
        _ => ("Not confirmed", format!("{failure} {maybe}")),
    };
    Callout::warning()
        .wrap_anywhere()
        .says(title, body)
        .children(failure.revoked().then(|| {
            row().key("mcp-continue-row").child(ui::button(
                k,
                "mcp-continue",
                "Continue",
                ButtonVariant::Neutral,
                true,
                |app, _| {
                    app.pass("mcp-continue", "mcp-run");
                    resume(app);
                },
            ))
        }))
        .build(k)
        .key("mcp-unanswered")
        .role("alert")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rejected(status: u16, code: &str) -> Failure {
        Failure::Rejected {
            status,
            code: code.into(),
            message: "m".into(),
        }
    }

    #[test]
    fn only_a_certain_refusal_counts_as_not_run() {
        for (status, code) in [
            (400, "invalid_params"),
            (413, "request_too_large"),
            (409, "busy"),
        ] {
            assert!(never_ran(&rejected(status, code)), "{code}");
        }
        for (status, code) in [
            (409, "mcp_timeout"),
            (409, "mcp_failed"),
            (409, "mcp_changed"),
            (409, "untrusted"),
            (403, "forbidden"),
            (401, "unauthorized"),
            (500, "internal"),
            (409, "added_later"),
        ] {
            assert!(!never_ran(&rejected(status, code)), "{code}");
        }
        assert!(never_ran(&Failure::Offline));
        assert!(!never_ran(&Failure::Unconfirmed) && !never_ran(&Failure::Unreadable));
    }

    #[test]
    fn a_reply_keeps_what_it_doesnt_know() {
        let reply: Reply = lil_rune_core::model::read(&json!({
            "text": ["hi", {"type":"image","mimeType":"image/png","data":"AAAA"}],
            "structuredContent": null, "addedLater": 1
        }))
        .unwrap();
        assert!(reply.text.len() == 2 && reply.is_error.is_none());
        assert_eq!(reply.more["addedLater"], 1);
    }
}
