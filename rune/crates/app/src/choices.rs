//! A dropdown whose choices can be told apart.
//!
//! Rune's own list keeps an option's second line to itself and cuts long names
//! off, so two choices could look the same. This one draws both in full. The
//! button that opens it is still Rune's.

use crate::{App, ui};
use rune::{El, Tx, col, el, icon, row, text};
use rune_kit::{
    ControlSize, Kit, Placement, Select, SelectAppearance, SelectOption, SelectState, headless,
    popover, scroll_bar,
};
use std::rc::Rc;

/// The tallest a list gets before it scrolls.
const TALL: f32 = 320.0;

const WIDE: f32 = 340.0;

pub struct Choices {
    key: String,
    button: Select,
    list: headless::Select,
    /// Some choice needs the room.
    wide: bool,
}

impl Choices {
    pub fn options(
        key: impl Into<String>,
        options: impl IntoIterator<Item = SelectOption>,
    ) -> Self {
        let key = key.into();
        let options: Vec<_> = options.into_iter().collect();
        let long = |words: &str| words.chars().count() > 24;
        Self {
            wide: options
                .iter()
                .any(|option| option.detail_text().is_some() || long(option.label())),
            button: Select::options(key.clone(), &options),
            list: headless::Select::new(key.clone())
                .options(options)
                .placement(Placement::BottomEnd)
                .gap(2.0)
                .emit_active_descendant(false),
            key,
        }
    }

    fn both(
        mut self,
        button: impl FnOnce(Select) -> Select,
        list: impl FnOnce(headless::Select) -> headless::Select,
    ) -> Self {
        self.button = button(self.button);
        self.list = list(self.list);
        self
    }

    /// What the choice is for.
    pub fn label(self, words: impl Into<String>) -> Self {
        let words = words.into();
        self.both(|b| b.label(words.clone()), |l| l.label(words.clone()))
    }

    pub fn placeholder(self, words: impl Into<String>) -> Self {
        self.both(|b| b.placeholder(words), |l| l)
    }

    pub fn current(self, id: Option<&str>) -> Self {
        self.both(|b| b.current(id), |l| l.current(id))
    }

    pub fn disabled(self, off: bool) -> Self {
        self.both(|b| b.disabled(off), |l| l.disabled(off))
    }

    pub fn invalid(self, wrong: bool) -> Self {
        self.both(|b| b.invalid(wrong), |l| l)
    }

    pub fn appearance(self, look: SelectAppearance) -> Self {
        self.both(|b| b.appearance(look), |l| l)
    }

    pub fn control_size(self, size: ControlSize) -> Self {
        self.both(|b| b.control_size(size), |l| l)
    }

    /// What the button says when none of the options is the current one.
    pub fn current_label(self, words: Option<impl Into<String>>) -> Self {
        self.both(|b| b.current_label(words), |l| l)
    }

    pub fn width(self, width: f32) -> Self {
        self.both(|b| b.width(width), |l| l)
    }

    pub fn fill(self) -> Self {
        self.both(Select::fill, |l| l)
    }

    pub fn open(self, open: bool) -> Self {
        self.both(|b| b.open(open), |l| l.open(open))
    }

    pub fn on_toggle(self, toggle: impl Fn(&mut App) + 'static) -> Self {
        self.both(|b| b.on_toggle(toggle), |l| l)
    }

    pub fn on_close(self, close: impl Fn(&mut App) + 'static) -> Self {
        self.both(|b| b, |l| l.on_close(close))
    }

    pub fn open_state(
        self,
        state: &SelectState,
        access: impl for<'a> Fn(&'a mut App) -> &'a mut SelectState + 'static,
    ) -> Self {
        let access = Rc::new(access);
        let again = access.clone();
        self.both(
            |b| b.open_state(state, move |app: &mut App| access(app)),
            |l| l.open_state(state, move |app: &mut App| again(app)),
        )
    }

    pub fn on_choose(self, choose: impl Fn(&mut App, &str, &mut Tx) + Clone + 'static) -> Self {
        self.both(|b| b, |l| l.on_choose(choose))
    }

    pub fn build(self, k: &Kit, layer: &mut Vec<El>) -> El {
        let button = self.button.build_trigger(k);
        let (look, wide) = (k.clone(), self.wide);
        let surface = k.elevate(
            // Words that wrap don't ask for a width, so this gives them one.
            (if self.wide {
                col().w(WIDE)
            } else {
                col().min_w(160.0).max_w(WIDE)
            })
            .max_h(TALL)
            .min_h(0.0)
            .shrink()
            .radius(k.radius.md)
            .fill(k.c.layer_01),
            &k.elevation.floating,
        );
        let area = format!("{}-scroll-area", self.key);
        self.list
            .surface(surface)
            .rows_container(col().key("rows").padding(4.0).gap(2.0).items_stretch())
            .render_option(move |option| choice(&look, option, wide))
            .build_overlay_with(layer, |rows| {
                scroll_bar(k, &area, "scroll", popover::fit_scroll(rows))
                    .w_full()
                    .shrink()
                    .min_h(0.0)
            });
        button
    }
}

fn choice(k: &Kit, option: headless::SelectOptionState<'_>, wide: bool) -> El {
    let name = text(option.label.to_owned())
        .font(k.ty.ui)
        .color(k.c.text_base);
    // The list reads out the label and the detail, so what's drawn is hidden.
    let words = col()
        .key("words")
        .a11y_hidden()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        // Short names never need a second line, and would be measured for one.
        .child(if wide { name.wrap_anywhere() } else { name })
        .children(option.detail.map(|detail| {
            text(detail.to_owned())
                .font(k.ty.small)
                .color(k.c.text_muted)
                .wrap_anywhere()
        }));
    let chosen = if option.selected { 1.0 } else { 0.0 };
    let line = row()
        .min_h(28.0)
        .pl(12.0)
        .pr(6.0)
        .py(5.0)
        .gap(8.0)
        .center_y()
        .radius(k.radius.sm)
        .child(row().key("leading").a11y_hidden().child(ui::mark(k)))
        .child(words)
        .child(
            el().key("indicator")
                .size(16.0, 16.0)
                .center()
                .a11y_hidden()
                .child(
                    icon(k.glyph.check_small, 14.0)
                        .color(k.c.icon_base)
                        .opacity(chosen),
                ),
        );
    if option.disabled {
        line.layer_opacity(0.5)
    } else {
        line.focus_highlight(k.c.hover)
    }
}
