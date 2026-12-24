//! The menus for a conversation, a section and the list itself. Everything
//! dragging can do is here too.

use super::{
    actions::{self, Subject},
    order::Group,
};
use crate::{
    App,
    ui::{self, visible},
};
use lil_rune_core::{
    model::Thread,
    protocol::{Grouping, Placement},
};
use rune::{El, PointerPress, Tx, el};
use rune_kit::{Kit, Menu, MenuEntry, MenuItem, context_menu};

/// What a menu is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Thread(String, Group),
    Section(String),
    List,
}

pub struct Open {
    pub target: Target,
    at: PointerPress,
    /// “Move to section” is showing.
    sections: bool,
}

pub fn open(app: &mut App, target: Target, at: PointerPress) {
    app.features.sidebar.menu = Some(Open {
        target,
        at,
        sections: false,
    });
}

/// Open where a button was pressed. Assistive technology presses without a
/// pointer, so its menu opens at the top of the list.
pub fn open_here(app: &mut App, target: Target, tx: &mut Tx) {
    let top = PointerPress { x: 32.0, y: 160.0 };
    let at = tx.press_point().map_or(top, |point| point.window());
    open(app, target, at);
}

/// Whether a conversation's menu has anything in it.
pub fn has_actions(app: &App, thread: &Thread) -> bool {
    actions::can_update(app, thread)
}

pub fn section_has_actions(app: &App) -> bool {
    actions::can_rename_section(app) || actions::can_move_section(app) || actions::can_delete(app)
}

pub fn list_has_actions(app: &App) -> bool {
    actions::can_group(app) || actions::can_create(app)
}

fn close(app: &mut App) {
    app.features.sidebar.menu = None;
}

/// The button that organizes the list, with its menu below it.
pub fn organize(app: &App, k: &Kit, button: El, layer: &mut Vec<El>) -> El {
    let open = app.features.sidebar.menu.as_ref();
    let menu = Menu::new("organize-menu")
        .trigger(button)
        .open(open.is_some_and(|open| open.target == Target::List))
        .min_width(196.0)
        .on_close(close);
    list(menu, k, app).build(k, layer)
}

/// Draw a row's open menu, if any, and return its anchor for the layout.
pub fn view(app: &App, k: &Kit, layer: &mut Vec<El>) -> El {
    let open = app.features.sidebar.menu.as_ref();
    let open = open.filter(|open| open.target != Target::List);
    let menu = context_menu("sidebar-menu", el(), open.map(|open| open.at))
        .min_width(196.0)
        .on_close(close);
    let menu = match open.map(|open| (&open.target, open.sections)) {
        Some((Target::Thread(id, group), sections)) => match actions::thread(app, id) {
            Some(thread) => conversation(menu, k, app, thread, group, sections),
            // It was removed while the menu was open.
            None => menu.label("Conversation").item(
                MenuItem::new("No longer here")
                    .lead(ui::mark(k))
                    .aria_disabled(true),
            ),
        },
        Some((Target::Section(id), _)) => section(menu, k, app, id),
        Some((Target::List, _)) | None => menu,
    };
    menu.build(k, layer)
}

fn item(
    k: &Kit,
    key: &str,
    label: &str,
    enabled: bool,
    act: impl Fn(&mut App, &mut Tx) + 'static,
) -> MenuItem {
    let row = MenuItem::new(label)
        .key(key)
        .lead(ui::mark(k))
        .aria_disabled(!enabled);
    if !enabled {
        return row;
    }
    row.on_select_tx(move |app: &mut App, tx| {
        app.features.sidebar.menu = None;
        act(app, tx);
    })
}

fn conversation(
    menu: Menu,
    k: &Kit,
    app: &App,
    thread: &Thread,
    group: &Group,
    sections_open: bool,
) -> Menu {
    let id = thread.thread_id.clone();
    let can = actions::can_update(app, thread);
    let own = |f: fn(&mut App, &str)| {
        let id = id.clone();
        move |app: &mut App, _: &mut Tx| f(app, &id)
    };
    let rename = id.clone();
    let mut menu = menu
        .label(format!("Actions for {}", visible(&thread.title)))
        .item(item(k, "menu-rename", "Rename", can, move |app, tx| {
            actions::edit(app, Subject::Thread(rename.clone()), tx);
        }));
    if thread.archived {
        // The server places only conversations that aren't archived.
        return menu.item(item(
            k,
            "menu-restore",
            "Restore",
            can,
            own(actions::restore),
        ));
    }
    menu = menu.item(if *group == Group::Pinned {
        item(
            k,
            "menu-unpin",
            "Unpin",
            can,
            own(|app, id| actions::pin(app, id, false)),
        )
    } else {
        item(
            k,
            "menu-pin",
            "Pin",
            can,
            own(|app, id| actions::pin(app, id, true)),
        )
    });
    if actions::can_place(app) {
        if matches!(group, Group::Pinned | Group::Section(_)) {
            for (key, label, up) in [
                ("menu-up", "Move up", true),
                ("menu-down", "Move down", false),
            ] {
                let to = actions::nudged(app, &id, group, up);
                let id = id.clone();
                menu = menu.item(item(k, key, label, to.is_some(), move |app, _| {
                    if let Some(to) = to.clone() {
                        actions::place(app, &id, to);
                    }
                }));
            }
        }
        menu = menu.item(
            MenuItem::new("Move to section")
                .lead(ui::mark(k))
                .key("menu-sections")
                .submenu(destinations(k, app, &id, group), sections_open)
                .on_submenu(|app: &mut App, open| {
                    if let Some(menu) = &mut app.features.sidebar.menu {
                        menu.sections = open;
                    }
                }),
        );
    }
    menu.separator().item(item(
        k,
        "menu-archive",
        "Archive",
        can,
        own(actions::archive),
    ))
}

fn destinations(k: &Kit, app: &App, id: &str, group: &Group) -> Vec<MenuEntry> {
    let mut entries = vec![];
    for section in actions::sections(app) {
        let here = *group == Group::Section(section.section_id.clone());
        let (id, to) = (id.to_owned(), section.section_id.clone());
        let row = item(
            k,
            &format!("menu-to-{to}"),
            &visible(&section.name),
            true,
            move |app, _| {
                if here {
                    return;
                }
                let placement = Placement::Section {
                    section_id: to.clone(),
                    before_thread_id: None,
                };
                actions::place(app, &id, placement);
            },
        );
        entries.push(MenuEntry::item(row.radio(here)));
    }
    // A pinned conversation may still belong to a section underneath, and
    // either choice unpins it.
    let none = !matches!(group, Group::Section(_) | Group::Pinned);
    let out = id.to_owned();
    entries.push(MenuEntry::item(
        item(k, "menu-to-none", "No section", true, move |app, _| {
            if !none {
                actions::place(app, &out, Placement::Default {});
            }
        })
        .radio(none),
    ));
    if actions::can_create(app) {
        let id = id.to_owned();
        entries.push(MenuEntry::Separator);
        entries.push(MenuEntry::item(item(
            k,
            "menu-to-new",
            "New section…",
            true,
            move |app, tx| actions::edit(app, Subject::NewSection(Some(id.clone())), tx),
        )));
    }
    entries
}

fn section(menu: Menu, k: &Kit, app: &App, id: &str) -> Menu {
    let name = actions::sections(app)
        .iter()
        .find(|s| s.section_id == id)
        .map_or_else(|| "section".into(), |s| visible(&s.name));
    let rename = id.to_owned();
    let mut menu = menu.label(format!("Actions for section {name}")).item(item(
        k,
        "menu-rename",
        "Rename section",
        actions::can_rename_section(app),
        move |app, tx| actions::edit(app, Subject::Section(rename.clone()), tx),
    ));
    for (key, label, up) in [
        ("menu-up", "Move up", true),
        ("menu-down", "Move down", false),
    ] {
        let to = actions::section_step(app, id, up);
        let enabled = to.is_some() && actions::can_move_section(app);
        let id = id.to_owned();
        menu = menu.item(item(k, key, label, enabled, move |app, _| {
            if let Some(to) = to.clone() {
                actions::move_section(app, &id, to);
            }
        }));
    }
    let delete = id.to_owned();
    menu.item(item(
        k,
        "menu-new",
        "New section…",
        actions::can_create(app),
        |app, tx| actions::edit(app, Subject::NewSection(None), tx),
    ))
    .separator()
    .item(
        item(
            k,
            "menu-delete",
            "Delete section…",
            actions::can_delete(app),
            move |app, _| actions::delete_section(app, &delete),
        )
        .danger(true),
    )
}

fn list(menu: Menu, k: &Kit, app: &App) -> Menu {
    let state = &app.features.sidebar;
    // With a grouping this build doesn't know, none of these is chosen.
    let now = app
        .shared
        .sidebar
        .as_ref()
        .filter(|_| state.loads.grouping.is_none())
        .map(|s| s.group_by);
    let can = actions::can_group(app);
    let mut menu = menu.label("Organize conversations").group_label("Group by");
    for (key, label, by) in [
        ("menu-by-none", "None", Grouping::None),
        ("menu-by-project", "Project", Grouping::Project),
        ("menu-by-host", "Computer", Grouping::Host),
    ] {
        let here =
            now.is_some_and(|now| std::mem::discriminant(&now) == std::mem::discriminant(&by));
        menu = menu.item(
            item(k, key, label, can, move |app, _| {
                if !here {
                    actions::group_by(app, by);
                }
            })
            .radio(here),
        );
    }
    menu.separator().item(item(
        k,
        "menu-new",
        "New section…",
        actions::can_create(app),
        |app, tx| actions::edit(app, Subject::NewSection(None), tx),
    ))
}
