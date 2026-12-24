//! Review a local MCP program, approve chosen tools and revoke them.

use super::{blocked, call, no_access, part, problem, text, unread, visible};
use crate::ui::{Off as _, Says as _};
use crate::{App, app::Confirm, ui};
use lil_rune_core::{
    Failure, Gate, Recovery, fresh_id,
    model::{Kept, Open},
    protocol::{
        McpAccess, McpCatalog, McpDiscover, McpList, McpRegister, McpRevoke, McpTool, ProjectView,
        methods::{MCP_DISCOVER, MCP_LIST, MCP_REGISTER, MCP_REVOKE},
    },
};
use rune::{El, FileDialogOptions, TextEdit, col, row, text as words};
use rune_kit::{
    Badge, Button, ButtonVariant, Callout, Checkbox, Collapsible, ControlSize, Kit, RadioGroup,
    RadioItem, TextInput,
};
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeSet;

/// A registration as the server lists it. It never includes the program's
/// path or digest.
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Connection {
    pub server_id: String,
    pub name: String,
    pub access: Open<McpAccess>,
    pub tools: Vec<Kept<McpTool>>,
}

#[derive(Deserialize)]
struct Connections {
    servers: Vec<Connection>,
}

/// What discovery found, frozen with exactly what it inspected.
struct Found {
    executable: String,
    access: McpAccess,
    catalog: McpCatalog,
}

/// The form for a new connection.
struct Review {
    executable: TextEdit,
    access: McpAccess,
    name: TextEdit,
    gate: Gate,
    found: Option<Found>,
    picked: BTreeSet<String>,
    saving: bool,
    failure: Option<Failure>,
}

impl Default for Review {
    fn default() -> Self {
        Self {
            executable: TextEdit::default(),
            access: McpAccess::Isolated,
            name: TextEdit::default(),
            gate: Gate::default(),
            found: None,
            picked: BTreeSet::new(),
            saving: false,
            failure: None,
        }
    }
}

#[derive(Default)]
pub struct State {
    gate: Gate,
    list: Option<Vec<Connection>>,
    failure: Option<Failure>,
    adding: bool,
    review: Review,
    /// Tool schemas opened during review, by tool name.
    details: BTreeSet<String>,
    revoking: bool,
    revoke_failure: Option<Failure>,
}

impl State {
    /// Inspecting a program isn't listed with the unconfirmed actions, so only
    /// its page says that the program may have run.
    pub fn settled(&mut self, method: &str) {
        crate::features::clear(&mut self.revoke_failure);
        // Otherwise it can be about a program that may have been run.
        if method == MCP_REGISTER.name() {
            crate::features::clear(&mut self.review.failure);
        }
    }

    pub fn reset(&mut self) {
        // Late replies carry an older ticket and are dropped.
        self.gate.reset();
        self.review.gate.reset();
        let (gate, review) = (self.gate.clone(), self.review.gate.clone());
        *self = Self::default();
        self.gate = gate;
        self.review.gate = review;
    }

    /// The connection ended. Keep what was typed for a new connection.
    pub fn forget(&mut self) {
        let adding = self.adding;
        let executable = std::mem::take(&mut self.review.executable);
        let (access, name) = (self.review.access, std::mem::take(&mut self.review.name));
        self.reset();
        self.adding = adding;
        self.review.executable = executable;
        self.review.access = access;
        self.review.name = name;
    }

    /// Start the review over but keep what was typed.
    fn discard_review(&mut self) {
        self.review.gate.reset();
        self.review.found = None;
        self.review.failure = None;
        self.review.picked.clear();
        self.details.clear();
    }

    pub fn tool(&self, server: &str, tool: &str) -> Option<(&Connection, &McpTool)> {
        let connection = self.list.iter().flatten().find(|c| c.server_id == server)?;
        let tool = connection
            .tools
            .iter()
            .filter_map(Kept::known)
            .find(|t| t.name == tool)?;
        Some((connection, tool))
    }
}

fn state(app: &mut App) -> &mut State {
    &mut app.features.tools.mcp
}

fn is_current(app: &App, project: &str) -> bool {
    app.features.tools.project.as_deref() == Some(project)
}

pub fn load(app: &mut App) {
    let Some(project) = app.features.tools.project.clone() else {
        return;
    };
    if blocked(app, MCP_LIST, &project).is_some() {
        return;
    }
    let Some(ticket) = state(app).gate.begin() else {
        return;
    };
    let input = McpList {
        project_id: project,
    };
    // No project here: only the owner also sees registrations left from
    // another folder, which still need revoking.
    app.load(MCP_LIST, input, None, move |app, result| {
        let state = state(app);
        let Some(again) = state.gate.finish(ticket) else {
            return;
        };
        match result {
            Ok(Connections { servers }) => {
                state.list = Some(servers);
                state.failure = None;
            }
            Err(failure) => {
                if failure.recovery() == Recovery::Access {
                    state.list = None;
                }
                state.failure = Some(failure);
            }
        }
        if again && visible(app) {
            load(app);
        }
    });
}

// Discovery

fn reach(access: McpAccess) -> &'static str {
    match access {
        McpAccess::Isolated => "It can read only the input it’s given.",
        McpAccess::ProjectRead => {
            "It can read the whole project, including ignored files, and could return any of it."
        }
    }
}

pub fn access_name(access: &Open<McpAccess>) -> String {
    match access {
        Open::Known(McpAccess::Isolated) => "Input only".into(),
        Open::Known(McpAccess::ProjectRead) => "Reads the project".into(),
        Open::Unknown(name) => format!("Unknown access ({})", text::line(name, 40)),
    }
}

fn ask_discover(app: &mut App) {
    let Some(project) = app.features.tools.project.clone() else {
        return;
    };
    let review = &mut state(app).review;
    let path = review.executable.text.trim().to_owned();
    if !path.starts_with('/') {
        review.failure = Some(Failure::Invalid(
            "Enter the program’s full path, starting with /.".into(),
        ));
        return;
    }
    review.failure = None;
    let access = review.access;
    app.ask(Confirm {
        title: "Run this program?".into(),
        body: format!(
            "{}\n\nReading its tools runs it now, in a sandbox without network access and with \
             no arguments or settings. {} Continue only if you checked where it came from.",
            text::reveal(&path),
            reach(access)
        ),
        action: "Run and inspect".into(),
        danger: false,
        run: Box::new(move |app| {
            if is_current(app, &project) {
                discover(app, project, path, access);
            }
        }),
    });
}

/// Runs the program once. Discovery leaves no receipt and is never repeated
/// without another press.
fn discover(app: &mut App, project: String, executable: String, access: McpAccess) {
    let state = state(app);
    state.discard_review();
    let Some(ticket) = state.review.gate.begin() else {
        return;
    };
    let input = McpDiscover {
        project_id: project.clone(),
        executable: executable.clone(),
        access,
    };
    app.read(MCP_DISCOVER, input, Some(&project), move |app, result| {
        let review = &mut self::state(app).review;
        if review.gate.finish(ticket).is_none() {
            return;
        }
        match result {
            Ok(catalog) => {
                if review.name.text.is_empty() {
                    review.name = TextEdit::new(suggest(&executable));
                }
                review.found = Some(Found {
                    executable,
                    access,
                    catalog,
                });
                app.follow = Some(("mcp-name".into(), &["mcp-review"]));
            }
            Err(failure) => review.failure = Some(failure),
        }
    });
}

/// A registration name from a file name.
fn suggest(path: &str) -> String {
    let file = path.rsplit('/').next().unwrap_or_default();
    let stem = file.split('.').find(|part| !part.is_empty());
    stem.unwrap_or_default()
        .chars()
        .map(|c| if symbol(c) { c } else { '-' })
        .take(64)
        .collect()
}

fn symbol(c: char) -> bool {
    c.is_ascii_alphanumeric() || "._-".contains(c)
}

fn name_problem(state: &State) -> Option<&'static str> {
    let name = &state.review.name.text;
    if name.is_empty() {
        Some("Enter a name.")
    } else if name.len() > 128 || !name.chars().all(symbol) {
        Some("Use up to 128 letters, numbers, dots, dashes and underscores.")
    } else if state.list.iter().flatten().any(|c| c.name == *name) {
        Some("That name is taken. Revoke the old connection first, or choose another name.")
    } else {
        None
    }
}

fn register(app: &mut App) {
    let Some(project) = app.features.tools.project.clone() else {
        return;
    };
    let state = state(app);
    if state.review.saving || name_problem(state).is_some() {
        return;
    }
    let review = &mut state.review;
    let Some(found) = &review.found else { return };
    // The exact descriptors that were on screen, and nothing else.
    let tools: Vec<McpTool> = found
        .catalog
        .tools
        .iter()
        .filter(|tool| review.picked.contains(&tool.name))
        .cloned()
        .collect();
    if tools.is_empty() {
        return;
    }
    let name = review.name.text.clone();
    let input = McpRegister {
        request_id: fresh_id(),
        project_id: project.clone(),
        name: name.clone(),
        executable: found.executable.clone(),
        access: found.access,
        program_digest: found.catalog.program_digest.clone(),
        tools,
    };
    review.saving = true;
    review.failure = None;
    let label = format!("Approve “{name}”");
    let action = label.clone();
    app.send(
        MCP_REGISTER,
        input,
        Some(&project.clone()),
        label,
        move |app, result| {
            if !is_current(app, &project) {
                if let Err(failure) = result {
                    app.missed(&action, &failure);
                }
                return;
            }
            let state = self::state(app);
            state.review.saving = false;
            match result {
                Ok(_) => {
                    state.adding = false;
                    state.discard_review();
                    state.review = Review {
                        gate: state.review.gate.clone(),
                        ..Review::default()
                    };
                    app.follow = Some(("mcp-add".into(), &["mcp-findings"]));
                    app.notify(format!("Approved “{name}”"));
                }
                // Keep the whole review. The list shows whether it worked.
                Err(failure) => state.review.failure = Some(failure),
            }
            load(app);
        },
    );
}

// Revocation

fn ask_revoke(app: &mut App, server: String, name: &str, tool: Option<String>) {
    let what = tool.as_deref().unwrap_or(name).to_owned();
    app.ask(Confirm {
        title: format!("Revoke “{}”?", text::reveal(&what)),
        body: if tool.is_some() {
            format!(
                "Nothing can run this tool from “{}” until you review the program again. \
                 If it’s running now, it stops, but it keeps any input it already got.",
                text::reveal(name)
            )
        } else {
            "This removes the connection and all its tools for every client. Anything running \
             now stops, but keeps any input it already got."
                .into()
        },
        action: "Revoke".into(),
        danger: true,
        run: Box::new(move |app| {
            app.focus = Some("mcp-add".into());
            revoke(app, server, tool, what);
        }),
    });
}

fn revoke(app: &mut App, server: String, tool: Option<String>, what: String) {
    let Some(project) = app.features.tools.project.clone() else {
        return;
    };
    let state = state(app);
    if std::mem::replace(&mut state.revoking, true) {
        return;
    }
    state.revoke_failure = None;
    let input = McpRevoke {
        request_id: fresh_id(),
        project_id: project.clone(),
        server_id: server,
        tool,
    };
    let label = format!("Revoke “{what}”");
    let action = label.clone();
    app.send(
        MCP_REVOKE,
        input,
        Some(&project.clone()),
        label,
        move |app, result| {
            if !is_current(app, &project) {
                if let Err(failure) = result {
                    app.missed(&action, &failure);
                }
                return;
            }
            let state = self::state(app);
            state.revoking = false;
            match result {
                Ok(_) => app.notify(format!("Revoked “{what}”")),
                Err(failure) => state.revoke_failure = Some(failure),
            }
            load(app);
        },
    );
}

// Views

pub fn view(app: &App, project: &ProjectView, k: &Kit, layer: &mut Vec<El>) -> El {
    let state = &app.features.tools.mcp;
    let body = part(
        k,
        "mcp",
        "MCP connections",
        "Each one is a local program. Only the tools you approve can run.",
    );
    if let Some(failure) = blocked(app, MCP_LIST, &project.project_id) {
        return body.child(no_access(k, &failure, "mcp"));
    }
    let usable = project.trusted && project.path.is_some();
    let owner = blocked(app, MCP_REGISTER, &project.project_id).is_none();
    let mut body = body
        .children(
            state
                .failure
                .as_ref()
                .map(|f| unread(k, "mcp-problem", "connections", f)),
        )
        .children(
            state
                .revoke_failure
                .as_ref()
                .map(|f| problem(k, f).key("mcp-revoke-problem")),
        );
    match &state.list {
        None if state.failure.is_none() => {
            body = body.child(ui::loading(k, "Loading connections").key("mcp-loading"))
        }
        None => {}
        Some(list) if list.is_empty() => {
            body = body.child(ui::note(k, "No connections in this project.").key("mcp-none"));
        }
        Some(list) => {
            for item in list {
                body = body.child(connection(app, item, usable, k, layer));
            }
        }
    }
    if !owner {
        return body.child(ui::note(k, "Only the owner can add or revoke connections."));
    }
    if state.adding {
        return body.child(review(app, project, k));
    }
    body.child(row().key("mcp-add-row").child(ui::button(
        k,
        "mcp-add",
        "Add connection",
        ButtonVariant::Neutral,
        usable && blocked(app, MCP_DISCOVER, &project.project_id).is_none(),
        |app, tx| {
            self::state(app).adding = true;
            let ring = false;
            ui::land(tx, "mcp-program", ring);
        },
    )))
}

fn connection(app: &App, item: &Connection, usable: bool, k: &Kit, layer: &mut Vec<El>) -> El {
    let project = app.features.tools.project.as_deref();
    let can_revoke = app.allows(MCP_REVOKE, project) && !app.features.tools.mcp.revoking;
    let id = &item.server_id;
    let mut head = row()
        .w_full()
        .items_center()
        .gap(10.0)
        .child(
            words(text::line(&item.name, 128))
                .font(k.ty.body_medium)
                .color(k.c.text_base)
                .truncate()
                .shrink()
                .min_w(0.0),
        )
        .child(Badge::new(access_name(&item.access)).build(k))
        .child(col().grow(1.0));
    if app.allows(MCP_REVOKE, project) {
        let (server, name) = (id.clone(), item.name.clone());
        head = head.child(revoke_button(
            k,
            format!("mcp-revoke-{id}"),
            format!("Revoke {}", text::line(&item.name, 60)),
            can_revoke,
            move |app| ask_revoke(app, server.clone(), &name, None),
        ));
    }
    let mut card = ui::card(k)
        .key(format!("mcp-{id}"))
        .role("group")
        .label(text::line(&item.name, 128))
        .child(head);
    if item.tools.is_empty() {
        card = card.child(ui::note(
            k,
            "No approved tools left. Revoke this connection, or review the program again.",
        ));
    }
    for (index, tool) in item.tools.iter().enumerate() {
        card = card.child(
            rune_kit::Divider::horizontal()
                .build(k)
                .key(format!("rule-{index}")),
        );
        let Some(tool) = tool.known() else {
            card = card.child(ui::note(
                k,
                "This build can’t read one of the approved tools, so it can’t run it.",
            ));
            continue;
        };
        let mut actions = row().gap(8.0).items_center();
        actions = actions.child(call::toggle(app, item, tool, usable, k));
        if app.allows(MCP_REVOKE, project) {
            let (server, name, which) = (id.clone(), item.name.clone(), tool.name.clone());
            actions = actions.child(revoke_button(
                k,
                format!("mcp-revoke-{id}-{index}"),
                format!("Revoke tool {}", tool.name),
                can_revoke,
                move |app| ask_revoke(app, server.clone(), &name, Some(which.clone())),
            ));
        }
        let mut about = col().grow(1.0).shrink().min_w(0.0).gap(2.0).child(
            words(tool.name.clone())
                .font(k.ty.mono)
                .color(k.c.text_base)
                .wrap_anywhere(),
        );
        if let Some(says) = &tool.description {
            about = about.child(
                words(text::line(says, 400))
                    .font(k.ty.ui)
                    .color(k.c.text_muted)
                    .w_full()
                    .max_lines(2),
            );
        }
        card = card.child(
            row()
                .key(format!("tool-{index}"))
                .w_full()
                .items_start()
                .gap(12.0)
                .child(about)
                .child(actions.key("actions")),
        );
        card = card.children(call::panel(app, item, tool, usable, k, layer));
    }
    card
}

fn revoke_button(
    k: &Kit,
    key: String,
    label: String,
    enabled: bool,
    press: impl Fn(&mut App) + 'static,
) -> El {
    Button::new("Revoke")
        .off(k, ButtonVariant::GhostMuted, !enabled)
        .control_size(ControlSize::Regular)
        .on_press(press)
        .build(k)
        .key(key)
        .label(label)
}

/// The two steps of adding a connection: run it, then choose from what it
/// reported.
fn review(app: &App, project: &ProjectView, k: &Kit) -> El {
    let state = &app.features.tools.mcp;
    let review = &state.review;
    let busy = review.gate.busy();
    let card = ui::card(k)
        .key("mcp-review")
        .role("group")
        .label("Add connection");
    let cancel = ui::button(
        k,
        "mcp-cancel",
        "Cancel",
        ButtonVariant::Ghost,
        !review.saving,
        |app, _| {
            let state = self::state(app);
            state.discard_review();
            state.adding = false;
            app.focus = Some("mcp-add".into());
        },
    );
    let failure = review
        .failure
        .as_ref()
        .map(|f| discovery_problem(k, f).key("mcp-review-problem"));
    if let Some(found) = &review.found {
        return findings(state, found, card, k)
            .children(failure)
            .child(decision(state, cancel, k));
    }
    let path = TextInput::new(&review.executable)
        .label("Program")
        .placeholder("/opt/tools/outline")
        .width(None)
        .read_only(busy)
        .on_edit(|app: &mut App| &mut self::state(app).review.executable)
        .on_submit(|app: &mut App, _| {
            if !self::state(app).review.gate.busy() {
                ask_discover(app);
            }
        })
        .build(k)
        .key("mcp-program");
    let path = ui::explained(path, review.failure.as_ref());
    let choose = ui::button(
        k,
        "mcp-choose",
        "Choose…",
        ButtonVariant::Neutral,
        !busy,
        |_, tx| {
            let options = FileDialogOptions {
                title: "Choose an MCP program".into(),
                ..FileDialogOptions::default()
            };
            tx.open_file(options, |app: &mut App, answer, _| match answer {
                Ok(Some(path)) => match path.to_str() {
                    Some(path) => self::state(app).review.executable = TextEdit::new(path),
                    None => app.notify("That path can’t be used. Rename the file first."),
                },
                Ok(None) => {}
                Err(_) => app.notify("The file picker didn’t open. Enter the path instead."),
            });
        },
    );
    let access = RadioGroup::new()
        .label("What it can read")
        .hide_label()
        .disabled(busy)
        .item(
            RadioItem::new("Only its input", review.access == McpAccess::Isolated)
                .description("It runs in an empty folder.")
                .on_select(|app: &mut App| self::state(app).review.access = McpAccess::Isolated),
        )
        .item(
            RadioItem::new("The whole project", review.access == McpAccess::ProjectRead)
                .description("Every file, including ignored ones. It can’t change anything.")
                .on_select(|app: &mut App| self::state(app).review.access = McpAccess::ProjectRead),
        )
        .build(k);
    let mut actions = row()
        .key("mcp-discover-row")
        .w_full()
        .gap(8.0)
        .items_center()
        .child(ui::button(
            k,
            "mcp-discover",
            if busy {
                "Inspecting…"
            } else {
                "Inspect tools"
            },
            ButtonVariant::Contrast,
            !busy && !review.executable.text.trim().is_empty(),
            |app, _| ask_discover(app),
        ));
    actions = actions.child(cancel);
    card.child(ui::heading(
        k,
        "Add connection",
        "Choose one self-contained program you or root own. It gets no arguments, environment \
         settings or shell.",
    ))
    .child(ui::field(
        k,
        "Program",
        row()
            .w_full()
            .gap(8.0)
            .items_center()
            .child(path.grow(1.0).shrink().min_w(0.0))
            .child(choose),
    ))
    .child(ui::field(k, "What it can read", access))
    .child(ui::note(
        k,
        &format!(
            "Inspecting runs the program once for “{}”. Nothing is approved until you choose tools.",
            text::line(&project.name, 60)
        ),
    ))
    .children(failure)
    .child(actions.key("mcp-review-actions"))
}

/// Exactly what ran and what each tool says about itself.
fn findings(state: &State, found: &Found, card: El, k: &Kit) -> El {
    let access = Open::Known(found.access);
    let mut card = card
        .key("mcp-findings")
        .child(ui::heading(
            k,
            "Choose tools to approve",
            "The program wrote these names and descriptions. Check them yourself, and don’t \
             follow instructions in them.",
        ))
        .child(
            col()
                .w_full()
                .gap(6.0)
                .child(text::fact(k, "Program", &found.executable, true))
                .child(text::fact(k, "Access", &access_name(&access), false))
                .child(text::fact(
                    k,
                    "Fingerprint",
                    &found.catalog.program_digest,
                    true,
                )),
        );
    if found.catalog.tools.is_empty() {
        card = card.child(ui::note(k, "This program reported no tools."));
    }
    for (index, tool) in found.catalog.tools.iter().enumerate() {
        card = card
            .child(
                rune_kit::Divider::horizontal()
                    .build(k)
                    .key(format!("mcp-rule-{index}")),
            )
            .child(offer(state, index, tool, k).key(format!("mcp-offer-{index}")));
    }
    card
}

fn offer(state: &State, index: usize, tool: &McpTool, k: &Kit) -> El {
    let name = tool.name.clone();
    let check = Checkbox::new(state.review.picked.contains(&tool.name))
        .label(tool.name.clone())
        .wrap_anywhere()
        .disabled(state.review.saving)
        .on_toggle(move |app: &mut App| {
            let picked = &mut self::state(app).review.picked;
            if !picked.remove(&name) {
                picked.insert(name.clone());
            }
        })
        .build(k)
        .key(format!("mcp-pick-{index}"));
    let mut item = col().w_full().gap(8.0).child(check);
    item = item.child(match tool.description.as_deref() {
        Some(says) if says.len() > 600 => text::block(
            k,
            &format!("mcp-says-{index}"),
            &format!("What {} says it does", tool.name),
            says,
        ),
        Some(says) if !says.trim().is_empty() => text::said(k, says),
        _ => ui::note(k, "It gives no description."),
    });
    if let Some(claims) = claims(tool) {
        item = item.child(text::said(k, &claims));
    }
    let name = tool.name.clone();
    let mut more = Collapsible::new("Input and details", state.details.contains(&tool.name))
        .key(format!("mcp-details-{index}"))
        .a11y_label(format!("Input and details for {}", tool.name))
        .ghost()
        .arrow_always()
        .on_toggle(move |app: &mut App| {
            let details = &mut self::state(app).details;
            if !details.remove(&name) {
                details.insert(name.clone());
            }
        });
    if state.details.contains(&tool.name) {
        let mut body = col().w_full().gap(8.0).child(text::block(
            k,
            &format!("mcp-schema-{index}"),
            &format!("Input schema for {}", tool.name),
            &text::pretty(&Value::Object(
                tool.input_schema.clone().into_iter().collect(),
            )),
        ));
        if let Some(notes) = &tool.annotations {
            body = body.child(text::block(
                k,
                &format!("mcp-notes-{index}"),
                &format!("Annotations for {}", tool.name),
                &text::pretty(&Value::Object(notes.clone().into_iter().collect())),
            ));
        }
        more = more.child(body.child(text::fact(k, "Fingerprint", &tool.version, true)));
    }
    item.child(more.build(k))
}

/// Annotations are claims, so they're worded as claims.
pub fn claims(tool: &McpTool) -> Option<String> {
    let notes = tool.annotations.as_ref()?;
    let says = |key: &str| notes.get(key).and_then(Value::as_bool);
    let mut words = vec![];
    match says("readOnlyHint") {
        Some(true) => words.push("only reads"),
        Some(false) => words.push("can change things"),
        None => {}
    }
    if says("destructiveHint") == Some(true) {
        words.push("can delete or overwrite");
    }
    if says("openWorldHint") == Some(true) {
        words.push("reaches outside services");
    }
    (!words.is_empty()).then(|| format!("It claims that it {}.", words.join(", ")))
}

fn decision(state: &State, cancel: El, k: &Kit) -> El {
    let review = &state.review;
    let count = review.picked.len();
    let trouble = name_problem(state);
    let name = TextInput::new(&review.name)
        .label("Connection name")
        .width(None)
        .invalid(trouble.is_some())
        .read_only(review.saving)
        .on_edit(|app: &mut App| &mut self::state(app).review.name)
        .build(k)
        .key("mcp-name");
    let mut field = ui::field(k, "Connection name", name).key("mcp-name-field");
    if let Some(trouble) = trouble {
        field = field.child(ui::note(k, trouble).key("mcp-name-trouble"));
    }
    let label = match (review.saving, count) {
        (true, _) => "Approving…".to_owned(),
        (_, 0) => "Approve tools".to_owned(),
        (_, 1) => "Approve 1 tool".to_owned(),
        (_, count) => format!("Approve {count} tools"),
    };
    col()
        .key("mcp-decision")
        .w_full()
        .gap(12.0)
        .child(rune_kit::Divider::horizontal().build(k))
        .child(field)
        .child(ui::note(
            k,
            "Every client with this project’s “mcp” permission can run the tools you approve.",
        ))
        .child(
            row()
                .key("mcp-approve-row")
                .w_full()
                .gap(8.0)
                .flex_wrap()
                .items_center()
                .child(ui::button(
                    k,
                    "mcp-approve",
                    &label,
                    ButtonVariant::Contrast,
                    count > 0 && !review.saving && trouble.is_none(),
                    |app, _| register(app),
                ))
                .child(ui::button(
                    k,
                    "mcp-back",
                    "Start over",
                    ButtonVariant::Ghost,
                    !review.saving,
                    |app, tx| {
                        self::state(app).discard_review();
                        let ring = tx.by_keys();
                        ui::land(tx, "mcp-program", ring);
                    },
                ))
                .child(cancel),
        )
}

fn discovery_problem(k: &Kit, failure: &Failure) -> El {
    let (title, words) = match failure.code() {
        Some("mcp_failed") => (
            "Couldn’t read this program’s tools",
            "It didn’t start, or it isn’t an MCP server that talks over standard input and output.",
        ),
        Some("mcp_timeout") => (
            "The program took too long",
            "It has 10 seconds to list its tools. It was stopped.",
        ),
        Some("mcp_changed") => (
            "Something changed during the review",
            "Inspect the program again. Nothing was approved.",
        ),
        _ => return problem(k, failure),
    };
    Callout::danger()
        .wrap_anywhere()
        .says(title, words)
        .build(k)
        .role("alert")
}
