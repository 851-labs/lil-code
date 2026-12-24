//! Tables with more columns than fit. Rune would cut off the last ones, so
//! each row becomes a small table of its own, with a heading and its value on
//! each line. Every cell is copied as it was written and is still a cell, so
//! nothing in it can mean something else than before.

use rune_kit::markdown::{Block, Dialect, parse_with};
use rune_markdown::{Event, Options, Parser, Tag, TagEnd};
use std::{borrow::Cow, ops::Range};

/// The least a column needs to keep most words whole.
const COLUMN: f32 = 72.0;

/// How many columns fit.
pub fn room(width: f32) -> usize {
    ((width / COLUMN) as usize).max(2)
}

/// The most that may be written, in bytes and lines.
pub struct Most {
    pub bytes: usize,
    pub lines: usize,
}

struct Table {
    at: Range<usize>,
    /// The headings and then the rows, each by its cells.
    rows: Vec<Vec<Range<usize>>>,
}

/// The same text with every table of more than `room` columns written out.
/// `None` when that would be longer than `most`.
pub fn fit(source: &str, room: usize, most: Most) -> Option<Cow<'_, str>> {
    // Few answers have one, so look for the line under its headings first.
    let rule = |line: &str| {
        line.contains('-')
            && line.bytes().filter(|b| *b == b'|').count() >= room
            && line
                .bytes()
                .all(|b| matches!(b, b'|' | b'-' | b':' | b'>' | b' ' | b'\t'))
    };
    if !source.split(['\n', '\r']).any(rule) {
        return Some(source.into());
    }
    let mut out = Out {
        text: String::new(),
        lines: 0,
        most,
    };
    let mut done = 0;
    let tables = wide(source, room);
    // Rune takes formulas out first, and one can look like a table.
    if source.contains(['$', '\\']) {
        let read = parse_with(source, Dialect::new().html_as_text(true));
        if count(&read, room) != tables.len() {
            return Some(source.into());
        }
    }
    for table in tables {
        out.push(&source[done..table.at.start])?;
        write(source, &table, &mut out)?;
        done = table.at.end;
    }
    out.push(&source[done..])?;
    Some(out.text.into())
}

/// How many tables that don't fit Rune finds.
fn count(blocks: &[Block], room: usize) -> usize {
    let within = |block: &Block| match block {
        Block::Table(table) => usize::from(table.align.len() > room),
        Block::Quote(inner) => count(inner, room),
        Block::List { items, .. } => items.iter().map(|item| count(item, room)).sum(),
        _ => 0,
    };
    blocks.iter().map(within).sum()
}

struct Out {
    text: String,
    lines: usize,
    most: Most,
}

impl Out {
    /// `None` once it's too long, so a long heading isn't copied for every row
    /// first.
    fn push(&mut self, text: &str) -> Option<()> {
        self.lines += text.bytes().filter(|b| *b == b'\n').count();
        self.text.push_str(text);
        (self.text.len() <= self.most.bytes && self.lines <= self.most.lines).then_some(())
    }
}

fn options() -> Options {
    // As Rune reads it.
    Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::TABLES_INTERRUPT_PARAGRAPH
        | Options::NO_TABLE_CELL_PADDING
}

fn wide(source: &str, room: usize) -> Vec<Table> {
    let mut all = vec![];
    let mut open: Option<Table> = None;
    for (event, at) in Parser::new_ext(source, options()).into_offset_iter() {
        match (event, &mut open) {
            (Event::Start(Tag::Table(columns)), _) if columns.len() > room => {
                open = Some(Table { at, rows: vec![] });
            }
            (Event::Start(Tag::TableHead | Tag::TableRow), Some(table)) => table.rows.push(vec![]),
            (Event::Start(Tag::TableCell), Some(table)) => {
                if let Some(row) = table.rows.last_mut() {
                    row.push(at);
                }
            }
            (Event::End(TagEnd::Table), _) => all.extend(open.take()),
            _ => {}
        }
    }
    all
}

fn write(source: &str, table: &Table, out: &mut Out) -> Option<()> {
    // A table in a quote or a list goes on there.
    let whole = &source[table.at.clone()];
    let inside = whole.split_once(['\n', '\r']).map_or("", |(_, rest)| rest);
    let inside = inside.trim_start_matches('\n');
    let words = inside.trim_start_matches(['>', ' ', '\t']);
    let inside = &inside[..inside.len() - words.len()];
    let cell = |row: &[Range<usize>], i: usize| {
        let text = row.get(i).map_or("", |at| source[at.clone()].trim());
        text.strip_prefix('|').unwrap_or(text).trim()
    };
    let Some((heads, rows)) = table.rows.split_first() else {
        return out.push(whole);
    };
    // The first row is still on its way.
    let none = [vec![]];
    let rows = if rows.is_empty() { &none[..] } else { rows };
    for (at, row) in rows.iter().enumerate() {
        if at > 0 {
            out.push(inside.trim_end())?;
            out.push("\n")?;
            out.push(inside)?;
        }
        for i in 0..heads.len() {
            if i > 0 {
                out.push(inside)?;
            }
            for part in ["| ", cell(heads, i), " | ", cell(row, i), " |\n"] {
                out.push(part)?;
            }
            if i == 0 {
                out.push(inside)?;
                out.push("|---|---|\n")?;
            }
        }
    }
    if !whole.ends_with(['\n', '\r']) {
        out.text.pop();
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MOST: Most = Most {
        bytes: 1 << 20,
        lines: 4000,
    };

    fn fit(source: &str, room: usize) -> Cow<'_, str> {
        super::fit(source, room, MOST).unwrap()
    }

    /// Every cell with what it says and does, and whatever isn't in a cell.
    fn seen(source: &str) -> (Vec<String>, String) {
        let (mut cells, mut open, mut rest) = (vec![], None::<String>, String::new());
        for event in Parser::new_ext(source, options()) {
            match event {
                Event::Start(Tag::TableCell) => open = Some(String::new()),
                Event::End(TagEnd::TableCell) => cells.extend(open.take()),
                Event::Start(Tag::Table(_) | Tag::TableHead | Tag::TableRow)
                | Event::End(TagEnd::Table | TagEnd::TableHead | TagEnd::TableRow) => {}
                other => open
                    .as_mut()
                    .unwrap_or(&mut rest)
                    .push_str(&format!("{other:?}")),
            }
        }
        (cells, rest)
    }

    #[test]
    fn wide_tables_name_every_value() {
        let table = "| A | `b` | |\n|---|:-:|--:|\n| 1 | x \\| y | 3 |\n| 4 | |\n";
        assert_eq!(fit(table, 3), table);
        let out = "| A | 1 |\n|---|---|\n| `b` | x \\| y |\n|  | 3 |\n\n\
                   | A | 4 |\n|---|---|\n| `b` |  |\n|  |  |\n";
        assert_eq!(fit(table, 2), out);
        let around = format!("Before:\n\n{table}\nAfter | that.");
        assert_eq!(fit(&around, 2), format!("Before:\n\n{out}\nAfter | that."));
        let old = table.replace('\n', "\r");
        assert_eq!(seen(&fit(&old, 2)), seen(out));
    }

    #[test]
    fn a_wide_table_stays_in_its_quote_or_list() {
        assert_eq!(
            fit("> A | B | C\n> --|---|--\n> 1 | 2 | 3\n> 4 | 5 | 6\n", 2),
            "> | A | 1 |\n> |---|---|\n> | B | 2 |\n> | C | 3 |\n>\n\
             > | A | 4 |\n> |---|---|\n> | B | 5 |\n> | C | 6 |\n"
        );
        assert_eq!(
            fit("- | A | B | C |\n  |---|---|---|\n  | 1 | 2 | 3 |", 2),
            "- | A | 1 |\n  |---|---|\n  | B | 2 |\n  | C | 3 |"
        );
    }

    #[test]
    fn only_tables_change() {
        let code = "```\n| A | B | C |\n|---|---|---|\n| 1 | 2 | 3 |\n```\n";
        assert_eq!(fit(code, 2), code);
        let begun = "| A | B | C |\n|---|---|---|";
        assert_eq!(fit(begun, 2), "| A |  |\n|---|---|\n| B |  |\n| C |  |");
        // The rule may be further in than the rest.
        let around = |table: &str| format!("- one\n\n{table}\n    code *x*\n\n+ two\n");
        let table = "| A | B | C |\n   |---|---|---|\n| 1 | 2 | 3 |\n| 4 | 5 | 6 |\n";
        let (cells, rest) = seen(&fit(&around(table), 2));
        assert_eq!(cells.len(), 12);
        assert_eq!(rest, seen(&around(table)).1);
    }

    /// Marks in one cell never act on another, or on the rest of the answer.
    #[test]
    fn cells_say_what_they_said() {
        let marks = [
            "1",
            "*",
            "*.rs",
            "src/*",
            "_a",
            "a_",
            "`",
            "it`s",
            "~5",
            "3~",
            "[",
            "[ok",
            "](x)",
            "see](https://a.b)",
            "[a]",
            "[a]: b",
            "[x] Done",
            "<",
            ">",
            "<!--",
            "-->",
            "<b>",
            "</b>",
            "<div>",
            "# `a`",
            "- `a`",
            "1. `a`",
            "> `a`",
            "\\\\",
            "C:\\",
            "&amp;",
            "!",
            "![a](b)",
            "https://a.b/c",
            "$a$",
            "---",
            ":-:",
            "===",
            "+",
            "**",
            "```",
            "~~~",
            "",
            "x \\| y",
            "`x \\| y`",
            "| ",
        ];
        for a in marks {
            for b in marks {
                for (x, y) in [(0, 1), (0, 3), (3, 4), (3, 5), (1, 4), (3, 6)] {
                    let mut cells = ["h", "i", "j", "1", "2", "3", "4", "5", "6"];
                    (cells[x], cells[y]) = (a, b);
                    let line = |row: &[&str]| format!("| {} |\n", row.join(" | "));
                    let rows: String = cells[3..].chunks(3).map(line).collect();
                    let text = format!(
                        "See [a] and *b\n\n{}|---|---|---|\n{rows}\n[a]: https://good.example\n",
                        line(&cells[..3])
                    );
                    let ((then, rest), (now, others)) = (seen(&text), seen(&fit(&text, 2)));
                    assert_eq!(others, rest, "{text}");
                    // A bar without a backslash moves the rest along.
                    if then.len() == 9 {
                        for (at, value) in then[3..].iter().enumerate() {
                            let pair = at * 2;
                            assert_eq!(now[pair], then[at % 3], "{text}");
                            assert_eq!(now[pair + 1], *value, "{text}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn it_stops_before_it_gets_too_long() {
        let head = "h".repeat(300_000);
        let long = format!(
            "| {head} | B | C |\n|---|---|---|\n{}",
            "| 1 |\n".repeat(3000)
        );
        assert!(super::fit(&long, 2, MOST).is_none());
        let many = "| 1 | 2 | 3 |\n".repeat(1500);
        let many = format!("| A | B | C |\n|---|---|---|\n{many}");
        assert!(super::fit(&many, 2, MOST).is_none());
        assert!(super::fit(&many, 3, MOST).is_some());
    }
}
