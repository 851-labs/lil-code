//! The emulator: bytes in, a grid out. Output is untrusted, so nothing it says
//! reaches the clipboard, a link, the window or, by default, the shell's input.

use alacritty_terminal::{
    Term,
    event::{Event, EventListener},
    grid::{Dimensions, Scroll},
    index::{Column, Line, Point, Side},
    selection::{Selection, SelectionType},
    term::{ClipboardType, Config, Osc52, TermMode},
    vte::ansi::Processor,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Instant,
};

/// Lines kept above the screen.
const SCROLLBACK: usize = 5000;
/// Room for the same lines once they wrap in a narrow panel. Nothing is added
/// to an ended terminal, so it never fills up.
const WRAPPED: usize = 100 * SCROLLBACK;
/// Answers one read may produce, so a flood of queries can't flood the shell.
const ANSWERS: usize = 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    pub columns: u16,
    pub rows: u16,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.screen_lines()
    }

    fn screen_lines(&self) -> usize {
        usize::from(self.rows.max(1))
    }

    fn columns(&self) -> usize {
        // The emulator needs room for one wide character.
        usize::from(self.columns.max(2))
    }
}

#[derive(Default)]
struct Answers {
    on: Cell<bool>,
    text: RefCell<String>,
}

#[derive(Clone, Default)]
pub struct Quiet(Rc<Answers>);

impl EventListener for Quiet {
    fn send_event(&self, event: Event) {
        // Titles, bells, colors and clipboard requests are dropped on purpose.
        match event {
            Event::PtyWrite(text) if self.0.on.get() => {
                let mut answers = self.0.text.borrow_mut();
                if answers.len() + text.len() <= ANSWERS {
                    answers.push_str(&text);
                }
            }
            Event::ClipboardStore(ClipboardType::Clipboard | ClipboardType::Selection, _) => {}
            _ => {}
        }
    }
}

pub struct Screen {
    pub term: Term<Quiet>,
    parser: Processor,
    quiet: Quiet,
    /// Changes whenever the picture may have.
    pub stamp: u64,
    /// Rows a shorter panel hides, scrolled into sight past the oldest line, or
    /// past the caret when negative.
    lift: i32,
    pub rows: super::draw::Cache,
}

fn config(history: usize) -> Config {
    Config {
        scrolling_history: history,
        osc52: Osc52::Disabled,
        ..Config::default()
    }
}

impl Screen {
    pub fn new(size: Size) -> Self {
        let quiet = Quiet::default();
        Self {
            term: Term::new(config(SCROLLBACK), &size, quiet.clone()),
            parser: Processor::new(),
            quiet,
            stamp: 0,
            lift: 0,
            rows: super::draw::Cache::default(),
        }
    }

    /// Show output. Returns what the emulator would answer to the program's
    /// queries, only when `answer` is set.
    pub fn feed(&mut self, bytes: &[u8], answer: bool) -> Vec<u8> {
        self.quiet.0.on.set(answer);
        self.parser.advance(&mut self.term, bytes);
        self.quiet.0.on.set(false);
        self.stamp += 1;
        std::mem::take(&mut *self.quiet.0.text.borrow_mut()).into_bytes()
    }

    /// A program can hold drawing back while it repaints. Don't wait forever.
    pub fn release(&mut self) {
        let due = self.parser.sync_timeout().sync_timeout();
        if due.is_some_and(|due| due <= Instant::now()) {
            self.parser.stop_sync(&mut self.term);
            self.stamp += 1;
        }
    }

    pub fn holding(&self) -> bool {
        self.parser.sync_timeout().sync_timeout().is_some()
    }

    /// Bytes are missing before the next ones, so a half-read escape sequence
    /// and the current text style no longer mean anything.
    pub fn skip(&mut self) {
        self.parser.stop_sync(&mut self.term);
        self.parser = Processor::new();
        self.feed(b"\x1b[0m\x1b(B\x0f", false);
    }

    /// Start with an empty screen in its default modes.
    pub fn reset(&mut self) {
        self.skip();
        self.feed(b"\x1bc\x1b[3J", false);
        self.term.selection = None;
    }

    pub fn clear_history(&mut self) {
        self.term.grid_mut().clear_history();
        self.term.selection = None;
        self.stamp += 1;
    }

    pub fn size(&self) -> Size {
        Size {
            columns: self.term.columns() as u16,
            rows: self.term.screen_lines() as u16,
        }
    }

    pub fn resize(&mut self, size: Size) {
        self.term.resize(size);
        self.stamp += 1;
    }

    /// The program ended, so nobody draws here any more and long lines can wrap
    /// where the panel ends. A full-screen program's lines don't wrap.
    pub fn wrap(&mut self, size: Size) {
        let rows = self.used();
        let wanted = Size {
            rows: rows.max(size.rows),
            ..size
        };
        let now = self.size();
        if self.alternate() || (now.columns, now.rows) == (wanted.columns, wanted.rows) {
            return;
        }
        self.term.set_options(config(WRAPPED));
        // Nobody types here either. A caret below the text would push that out
        // of sight, and rows below the caret are lost when lines join.
        let caret = &mut self.term.grid_mut().cursor;
        caret.point = Point::new(Line(i32::from(rows) - 1), Column(0));
        caret.input_needs_wrap = false;
        // Without the empty rows below, or they'd stay and push the first lines
        // out of sight. Rows with text are never taken, since the ones below
        // the caret would be lost.
        self.resize(Size {
            columns: now.columns,
            rows,
        });
        self.resize(Size { rows, ..size });
        self.resize(wanted);
    }

    pub fn mode(&self) -> TermMode {
        *self.term.mode()
    }

    pub fn alternate(&self) -> bool {
        self.mode().contains(TermMode::ALT_SCREEN)
    }

    // Scrollback

    /// Rows from the top through the last text or the caret, whichever is lower.
    /// The same however far back the view is.
    fn used(&self) -> u16 {
        let blank = |line: i32| {
            let cells = &self.term.grid()[Line(line)][..];
            cells.iter().all(|cell| matches!(cell.c, ' ' | '\0'))
        };
        let rows = self.term.screen_lines() as i32;
        let last = (0..rows).rev().find(|line| !blank(*line));
        match self.caret() {
            Some(caret) => caret.max(last.unwrap_or(0) as u16) + 1,
            None => last.map_or(rows, |line| line + 1) as u16,
        }
    }

    /// The caret's row, unless it's hidden.
    fn caret(&self) -> Option<u16> {
        let shown = self.mode().contains(TermMode::SHOW_CURSOR);
        shown.then(|| self.term.grid().cursor.point.line.0.max(0) as u16)
    }

    /// The caret's cell on screen, hidden or not.
    pub fn caret_at(&self) -> Option<(u16, u16)> {
        let point = self.term.grid().cursor.point;
        let row = point.line.0 + self.offset() as i32;
        let inside = (0..self.term.screen_lines() as i32).contains(&row);
        inside.then_some((point.column.0 as u16, row as u16))
    }

    /// Rows that a shorter panel leaves out of sight, above and below.
    pub fn hidden(&self, fits: Option<Size>) -> u16 {
        let fits = fits.map_or(u16::MAX, |fits| fits.rows);
        if fits >= self.size().rows {
            return 0;
        }
        self.used().saturating_sub(fits)
    }

    /// How many of those are above when nobody scrolled: as many as leave the
    /// caret in sight.
    fn rest(&self, fits: Option<Size>) -> u16 {
        let hidden = self.hidden(fits);
        self.caret().map_or(hidden, |caret| hidden.min(caret))
    }

    /// How many of those are above now.
    pub fn above(&self, fits: Option<Size>) -> u16 {
        (i32::from(self.rest(fits)) - self.lifted(fits)) as u16
    }

    /// Rows brought into sight from above, or from below when negative.
    fn lifted(&self, fits: Option<Size>) -> i32 {
        let (hidden, rest) = (i32::from(self.hidden(fits)), i32::from(self.rest(fits)));
        self.lift.clamp(rest - hidden, rest)
    }

    /// Lines the view is back from where typing goes on.
    pub fn back(&self, fits: Option<Size>) -> i32 {
        self.offset() as i32 + self.lifted(fits)
    }

    /// Lines back in time, or forward when negative. A panel that's shorter
    /// than the screen goes through every line all the same.
    pub fn scroll(&mut self, lines: i32, fits: Option<Size>) {
        let (hidden, rest) = (i32::from(self.hidden(fits)), i32::from(self.rest(fits)));
        let history = self.history() as i32;
        let back = self.back(fits).saturating_add(lines);
        let back = back.clamp(rest - hidden, history + rest);
        let offset = back.clamp(0, history);
        self.lift = back - offset;
        let moved = offset - self.offset() as i32;
        self.term.scroll_display(Scroll::Delta(moved));
        self.stamp += 1;
    }

    pub fn latest(&mut self) {
        self.lift = 0;
        self.term.scroll_display(Scroll::Bottom);
        self.stamp += 1;
    }

    /// Lines between the view and the latest output.
    pub fn offset(&self) -> usize {
        self.term.grid().display_offset()
    }

    pub fn history(&self) -> usize {
        self.term.history_size()
    }

    // Selection

    /// The cell under a point in the grid, and which half of it.
    pub fn at(&self, x: f32, y: f32, cell: (f32, f32)) -> (Point, Side) {
        let column = (x / cell.0).max(0.0);
        let last = self.term.columns() - 1;
        let side = if column > last as f32 + 0.5 || column.fract() > 0.5 {
            Side::Right
        } else {
            Side::Left
        };
        let row = ((y / cell.1).max(0.0) as usize).min(self.term.screen_lines() - 1);
        let line = Line(row as i32 - self.offset() as i32);
        (Point::new(line, Column((column as usize).min(last))), side)
    }

    pub fn select(&mut self, kind: SelectionType, point: Point, side: Side) {
        self.term.selection = Some(Selection::new(kind, point, side));
        self.stamp += 1;
    }

    pub fn extend(&mut self, point: Point, side: Side) {
        if let Some(selection) = &mut self.term.selection {
            selection.update(point, side);
            self.stamp += 1;
        }
    }

    pub fn deselect(&mut self) {
        if self.term.selection.take().is_some() {
            self.stamp += 1;
        }
    }

    pub fn select_all(&mut self) {
        let start = Point::new(self.term.topmost_line(), Column(0));
        let end = Point::new(self.term.bottommost_line(), self.term.last_column());
        self.select(SelectionType::Simple, start, Side::Left);
        self.extend(end, Side::Right);
    }

    pub fn selected(&self) -> Option<String> {
        self.term
            .selection_to_string()
            .map(|text| text.trim_end_matches('\n').to_owned())
            .filter(|text| !text.is_empty())
    }

    /// The visible text, for tests.
    #[cfg(test)]
    pub fn text(&self) -> String {
        let start = Point::new(Line(0), Column(0));
        let end = Point::new(self.term.bottommost_line(), self.term.last_column());
        self.term.bounds_to_string(start, end)
    }
}
