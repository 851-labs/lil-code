//! The editor, files and choices that a new conversation and a reply share.

use super::{
    drafts::{self, Draft, Place},
    files::{File, Media, Progress},
    send,
};
use crate::{
    App,
    features::connection::{self, Missing},
    ui,
};
use lil_rune_core::{
    Failure,
    protocol::{
        Access, Account, AccountAuth,
        methods::{ATTACHMENT_UPLOAD, DEVICE_LIST},
    },
};
use rune::{ClipboardContent, El, FileDialogOptions, Icon, Tx, col, icon, row, text};
use rune_kit::{
    Button, ButtonVariant, Callout, ControlSize, IconButton, IconButtonVariant, Kit, Select,
    SelectAppearance, SelectOption, SelectState, Spinner, TextArea, glyphs,
};
use std::rc::Rc;

pub static PENCIL: Icon = Icon {
    name: "composer-pencil",
    view: 16.0,
    body: r#"<path d="M3 13L3.6 10.4L10.7 3.3L12.7 5.3L5.6 12.4L3 13Z" stroke="currentColor" stroke-linejoin="round"/><path d="M9.3 4.7L11.3 6.7" stroke="currentColor"/>"#,
};

static CLIP: Icon = Icon {
    name: "composer-clip",
    view: 16.0,
    body: r#"<path d="M11.5 5.5V10.75C11.5 12.8 9.9 14 8 14C6.1 14 4.5 12.8 4.5 10.75V4.75C4.5 3.3 5.5 2.25 7 2.25C8.5 2.25 9.5 3.3 9.5 4.75V10.5C9.5 11.4 8.9 12 8 12C7.1 12 6.5 11.4 6.5 10.5V5.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

/// The same paperclip, struck out.
pub static UNCLIP: Icon = Icon {
    name: "composer-unclip",
    view: 16.0,
    body: r#"<path d="M11.5 5.5V10.75C11.5 12.8 9.9 14 8 14C6.1 14 4.5 12.8 4.5 10.75V4.75C4.5 3.3 5.5 2.25 7 2.25C8.5 2.25 9.5 3.3 9.5 4.75V10.5C9.5 11.4 8.9 12 8 12C7.1 12 6.5 11.4 6.5 10.5V5.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/><path d="M2.5 2.5l11 11" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/>"#,
};

/// A press that sends the draft, as drawn.
pub type Press = Rc<dyn Fn(&mut App)>;

/// Whether this connection holds the owner's authority. Method grants say so,
/// and nothing else is assumed from it.
pub fn owner(app: &App) -> bool {
    app.allows(DEVICE_LIST, None)
}

pub fn agent_name(agent: &str) -> String {
    match agent {
        "fake" => "Test agent",
        "codex" => "Codex",
        "claude" => "Claude Code",
        "opencode" => "OpenCode",
        "gemini" => "Gemini",
        "antigravity" => "Antigravity",
        other => other,
    }
    .into()
}

pub fn access_name(access: Access) -> &'static str {
    match access {
        Access::None => "No project access",
        Access::Read => "Read only",
        Access::Edit => "Edit and run",
    }
}

pub fn access_detail(access: Access) -> &'static str {
    match access {
        Access::None => "The agent can’t see project files or run commands.",
        Access::Read => "The agent can list, search and read project files. No edits or commands.",
        Access::Edit => {
            "The agent can also edit files and run commands. It asks you before each one."
        }
    }
}

pub fn access_id(access: Access) -> &'static str {
    match access {
        Access::None => "none",
        Access::Read => "read",
        Access::Edit => "edit",
    }
}

pub fn access_from(id: &str) -> Access {
    match id {
        "read" => Access::Read,
        "edit" => Access::Edit,
        _ => Access::None,
    }
}

/// A device by the start of its ID. Devices have no names.
pub fn device_name(id: &str) -> String {
    format!("Device {}", id.chars().take(8).collect::<String>())
}

/// A small icon button that can be disabled.
pub fn tool(
    k: &Kit,
    key: &str,
    glyph: &'static Icon,
    label: &str,
    enabled: bool,
    press: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    IconButton::new(glyph)
        .variant(IconButtonVariant::GhostMuted)
        .label(label.to_owned())
        // Focus stays on one that turns off, as in `ui::button`.
        .aria_disabled(!enabled)
        .on_press(press)
        .build(k)
        .key(key.to_owned())
}

pub struct Pick<'a> {
    pub key: &'static str,
    pub label: &'static str,
    pub placeholder: &'static str,
    pub options: Vec<SelectOption>,
    pub current: Option<&'a str>,
    pub enabled: bool,
    pub inline: bool,
}

/// A menu bound to one draft choice.
pub fn pick(
    k: &Kit,
    layer: &mut Vec<El>,
    pick: Pick,
    state: &SelectState,
    open: impl for<'a> Fn(&'a mut App) -> &'a mut SelectState + 'static,
    choose: impl Fn(&mut App, &str) + Clone + 'static,
) -> El {
    let mut select = Select::options(pick.key, pick.options)
        .current(pick.current)
        .label(pick.label)
        .placeholder(pick.placeholder)
        .disabled(!pick.enabled)
        .max_height(320.0)
        .open_state(state, open)
        .on_choose(move |app: &mut App, id: &str, _: &mut Tx| {
            choose(app, id);
            drafts::touch(app);
        });
    select = if pick.inline {
        select
            .appearance(SelectAppearance::Inline)
            .control_size(ControlSize::Regular)
    } else {
        select
            .appearance(SelectAppearance::Field)
            .control_size(ControlSize::Large)
            .fill()
    };
    let menu = select.build(k, layer);
    if pick.inline {
        // It sits beside buttons, which need their room more.
        menu.shrink().min_w(0.0)
    } else {
        menu
    }
}

pub struct Editor<'a> {
    pub place: Place,
    pub draft: &'a Draft,
    pub label: &'static str,
    pub placeholder: &'a str,
    pub rows: (usize, usize),
    /// Where files would go. Without one they can't be attached.
    pub project: Option<&'a str>,
    /// What Return does. `None` leaves the draft alone.
    pub submit: Option<Press>,
    /// Controls after the attach button.
    pub controls: Vec<El>,
    /// Buttons at the end.
    pub actions: Vec<El>,
}

/// The bordered box with the text, its files and its controls.
pub fn editor(app: &App, k: &Kit, it: Editor) -> El {
    let frozen = it.draft.sending.is_some();
    let files = it.project.is_some() && app.allows(ATTACHMENT_UPLOAD, it.project);
    let edit = it.place.clone();
    let submit = it.submit.clone();
    let paste = it.place.clone();
    let area = TextArea::new(&it.draft.edit)
        .plain()
        .auto_grow(it.rows.0, it.rows.1)
        .width(None)
        .scroll_bar(true)
        .label(it.label)
        .placeholder(it.placeholder)
        .on_key(|_: &mut App, key: &rune::KeyEvent, _: &mut Tx| {
            // Leaving the box here would drop whatever is typed next.
            key.key == rune::Key::Escape
        })
        .on_edit(move |app: &mut App| &mut app.features.composer.drafts.at(&edit).edit)
        .on_change(|app: &mut App, _: &mut Tx| drafts::touch(app))
        .on_submit(move |app: &mut App, _: &mut Tx| {
            if let Some(submit) = &submit {
                submit(app);
            }
        })
        .on_input_paste(
            move |app: &mut App, content: &ClipboardContent, _: &mut Tx| {
                files && pasted(app, &paste, content)
            },
        )
        .build(k)
        .key("composer-text")
        .w_full();
    let hovering = files && app.features.composer.dropping;
    let mut body = col()
        .key("composer-box")
        .w_full()
        .radius(k.radius.lg)
        .fill(k.c.layer_01)
        .border(
            1.0,
            if hovering {
                k.c.border_focus
            } else {
                ui::edge(k)
            },
        )
        .focus_within_ring(1.0, -1.0, k.c.border_focus)
        .child(
            row()
                .key("composer-area")
                .w_full()
                .px(4.0)
                .pt(4.0)
                .pb(2.0)
                .child(area.grow(1.0).shrink().min_w(0.0))
                // The field scrolls by itself, so focus alone wouldn't bring
                // it into a small window.
                .on_focus_within_change(|_: &mut App, within, tx: &mut Tx| {
                    if within {
                        tx.scroll_into_view("composer-area");
                    }
                }),
        );
    if !it.draft.files.is_empty() {
        let mut list = row()
            .key("composer-files")
            .w_full()
            .px(10.0)
            .pb(4.0)
            .gap(6.0)
            .flex_wrap()
            .role("list")
            .label("Attached files");
        for file in &it.draft.files {
            list = list.child(chip(k, &it.place, file, frozen));
        }
        body = body.child(list).child(
            text("Every paired device gets a copy once they’re uploaded, with hidden details such as where a photo was taken.")
                .font(k.ty.small)
                .color(k.c.text_muted)
                .px(12.0)
                .pb(4.0)
                .w_full()
                .wrap()
                .key("composer-visible"),
        );
    }
    let attach = it.place.clone();
    let mut tools = row()
        .key("composer-tools")
        .w_full()
        .padding(8.0)
        .gap(6.0)
        .items_center()
        .child(
            IconButton::new(&CLIP)
                .variant(IconButtonVariant::GhostMuted)
                .label("Attach files")
                .help(if it.project.is_none() {
                    "Choose a project to attach files"
                } else {
                    "Attach text, PNG or JPEG"
                })
                .aria_disabled(!files || frozen)
                .on_press(move |_: &mut App, tx: &mut Tx| choose_files(attach.clone(), tx))
                .build(k)
                .key("composer-attach"),
        );
    tools = tools
        .children(it.controls)
        .child(row().key("composer-gap").grow(1.0).shrink().min_w(0.0))
        .children(it.actions);
    body = body.child(tools);
    if !files || frozen {
        return body;
    }
    let drop = it.place;
    body.on_drop_files(
        move |app: &mut App, paths: &[std::path::PathBuf], _: &mut Tx| {
            app.features.composer.dropping = false;
            send::attach(app, drop.clone(), paths.to_vec());
        },
    )
    .on_drop_hover(|app: &mut App, over: bool, _: &mut Tx| {
        app.features.composer.dropping = over;
    })
}

fn choose_files(place: Place, tx: &mut Tx) {
    let options = FileDialogOptions::new()
        .message("Choose up to 4 text, PNG or JPEG files.")
        .confirm_label("Attach");
    tx.open_files(
        options,
        move |app: &mut App, answer, _: &mut Tx| match answer {
            Ok(Some(paths)) => send::attach(app, place, paths),
            Ok(None) => {}
            Err(_) => app.notify("The file chooser didn’t open. Drop files here instead."),
        },
    );
}

/// Take files and pictures from the clipboard. Text stays with the editor,
/// including text that an office app also copies as a picture.
fn pasted(app: &mut App, place: &Place, content: &ClipboardContent) -> bool {
    if !content.files().is_empty() {
        send::attach(app, place.clone(), content.files().to_vec());
        return true;
    }
    let Some(image) = content.image().filter(|_| content.text().is_empty()) else {
        return false;
    };
    let count = app
        .features
        .composer
        .drafts
        .at(place)
        .files
        .iter()
        .filter(|file| file.name.starts_with("Pasted image"))
        .count();
    let name = if count == 0 {
        "Pasted image.png".to_owned()
    } else {
        format!("Pasted image {}.png", count + 1)
    };
    let file = File::new(&name, image.png().to_vec());
    send::take(app, place, vec![file]);
    true
}

fn chip(k: &Kit, place: &Place, file: &File, frozen: bool) -> El {
    let (note, color) = match &file.progress {
        Progress::Failed(_) => ("Not uploaded".to_owned(), k.c.danger.fg),
        Progress::Uploading => ("Uploading…".to_owned(), k.c.text_muted),
        Progress::Idle if file.uploaded.is_some() => {
            (format!("{} · Uploaded", file.size()), k.c.text_muted)
        }
        Progress::Idle => (file.size(), k.c.text_muted),
    };
    let lead = if file.progress == Progress::Uploading {
        Spinner::new().size(14.0).build(k)
    } else {
        let glyph = match file.media {
            Media::Text => &glyphs::FILE_TEXT,
            Media::Png | Media::Jpeg => &glyphs::FILE_IMAGE,
        };
        icon(glyph, 16.0).color(k.c.icon_muted).a11y_hidden()
    };
    let (place, id) = (place.clone(), file.id);
    row()
        .key(format!("file-{id}"))
        .role("listitem")
        .label(format!("{}, {note}", file.name))
        .h(32.0)
        .max_w(280.0)
        .pl(8.0)
        .pr(2.0)
        .gap(6.0)
        .items_center()
        .radius(k.radius.md)
        .fill(k.c.layer_02)
        .border(1.0, k.c.border_weak)
        .child(lead)
        .child(
            text(file.name.clone())
                .font(k.ty.small_medium)
                .color(k.c.text_base)
                .shrink()
                .min_w(0.0)
                .truncate(),
        )
        .child(text(note).font(k.ty.small).color(color))
        .child(tool(
            k,
            &format!("file-remove-{id}"),
            &glyphs::CLOSE,
            &format!("Remove {}", file.name),
            !frozen,
            move |app, _| {
                let draft = app.features.composer.drafts.at(&place);
                draft.files.retain(|file| file.id != id);
                draft.refused.clear();
                app.focus = Some("composer-text".into());
                drafts::touch(app);
            },
        ))
}

/// What stopped the draft, and what to do next.
pub fn problems(app: &App, k: &Kit, place: &Place, draft: &Draft) -> Vec<El> {
    let mut all = vec![];
    if !draft.refused.is_empty() {
        let place = place.clone();
        all.push(
            Callout::warning()
                .wrap_anywhere()
                .title(if draft.refused.len() == 1 {
                    "A file wasn’t attached"
                } else {
                    "Some files weren’t attached"
                })
                .description(draft.refused.join("\n"))
                .child(row().child(ui::button(
                    k,
                    "composer-refused-close",
                    "OK",
                    ButtonVariant::Neutral,
                    true,
                    move |app, _| {
                        app.features.composer.drafts.at(&place).refused.clear();
                        app.focus = Some("composer-text".into());
                    },
                )))
                .build(k)
                .key("composer-refused")
                .role("alert"),
        );
    }
    let stuck = draft.files.iter().find_map(|file| match &file.progress {
        Progress::Failed(failure) => Some((file, failure)),
        _ => None,
    });
    if let Some((file, failure)) = stuck {
        let why = if failure.uncertain() {
            "The server didn’t confirm the upload.".to_owned()
        } else {
            failure.to_string()
        };
        all.push(
            Callout::danger()
                .wrap_anywhere()
                .title(format!("“{}” wasn’t uploaded", file.name))
                .description(format!(
                    "{why} Your message wasn’t sent. Send again to retry this file, or remove it."
                ))
                .build(k)
                .key("composer-upload-failed")
                .role("alert"),
        );
    }
    // An uncertain result is explained below, with what to do about it.
    let unsure = draft.pending.is_some() && draft.failure.as_ref().is_none_or(Failure::uncertain);
    match &draft.failure {
        Some(_) if unsure => {}
        Some(failure) if failure.is("stale_turn") => all.push(
            Callout::warning().wrap_anywhere()
                .title("The conversation moved on")
                .description(
                    "Your message wasn’t sent and is still here. Read the latest turn, then send again.",
                )
                .build(k)
                .key("composer-stale")
                .role("alert"),
        ),
        Some(failure) => all.push(explain(app, k, failure, draft)),
        None => {}
    }
    if let Some(pending) = &draft.pending
        && unsure
        && draft.sending.is_none()
    {
        let mut entries = app.unresolved.iter();
        let listed = entries.find(|entry| entry.item.request_id == pending.request_id);
        let (title, words) = if listed.is_some_and(|entry| entry.item.confirmed) {
            (
                "This was already sent",
                "Settle the notice at the top instead of sending it again.",
            )
        } else {
            (
                "This may already have been sent",
                "The server didn’t confirm it. Your message is still here. Check the conversation before sending it again.",
            )
        };
        let mut callout = Callout::warning()
            .wrap_anywhere()
            .title(title)
            .description(words);
        if listed.is_none() {
            // The recovery list has its own buttons for the ones it holds.
            let place = place.clone();
            callout = callout.child(row().child(ui::button(
                k,
                "composer-checked",
                "I checked it",
                ButtonVariant::Neutral,
                true,
                move |app, _| {
                    app.features.composer.drafts.at(&place).pending = None;
                    app.focus = Some("composer-text".into());
                    drafts::touch(app);
                },
            )));
        }
        all.push(callout.build(k).key("composer-pending").role("status"));
    }
    if let Some(words) = &app.features.composer.drafts.problem {
        all.push(ui::note(k, words).key("composer-unsaved").role("status"));
    }
    all
}

/// Some server answers need more than their own words.
/// Whether using this account spends money outside a subscription.
pub fn billed(account: &Account) -> bool {
    account.auth == AccountAuth::ApiKey
}

/// Why nothing can be sent to this server, if it predates choosing access for
/// every message.
pub fn outdated(app: &App) -> Option<String> {
    let api = app.api.as_ref()?;
    (!api.has_capability("conversationAccess"))
        .then(|| "This server is too old for this app. Update it to send messages.".into())
}

fn explain(app: &App, k: &Kit, failure: &Failure, draft: &Draft) -> El {
    let files = !draft.files.is_empty();
    let setup;
    let advice = match failure.code() {
        // The server's words for these name its own methods and flags.
        Some(code @ ("agent_unavailable" | "network_disabled")) => {
            let (title, option) = if code == "agent_unavailable" {
                ("The agent isn’t set up", Missing::AnyAgent)
            } else {
                ("Agents can’t use the network", Missing::Network)
            };
            setup = format!(
                "Your message wasn’t sent. Do this on the computer that runs the conversation. {}",
                connection::how_to_add(app, option)
            );
            return Callout::danger()
                .wrap_anywhere()
                .title(title)
                .description(setup)
                .build(k)
                .key("composer-failure")
                .role("alert");
        }
        Some("queue_paused") => "Resume or remove the waiting prompts, then send again.",
        Some("checkout_unavailable") => {
            "To go on here without the files, choose No project access."
        }
        Some("busy") => "Another turn is running. Wait for it, or add this to the queue.",
        Some("reauth_required" | "reauthentication_required") => {
            "Sign in to the account again on the device that runs this conversation."
        }
        Some("stale_group") => {
            "It may have run. Wait for the devices to sync, then check the conversation."
        }
        Some("not_found") if files => {
            "The other device may not have the attached files yet. Wait for the devices to sync, then send again."
        }
        Some("owner_unavailable") => {
            "The other device didn’t confirm this. Check that it’s awake and online."
        }
        _ => return ui::failure(k, failure).key("composer-failure"),
    };
    col()
        .key("composer-failure")
        .w_full()
        .gap(4.0)
        .child(ui::failure(k, failure))
        .child(ui::note(k, advice))
}

/// The main button. While sending it names the step.
pub fn primary(
    k: &Kit,
    draft: &Draft,
    label: &str,
    variant: ButtonVariant,
    press: Option<Press>,
) -> El {
    let label = draft
        .sending
        .as_ref()
        .map_or(label, |sending| sending.step.as_str());
    Button::new(label.to_owned())
        .variant(variant)
        .control_size(ControlSize::Regular)
        .aria_disabled(press.is_none() || draft.sending.is_some())
        .on_press(move |app: &mut App, _: &mut Tx| {
            if let Some(press) = &press {
                press(app);
            }
        })
        .build(k)
        .key("composer-send")
}

pub fn plan(plan: send::Plan) -> Press {
    Rc::new(move |app| send::press(app, plan.clone()))
}
