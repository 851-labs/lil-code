//! Turn the emulator's grid into rows that Rune draws.

use super::{
    lines,
    screen::{Screen, Size},
};
use alacritty_terminal::{
    grid::Dimensions,
    index::{Column, Line, Point},
    selection::SelectionRange,
    term::{
        TermMode,
        cell::{Cell, Flags},
        color::Colors,
    },
    vte::ansi::{Color as Code, CursorShape, NamedColor, Rgb},
};
use rune::{Color, GridRow, Shape, Span, TextDecoration, TextStyle};
use rune_kit::Kit;
use std::{
    cell::RefCell,
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    rc::Rc,
};

const BOLD: f32 = 700.0;

/// The contrast that small text needs.
const READABLE: f32 = 4.5;

fn contrast(a: Color, b: Color) -> f32 {
    let (a, b) = (a.luminance() + 0.05, b.luminance() + 0.05);
    a.max(b) / a.min(b)
}

/// Fainter, as far as it stays readable.
fn dim(fore: Color, back: Color) -> Color {
    let steps = [0.4, 0.3, 0.2, 0.1];
    let mut all = steps.into_iter().map(|part| fore.mix(back, part));
    all.find(|color| contrast(*color, back) >= READABLE)
        .unwrap_or(fore)
}

/// The same color, lighter or darker where it can't be read on `back`. Programs
/// don't know the theme, or what's behind their words. Exactly the same color
/// is how they hide something, so that stays.
fn readable(fore: Color, back: Color) -> Color {
    if fore == back || contrast(fore, back) >= READABLE {
        return fore;
    }
    let (black, white) = (Color::srgb(0), Color::srgb(0xffffff));
    let end = if contrast(black, back) > contrast(white, back) {
        black
    } else {
        white
    };
    let steps = [0.2, 0.4, 0.6, 0.8];
    let mut all = steps.into_iter().map(|part| fore.mix(end, part));
    all.find(|color| contrast(*color, back) >= READABLE)
        .unwrap_or(end)
}

/// The sixteen colors programs name. The kit has no equivalents, and each
/// must stay readable on the terminal's background.
const DARK: [u32; 16] = [
    0x3b3b40, 0xf2777a, 0x8fc97a, 0xe6c36a, 0x7aa7f0, 0xc99bec, 0x6cc5cf, 0xd0d0d4, //
    0x85858d, 0xff9a9c, 0xb0e09c, 0xf5d98c, 0x9fc1ff, 0xdcb8fa, 0x93dde5, 0xffffff,
];
const LIGHT: [u32; 16] = [
    0x26262a, 0xb3261e, 0x2f7031, 0x7d5700, 0x2456b8, 0x7f39b0, 0x0f6a75, 0x6a6a70, //
    0x55555c, 0xc9352c, 0x357837, 0x8f6500, 0x3067d0, 0x9148c6, 0x16737e, 0x707076,
];

/// Everything outside the emulator that changes how a row looks.
#[derive(Clone)]
pub struct Look {
    pub style: TextStyle,
    pub cell: (f32, f32),
    pub px: f32,
    dark: bool,
    pub back: Color,
    fore: Color,
    caret: Color,
    selection: Color,
}

impl Look {
    pub fn new(k: &Kit, scale: f32) -> Self {
        let scale = if scale > 0.0 { scale } else { 1.0 };
        let mut style = k.ty.mono;
        style.tracking = 0.0;
        // A ligature would draw several cells as one.
        style.features = "'calt' 0, 'liga' 0";
        let advance = rune::text::advance("MMMMMMMMMM", style) / 10.0;
        let advance = if advance > 1.0 {
            advance
        } else {
            style.size * 0.6
        };
        // Whole device pixels keep every column aligned.
        let wide = (advance * scale).round().max(1.0) / scale;
        let tall = (style.size * 1.35 * scale).round().max(1.0) / scale;
        Self {
            style: style.tracking(wide - advance).lh(tall),
            cell: (wide, tall),
            px: 1.0 / scale,
            dark: k.dark,
            back: k.c.bg_deep,
            fore: k.c.text_base,
            caret: k.c.text_accent,
            selection: k.c.bg_accent.alpha(if k.dark { 0.4 } else { 0.25 }),
        }
    }

    /// The largest grid that fits, within what the server accepts.
    pub fn fit(&self, w: f32, h: f32) -> Option<Size> {
        let count = |space: f32, cell: f32| (space / cell).floor().clamp(0.0, 1000.0) as u16;
        let (columns, rows) = (count(w, self.cell.0), count(h, self.cell.1));
        // A panel that is still opening isn't a size to tell a program about.
        (columns >= 2 && rows >= 1).then_some(Size { columns, rows })
    }

    fn color(&self, code: Code, colors: &Colors) -> Color {
        let set = |index: usize| colors[index].map(|Rgb { r, g, b }| Color::srgb_u8(r, g, b));
        match code {
            Code::Spec(Rgb { r, g, b }) => Color::srgb_u8(r, g, b),
            Code::Indexed(index) => {
                set(usize::from(index)).unwrap_or_else(|| indexed(index, self.dark))
            }
            Code::Named(name) => set(name as usize).unwrap_or_else(|| match name {
                NamedColor::Foreground | NamedColor::BrightForeground => self.fore,
                NamedColor::Background => self.back,
                NamedColor::Cursor => self.caret,
                NamedColor::DimForeground => dim(self.fore, self.back),
                name if (name as usize) < 16 => indexed(name as u8, self.dark),
                name => {
                    let dim = (name as usize).saturating_sub(NamedColor::DimBlack as usize);
                    self::dim(indexed(dim.min(7) as u8, self.dark), self.back)
                }
            }),
        }
    }
}

/// xterm's 256 colors.
pub fn indexed(index: u8, dark: bool) -> Color {
    match index {
        0..=15 => Color::srgb(if dark { DARK } else { LIGHT }[usize::from(index)]),
        16..=231 => {
            let level = |step: u8| if step == 0 { 0 } else { 55 + step * 40 };
            let cube = index - 16;
            Color::srgb_u8(level(cube / 36), level(cube / 6 % 6), level(cube % 6))
        }
        232..=255 => {
            let gray = 8 + (index - 232) * 10;
            Color::srgb_u8(gray, gray, gray)
        }
    }
}

/// Rows from the last picture, so an unchanged one keeps its shaped text.
#[derive(Default)]
pub struct Cache(RefCell<HashMap<u64, Rc<GridRow>>>);

#[derive(Clone, Copy, PartialEq)]
struct Caret {
    column: usize,
    shape: CursorShape,
}

/// The visible rows, and the caret's cell when it's on screen.
pub fn rows(screen: &Screen, look: &Look, focused: bool) -> (Vec<Rc<GridRow>>, Option<(u16, u16)>) {
    let term = &screen.term;
    let grid = term.grid();
    let offset = screen.offset() as i32;
    let selected = term.selection.as_ref().and_then(|s| s.to_range(term));
    let point = grid.cursor.point;
    let caret_row = point.line.0 + offset;
    let shape = match term.cursor_style().shape {
        _ if !screen.mode().contains(TermMode::SHOW_CURSOR) => CursorShape::Hidden,
        CursorShape::Hidden => CursorShape::Hidden,
        _ if !focused => CursorShape::HollowBlock,
        shape => shape,
    };
    let mut old = screen.rows.0.borrow_mut();
    let mut fresh = HashMap::with_capacity(term.screen_lines());
    let mut out = Vec::with_capacity(term.screen_lines());
    for row in 0..term.screen_lines() as i32 {
        let line = Line(row - offset);
        let caret = (row == caret_row && shape != CursorShape::Hidden).then_some(Caret {
            column: point.column.0,
            shape,
        });
        let cells = &grid[line][..];
        let span = columns(selected.as_ref(), line, term.columns());
        let key = fingerprint(cells, caret, span, look, term.colors());
        let drawn = fresh
            .entry(key)
            .or_insert_with(|| {
                old.remove(&key)
                    .unwrap_or_else(|| Rc::new(build(cells, caret, span, look, term.colors())))
            })
            .clone();
        out.push(drawn);
    }
    *old = fresh;
    let shown =
        shape != CursorShape::Hidden && (0..term.screen_lines() as i32).contains(&caret_row);
    let caret = shown.then_some((point.column.0 as u16, caret_row as u16));
    (out, caret)
}

/// The selected columns of a line, end excluded.
fn columns(range: Option<&SelectionRange>, line: Line, count: usize) -> Option<(u16, u16)> {
    let range = range?;
    if line < range.start.line || line > range.end.line {
        return None;
    }
    let inside = |column: usize| range.contains(Point::new(line, Column(column)));
    let first = (0..count).find(|column| inside(*column))?;
    let last = (first..count).rfind(|column| inside(*column))?;
    Some((first as u16, last as u16 + 1))
}

/// The marks on a cell's letter. Output can pile up millions, and no script
/// needs more than a few.
fn marks(cell: &Cell) -> &[char] {
    let all = cell.zerowidth().unwrap_or_default();
    &all[..all.len().min(16)]
}

fn fingerprint(
    cells: &[Cell],
    caret: Option<Caret>,
    span: Option<(u16, u16)>,
    look: &Look,
    colors: &Colors,
) -> u64 {
    let mut hash = DefaultHasher::new();
    let color = |code: Code, hash: &mut DefaultHasher| match code {
        Code::Named(name) => {
            (0u8, name as usize).hash(hash);
            colors[name as usize].map(|c| (c.r, c.g, c.b)).hash(hash);
        }
        Code::Indexed(index) => {
            (1u8, index).hash(hash);
            colors[usize::from(index)]
                .map(|c| (c.r, c.g, c.b))
                .hash(hash);
        }
        Code::Spec(c) => (2u8, c.r, c.g, c.b).hash(hash),
    };
    for cell in cells {
        (cell.c, cell.flags).hash(&mut hash);
        color(cell.fg, &mut hash);
        color(cell.bg, &mut hash);
        marks(cell).hash(&mut hash);
        if let Some(line) = cell.underline_color() {
            color(line, &mut hash);
        }
    }
    span.hash(&mut hash);
    caret
        .map(|caret| (caret.column, caret.shape as u8))
        .hash(&mut hash);
    look.dark.hash(&mut hash);
    look.style.hash(&mut hash);
    rune::text::font_epoch().hash(&mut hash);
    look.px.to_bits().hash(&mut hash);
    hash.finish()
}

/// Letters every monospace face draws one cell wide. Anything else is pinned
/// to its column, so a fallback font can't shift the rest of the line.
fn in_line(letter: char) -> bool {
    letter.is_ascii_graphic() || letter == ' ' || ('\u{a1}'..='\u{24f}').contains(&letter)
}

fn build(
    cells: &[Cell],
    caret: Option<Caret>,
    selected: Option<(u16, u16)>,
    look: &Look,
    colors: &Colors,
) -> GridRow {
    let spacer = Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER;
    let marked = Flags::ALL_UNDERLINES | Flags::STRIKEOUT;
    let block =
        |column: usize| caret.is_some_and(|c| c.shape == CursorShape::Block && c.column == column);
    let used = cells
        .iter()
        .rposition(|cell| cell.c != ' ' || cell.flags.intersects(marked))
        .map_or(0, |last| last + 1);

    let (mut text, mut spans) = (String::with_capacity(used), Vec::<Span>::new());
    let mut fills: Vec<(u16, u16, Color)> = vec![];
    let mut pinned = vec![];
    let mut decorations = vec![];
    let mut shape = Shape::new();
    let mut art = false;
    let mut known = None;
    for (column, cell) in cells.iter().enumerate() {
        let at = column as u16;
        // A wide character's second cell takes the first one's look.
        let inverse = cell.flags.contains(Flags::INVERSE);
        let mut fore = look.color(cell.fg, colors);
        let mut back = look.color(cell.bg, colors);
        if inverse {
            std::mem::swap(&mut fore, &mut back);
        }
        if cell.flags.contains(Flags::DIM) {
            fore = dim(fore, back);
        }
        let under = block(column)
            || (cell.flags.contains(Flags::WIDE_CHAR_SPACER) && column > 0 && block(column - 1));
        if under {
            back = colors[NamedColor::Cursor as usize]
                .map_or(look.caret, |Rgb { r, g, b }| Color::srgb_u8(r, g, b));
            fore = look.back;
        }
        // Shapes keep their exact color, since pictures are made of them.
        let exact = fore;
        let tinted = selected.is_some_and(|(start, end)| (start..end).contains(&at));
        fore = match known {
            Some((like, color)) if like == (fore, back, tinted) => color,
            // Hidden words stay hidden when they're selected.
            _ if fore == back => fore,
            _ if tinted => readable(fore, rune_kit::over(look.selection, back)),
            _ => readable(fore, back),
        };
        known = Some(((exact, back, tinted), fore));
        if under || inverse || cell.bg != Code::Named(NamedColor::Background) {
            match fills.last_mut() {
                Some((_, end, color)) if *end == at && *color == back => *end = at + 1,
                _ => fills.push((at, at + 1, back)),
            }
        }
        if column >= used {
            continue;
        }

        let hidden = cell.flags.contains(Flags::HIDDEN);
        let from = text.len();
        let plain = in_line(cell.c) && marks(cell).is_empty();
        if hidden || cell.flags.intersects(spacer) || cell.c.is_control() {
            text.push(' ');
        } else if plain && !cell.flags.contains(Flags::WIDE_CHAR) {
            text.push(cell.c);
        } else {
            text.push(' ');
            let place = lines::Cell {
                x: column as f32 * look.cell.0,
                w: look.cell.0,
                h: look.cell.1,
                px: look.px,
                color: exact,
            };
            if lines::draw(&mut shape, cell.c, &place).is_some() {
                art = true;
            } else {
                let mut glyph = String::from(cell.c);
                glyph.extend(marks(cell));
                let mut style = look.style.tracking(0.0);
                if cell.flags.contains(Flags::BOLD) {
                    style.weight = BOLD;
                }
                style.italic = cell.flags.contains(Flags::ITALIC);
                let wide = if cell.flags.contains(Flags::WIDE_CHAR) {
                    2
                } else {
                    1
                };
                // The arrows between a prompt's parts match the parts.
                let arrow = ('\u{e0b0}'..='\u{e0d7}').contains(&cell.c);
                pinned.push((at, wide, glyph, style, if arrow { exact } else { fore }));
            }
        }
        let to = text.len();
        let bold = cell.flags.contains(Flags::BOLD).then_some(BOLD);
        let italic = cell.flags.contains(Flags::ITALIC);
        match spans.last_mut() {
            Some(last)
                if last.color == Some(fore) && last.weight == bold && last.italic == italic =>
            {
                last.end = to as u32;
            }
            _ => {
                let mut span = Span::new(from, to).color(fore);
                (span.weight, span.italic) = (bold, italic);
                spans.push(span);
            }
        }
        let line = cell
            .underline_color()
            .map_or(fore, |code| look.color(code, colors));
        let underline = TextDecoration::underline(from..to).color(line);
        let kinds = [
            (Flags::UNDERLINE, underline),
            (Flags::DOUBLE_UNDERLINE, underline.double()),
            (Flags::UNDERCURL, underline.wavy()),
            (Flags::DOTTED_UNDERLINE, underline.dotted()),
            (Flags::DASHED_UNDERLINE, underline.dashed()),
            (
                Flags::STRIKEOUT,
                TextDecoration::strikethrough(from..to).color(fore),
            ),
        ];
        for (flag, decoration) in kinds {
            if cell.flags.contains(flag) {
                join(&mut decorations, flag, decoration, line);
            }
        }
    }

    if let Some(caret) = caret {
        let wide = cells
            .get(caret.column)
            .is_some_and(|cell| cell.flags.contains(Flags::WIDE_CHAR));
        let x = caret.column as f32 * look.cell.0;
        let w = look.cell.0 * if wide { 2.0 } else { 1.0 };
        let (h, thin) = (look.cell.1, (1.5 / look.px).round() * look.px);
        let rects: &[[f32; 4]] = &match caret.shape {
            CursorShape::Underline => vec![[x, h - thin, w, thin]],
            CursorShape::Beam => vec![[x, 0.0, thin, h]],
            CursorShape::HollowBlock => {
                let t = look.px.max(1.0);
                vec![
                    [x, 0.0, w, t],
                    [x, h - t, w, t],
                    [x, t, t, h - 2.0 * t],
                    [x + w - t, t, t, h - 2.0 * t],
                ]
            }
            CursorShape::Block | CursorShape::Hidden => vec![],
        };
        for rect in rects {
            shape = shape.rect(*rect, look.caret);
            art = true;
        }
    }

    let wraps = cells
        .last()
        .is_some_and(|cell| cell.flags.contains(Flags::WRAPLINE));
    let mut row = GridRow::new(text, spans, look.style)
        .byte_order(true)
        .wraps(wraps)
        .text_decorations(decorations.into_iter().map(|(_, _, decoration)| decoration));
    for (start, end, color) in fills {
        row = row.fill(start, end, color);
    }
    if let Some((start, end)) = selected {
        row = row.fill(start, end, look.selection);
    }
    for (column, wide, glyph, style, color) in pinned {
        row = row.cell(column, wide, glyph, style, color);
    }
    if art { row.shape(shape) } else { row }
}

/// Extend the last decoration when it's the same, so a dashed or wavy line
/// runs on instead of restarting in every cell.
fn join(
    list: &mut Vec<(Flags, Color, TextDecoration)>,
    flag: Flags,
    next: TextDecoration,
    color: Color,
) {
    let same = list
        .iter_mut()
        .rev()
        .find(|(kind, _, last)| *kind == flag && last.end == next.start);
    match same {
        Some((_, old, last)) if *old == color => last.end = next.end,
        _ => list.push((flag, color, next)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_color_can_be_read() {
        for dark in [true, false] {
            let look = Look::new(&Kit::neutral(dark), 2.0);
            // Black on black, and white on white, are what a program asks for.
            let own = if dark { 0 } else { 15 };
            for index in (0..16).filter(|index| *index != own) {
                let color = indexed(index, dark);
                assert!(contrast(color, look.back) >= READABLE, "{dark} {index}");
            }
            assert!(contrast(dim(look.fore, look.back), look.back) >= READABLE);
        }
    }

    #[test]
    fn words_on_any_color_can_be_read() {
        use crate::features::terminal::{Size, screen::Screen};
        let draw = |code: &str, letter: char, look: &Look| {
            let size = Size {
                columns: 9,
                rows: 2,
            };
            let mut screen = Screen::new(size);
            screen.feed(format!("\x1b[{code}m{letter}").as_bytes(), false);
            let row = &rows(&screen, look, false).0[0];
            let back = row.fills.first().map_or(look.back, |fill| fill.color);
            (row.spans()[0].color.unwrap(), back)
        };
        for dark in [true, false] {
            let look = Look::new(&Kit::neutral(dark), 2.0);
            for code in [
                "37;41",
                "97;41",
                "1;97;41",
                "97;44",
                "37;42",
                "30;42",
                "30;43",
                "39;41",
                "37;40",
                "7;31",
                "2;37;41",
                "38;5;236",
                "38;5;231",
                "38;2;250;250;200",
                "30",
                "97",
            ] {
                let (fore, back) = draw(code, 'X', &look);
                assert!(contrast(fore, back) >= READABLE, "{code} dark {dark}");
            }
            // What a program hides stays hidden.
            let (fore, back) = draw("31;41", 'X', &look);
            assert!(fore == back);
        }
    }

    #[test]
    fn selected_words_can_be_read() {
        use crate::features::terminal::{Size, screen::Screen};
        for dark in [true, false] {
            let look = Look::new(&Kit::neutral(dark), 2.0);
            for ink in (30..38).chain(90..98) {
                for paper in ["", ";41", ";42", ";47"] {
                    let mut screen = Screen::new(Size {
                        columns: 9,
                        rows: 2,
                    });
                    screen.feed(format!("\x1b[{ink}{paper}mXX").as_bytes(), false);
                    screen.select_all();
                    let row = &rows(&screen, &look, false).0[0];
                    let back = match &row.fills[..] {
                        [own, .., tint] => rune_kit::over(tint.color, own.color),
                        [tint] => rune_kit::over(tint.color, look.back),
                        [] => panic!("nothing is selected"),
                    };
                    let fore = row.spans()[0].color.unwrap();
                    let hidden = ink < 38 && paper == format!(";{}", ink + 10);
                    assert!(
                        hidden || contrast(fore, back) >= READABLE - 0.01,
                        "{ink}{paper} dark {dark}: {}",
                        contrast(fore, back)
                    );
                }
            }
        }
    }
}
