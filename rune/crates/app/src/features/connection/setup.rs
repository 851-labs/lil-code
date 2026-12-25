//! The screen shown while no server is connected.

use super::{
    connect::{self, Busy, Page},
    helper::{self, Source},
    parts::{self, input, state, title},
    saved::Way,
};
use crate::ui::Says as _;
use crate::{App, ui};
use lil_rune_core::{Launch, ServiceState};
use rune::{Cx, El, ScrollSpec, col, icon, row, text};
use rune_kit::{ButtonVariant, Callout, Collapsible, Kit, TextInput};

pub fn view(app: &App, k: &Kit, cx: &mut Cx<App>) -> El {
    let setup = &app.features.connection.setup;
    let (key, body) = match (setup.busy, setup.page) {
        (Some(Busy::Opening), _) => ("opening", ui::loading(k, "Opening")),
        (Some(Busy::Connecting), page) => ("connecting", connecting(app, page, k)),
        (_, Page::Choice) => ("choice", choice(k)),
        (_, Page::Mac) => ("mac", mac(app, k)),
        (_, Page::Address) => ("address", address(app, k)),
    };
    // Room for the window's own buttons, which sit over this view.
    let top = if cx.titlebar_inset() > 0.0 {
        64.0
    } else {
        40.0
    };
    let page = col()
        .key(format!("setup-{:?}", setup.page))
        .w_full()
        .max_w(560.0)
        .px(24.0)
        .pt(top)
        .pb(40.0)
        .gap(20.0)
        .children(revoked(app, k))
        .child(body.key(key));
    col()
        .key("setup")
        .w_full()
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .items_center()
        .scroll(ScrollSpec::default())
        .scroll_margin(ui::ROOM)
        .child(page)
}

/// Explains why a working window suddenly became this screen.
fn revoked(app: &App, k: &Kit) -> Option<El> {
    let setup = &app.features.connection.setup;
    // A newer problem already says what to do.
    if !app.revoked || setup.busy == Some(Busy::Connecting) || setup.problem.is_some() {
        return None;
    }
    let mut callout = Callout::warning().wrap_anywhere();
    callout = match app.features.connection.saved.way {
        Some(Way::Mac) => callout
            .says("Access was removed", "The server stopped accepting this app’s token, so everything it had loaded was cleared. Renew access to reconnect.")
            .child(row().key("renew-row").child(ui::button(
                k,
                "renew",
                "Renew access…",
                ButtonVariant::Contrast,
                setup.busy.is_none(),
                |app, _| parts::ask_renew(app),
            ))),
        _ => callout.says(
            "Access was removed",
            "The server stopped accepting this token, so everything the app had loaded was cleared. Enter a new token to reconnect.",
        ),
    };
    Some(callout.build(k).key("revoked").role("alert"))
}

fn heading(k: &Kit, title: &str, detail: &str) -> El {
    col()
        .w_full()
        .gap(6.0)
        .child(
            text(title.to_owned())
                .font(rune::TextStyle {
                    size: k.text_size(22.0),
                    line_height: k.text_size(28.0),
                    ..k.ty.body_medium
                })
                .color(k.c.text_base)
                .role("heading"),
        )
        .child(ui::note(k, detail))
}

fn choice(k: &Kit) -> El {
    let path = |key: &str, title: &str, detail: &str, page: Page| {
        row()
            .key(key.to_owned())
            .role("button")
            .focusable(true)
            .label(title.to_owned())
            .description(detail.to_owned())
            .w_full()
            .gap(16.0)
            .padding(16.0)
            .center_y()
            .radius(k.radius.lg)
            .fill(k.c.layer_01)
            .border(1.0, k.c.border_base)
            .hover_fill(k.c.layer_02)
            .focus_ring(2.0, 2.0, k.c.border_focus)
            .on_press(move |app: &mut App| connect::show(app, page))
            .child(
                col()
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .gap(4.0)
                    .child(
                        text(title.to_owned())
                            .font(k.ty.body_medium)
                            .color(k.c.text_base),
                    )
                    .child(ui::note(k, detail).a11y_hidden()),
            )
            .child(icon(k.glyph.caret_right, 16.0).color(k.c.icon_muted))
    };
    col()
        .w_full()
        .gap(20.0)
        .child(heading(
            k,
            "Welcome to Lil Code",
            "Choose where your agents work. You can change this later.",
        ))
        .child(
            col()
                .w_full()
                .gap(12.0)
                .child(path(
                    "use-mac",
                    "Use this Mac",
                    "Run a private server here. It keeps working after you close the window.",
                    Page::Mac,
                ))
                .child(path(
                    "use-address",
                    "Connect to a server",
                    "Use one that’s already running on this computer, with its address and token.",
                    Page::Address,
                )),
        )
}

fn back(k: &Kit) -> El {
    row().key("back-row").child(ui::button(
        k,
        "back",
        "Back",
        ButtonVariant::Neutral,
        true,
        |app, _| connect::show(app, Page::Choice),
    ))
}

fn connecting(app: &App, page: Page, k: &Kit) -> El {
    let again = app.features.connection.saved.reconnect;
    let words = match (page, again) {
        (_, true) => "Reconnecting",
        (Page::Mac, false) => "Starting your server",
        _ => "Connecting",
    };
    col()
        .w_full()
        .gap(12.0)
        .items_center()
        .pt(80.0)
        .child(ui::loading(k, words))
        .child(ui::button(
            k,
            "cancel-connect",
            "Cancel",
            ButtonVariant::Neutral,
            true,
            |app, _| {
                let page = app.features.connection.setup.page;
                app.focus = Some(
                    match page {
                        Page::Mac => "start-server",
                        _ => "connect",
                    }
                    .into(),
                );
                connect::cancel(app);
                // A server may have started anyway, so look again.
                if page == Page::Mac {
                    connect::check(app);
                }
            },
        ))
}

fn mac(app: &App, k: &Kit) -> El {
    let setup = &app.features.connection.setup;
    let checking = setup.busy == Some(Busy::Checking);
    let running = matches!(
        setup.service,
        Some(ServiceState::Ready(_) | ServiceState::Starting)
    );
    let mut page = col()
        .w_full()
        .gap(20.0)
        .child(back(k))
        .child(heading(
            k,
            "Use this Mac",
            "Lil Code runs a private server under your account. Only this computer can reach it unless you pair a device.",
        ))
        .child(server(app, k))
        .children(installed(app, running, k))
        .child(options(app, running, k).key("server-options"))
        // Beside the button that was pressed, so it's in sight there.
        .children(parts::problem(app, k));
    let ready = setup.found.is_some() && !matches!(setup.service, Some(ServiceState::Occupied));
    page = page.child(
        row()
            .key("mac-actions")
            .w_full()
            .gap(8.0)
            .child(ui::button(
                k,
                "start-server",
                if running || app.revoked {
                    "Connect"
                } else {
                    "Start server"
                },
                ButtonVariant::Contrast,
                ready && !checking,
                |app, _| {
                    app.focus = Some("cancel-connect".into());
                    connect::connect_mac(app);
                },
            ))
            .child(ui::button(
                k,
                "check-server",
                if checking {
                    "Checking…"
                } else {
                    "Check again"
                },
                ButtonVariant::Ghost,
                !checking,
                |app, _| connect::check(app),
            )),
    );
    page
}

fn server(app: &App, k: &Kit) -> El {
    let setup = &app.features.connection.setup;
    let (color, words, next) = match &setup.service {
        _ if setup.busy == Some(Busy::Checking) => {
            (k.c.text_faint, "Checking for a server".to_owned(), "")
        }
        None if app.revoked => (
            k.c.text_faint,
            "Not checked".to_owned(),
            "It was running when access was removed.",
        ),
        None => (
            k.c.text_faint,
            "Not checked".to_owned(),
            "Nothing starts until you choose Start server.",
        ),
        Some(ServiceState::Vacant) => (
            k.c.text_faint,
            "Not running".to_owned(),
            "Nothing starts until you choose Start server.",
        ),
        Some(ServiceState::Stale) => (
            k.c.warning.fg,
            "Not running. It didn’t close cleanly last time.".to_owned(),
            "Starting it checks that nothing else is using its data first.",
        ),
        Some(ServiceState::Starting) => (
            k.c.warning.fg,
            "Starting".to_owned(),
            "Connect waits until it’s ready.",
        ),
        Some(ServiceState::Occupied) => (k.c.danger.fg, "In use by another server".to_owned(), ""),
        Some(ServiceState::Ready(endpoint)) => (
            k.c.success.fg,
            format!("Running at {}", endpoint.url),
            "Connect to use it with the options it has.",
        ),
    };
    let mut card = ui::card(k).child(state(k, color, &words));
    if !next.is_empty() {
        card = card.child(ui::note(k, next));
    }
    let picked = app.features.connection.saved.helper.as_ref();
    let (source, path) = match &setup.found {
        Some(found) => (
            match found.source {
                Source::Included => "Included with this app",
                Source::Environment => "Set by LIL_CODE_HELPER",
                Source::Picked => "Chosen by you",
            },
            found.path.to_string_lossy().into_owned(),
        ),
        None => match picked {
            Some(path) => ("Chosen by you", path.to_string_lossy().into_owned()),
            None => ("Not found yet", "Choose the lil-code program".into()),
        },
    };
    // Its own key, because the lines above it come and go.
    let mut program = row().key("program").w_full().gap(8.0).center_y().child(
        col()
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .gap(2.0)
            .child(title(k, "Server program"))
            .child(
                text(path)
                    .font(if setup.found.is_some() || picked.is_some() {
                        k.ty.mono
                    } else {
                        k.ty.ui
                    })
                    .color(k.c.text_muted)
                    .w_full()
                    .wrap_anywhere()
                    .selectable(true),
            )
            .child(
                text(source)
                    .font(k.ty.small)
                    .color(k.c.text_muted)
                    .w_full()
                    .wrap_anywhere(),
            ),
    );
    if picked.is_some() {
        program = program.child(ui::button(
            k,
            "default-program",
            "Use included",
            ButtonVariant::Ghost,
            setup.busy.is_none(),
            |app, _| {
                app.focus = Some("pick-program".into());
                connect::pick_program(app, None);
            },
        ));
    }
    program = program.child(ui::button(
        k,
        "pick-program",
        "Choose…",
        ButtonVariant::Neutral,
        // Choosing during a check starts another one.
        true,
        |_, tx| parts::pick_program(tx),
    ));
    card.child(rune_kit::Divider::horizontal().build(k))
        .child(program)
}

/// `A, B and C`.
fn words(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => (*one).into(),
        [most @ .., last] => format!("{} and {last}", most.join(", ")),
    }
}

/// Offers tools that are here but not turned on. Without one, a new server has
/// nothing but the built-in test agent.
fn installed(app: &App, running: bool, k: &Kit) -> Option<El> {
    let setup = &app.features.connection.setup;
    let launch = Launch::default();
    let (mut names, mut paths) = (vec![], vec![]);
    for ((name, _), (path, field)) in helper::tools(&launch)
        .into_iter()
        .zip(setup.installed.iter().zip(&setup.fields.tools))
    {
        if let Some(path) = path.as_ref().filter(|_| field.text.trim().is_empty()) {
            names.push(name);
            paths.push(ui::visible(&path.to_string_lossy()));
        }
    }
    if running || names.is_empty() {
        return None;
    }
    let (them, are) = if names.len() == 1 {
        ("it", "It’s")
    } else {
        ("them", "They’re")
    };
    Some(
        Callout::info()
            .wrap_anywhere()
            .title(format!("Found {}", words(&names)))
            .description(format!(
                "{are} off until you add {them} to the server’s options.\n{}",
                paths.join("\n")
            ))
            .child(row().key("use-installed-row").child(ui::button(
                k,
                "use-installed",
                if names.len() == 1 {
                    "Add it"
                } else {
                    "Add them"
                },
                ButtonVariant::Neutral,
                setup.busy.is_none(),
                |app, _| {
                    // They're filled in there.
                    app.focus = Some("options-trigger".into());
                    connect::use_installed(app);
                },
            )))
            .build(k)
            .key("installed"),
    )
}

fn options(app: &App, running: bool, k: &Kit) -> El {
    let setup = &app.features.connection.setup;
    let fields = &setup.fields;
    let launch = fields.launch();
    let chosen = helper::tools(&launch)
        .iter()
        .filter(|(_, path)| path.is_some())
        .count()
        + usize::from(launch.provider_network)
        + usize::from(launch.peer_bind.is_some());
    let mut body = col()
        .key("options-body")
        .w_full()
        .gap(16.0)
        .pt(8.0)
        .child(ui::note(
            k,
            if running {
                "The server is already running, so it keeps the options it started with. To change them, stop it first."
            } else {
                "These apply when the server starts. They can’t change while it’s running."
            },
        ));
    let mut tools = col().w_full().gap(8.0);
    for (index, (name, _)) in helper::tools(&launch).into_iter().enumerate() {
        tools = tools.child(
            row()
                .key(format!("tool-{index}"))
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    text(name)
                        .font(k.ty.ui)
                        .color(k.c.text_base)
                        .w(96.0)
                        .a11y_hidden(),
                )
                .child(
                    input(
                        k,
                        "path",
                        &format!("{name} path"),
                        "Off",
                        &fields.tools[index],
                        move |app| &mut app.features.connection.setup.fields.tools[index],
                    )
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0),
                )
                .child(
                    ui::button(
                        k,
                        "choose",
                        "Choose…",
                        ButtonVariant::Neutral,
                        true,
                        move |_, tx| {
                            parts::pick(tx, format!("Choose {name}"), move |app, path| {
                                let tools = &mut app.features.connection.setup.fields.tools;
                                tools[index] = rune::TextEdit::new(path.to_string_lossy());
                            });
                        },
                    )
                    .label(format!("Choose {name}")),
                ),
        );
    }
    body = body
        .child(
            col()
                .w_full()
                .gap(4.0)
                .child(title(k, "Agents and tools"))
                .child(ui::note(
                    k,
                    "Turn on an agent by giving the full path to its program. Only use ones you trust. An agent also needs an account, which you add in Settings once connected.",
                )),
        )
        .child(tools)
        .child(
            parts::check(
                k,
                "network",
                fields.network,
                "Let agents use the network",
                "Most agents need it to reach their provider. Their tools can use it too.",
                |app| {
                    let fields = &mut app.features.connection.setup.fields;
                    fields.network = !fields.network;
                },
            ),
        )
        .child(
            ui::Field::new("Address for paired devices", input(
                    k,
                    "peer",
                    "Address for paired devices",
                    "This computer only",
                    &fields.peer,
                    |app| &mut app.features.connection.setup.fields.peer,
                )).hint("This computer’s own network address and a port, such as 192.168.1.20:4433. Other computers on the network can then reach that port. Keep it the same once devices are paired.")
                .build(k),
        );
    let title = match chosen {
        0 => "Server options".to_owned(),
        1 => "Server options, 1 set".to_owned(),
        count => format!("Server options, {count} set"),
    };
    Collapsible::new(title, setup.options_open)
        .key("options")
        .arrow_start()
        .arrow_always()
        .on_toggle(|app: &mut App| {
            let setup = &mut app.features.connection.setup;
            setup.options_open = !setup.options_open;
        })
        .child(body)
        .build(k)
}

fn address(app: &App, k: &Kit) -> El {
    let fields = &app.features.connection.setup.fields;
    let kept = connect::token_kept(app);
    let token = TextInput::new(fields.token.as_secure_edit())
        .secure()
        .label("Token")
        .placeholder(if kept {
            "Saved in your keychain"
        } else {
            "Paste the token"
        })
        .width(None)
        .on_edit(|app: &mut App| {
            app.features
                .connection
                .setup
                .fields
                .token
                .as_secure_edit_mut()
        })
        .on_submit(|app: &mut App, _| connect_address(app))
        .build(k)
        .key("token");
    let missing = |field, empty: bool| {
        let found = app
            .features
            .connection
            .setup
            .missing
            .filter(|(at, _)| empty && *at == field);
        found.map(|(_, words)| words)
    };
    let mut actions = row()
        .w_full()
        .gap(8.0)
        .child(ui::button(
            k,
            "connect",
            "Connect",
            ButtonVariant::Contrast,
            true,
            |app, _| connect_address(app),
        ))
        .key("address-actions");
    if kept {
        actions = actions.child(ui::button(
            k,
            "forget-token",
            "Forget saved token",
            ButtonVariant::Ghost,
            true,
            |app, _| {
                app.focus = Some("token".into());
                connect::forget_token(app);
            },
        ));
    }
    col()
        .w_full()
        .gap(20.0)
        .child(back(k))
        .child(heading(
            k,
            "Connect to a server",
            "Use a server that someone started on this computer. They control when it stops and updates.",
        ))
        .child(
            ui::Field::new("Address", input(
                    k,
                    "url",
                    "Address",
                    "http://127.0.0.1:1234",
                    &fields.url,
                    |app| &mut app.features.connection.setup.fields.url,
                )).hint("The server prints this when it starts. Only addresses on this computer work.")
                .error(missing("url", fields.url.text.is_empty()))
                .build(k),
        )
        .child(
            ui::Field::new("Token", token).hint("The app does only what this token allows. It’s kept in your keychain.")
                .error(missing("token", fields.token.is_empty()))
                .build(k),
        )
        .child(
            ui::Field::new("Device ID (optional)", input(
                    k,
                    "device",
                    "Device ID",
                    "Any server at this address",
                    &fields.device,
                    |app| &mut app.features.connection.setup.fields.device,
                )).hint("Disconnect if the server has another ID. It sees the token first.")
                .build(k),
        )
        .children(parts::problem(app, k))
        .child(actions)
}

fn connect_address(app: &mut App) {
    app.focus = Some("cancel-connect".into());
    connect::connect_address(app);
}
