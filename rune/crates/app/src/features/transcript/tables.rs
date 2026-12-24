//! Tables with more columns than fit. Rune would cut off the last ones, so
//! each row becomes a list item that names every value.

use rune_markdown::{Event, Options, Parser, Tag, TagEnd};
use std::{borrow::Cow, ops::Range};

/// The least a column needs to keep most words whole.
const COLUMN: f32 = 72.0;

/// How many columns fit.
pub fn room(width: f32) -> usize {
    ((width / COLUMN) as usize).max(2)
}

struct Table {
    at: Range<usize>,
    /// The headings and then the rows, each by its cells.
    rows: Vec<Vec<Range<usize>>>,
}

/// The same text with every table of more than `room` columns written out.
pub fn fit(source: &str, room: usize) -> Cow<'_, str> {
    // Few answers have one, so look for the line under its headings first.
    let rule = |line: &str| {
        line.contains('-')
            && line.bytes().filter(|b| *b == b'|').count() >= room
            && line
                .bytes()
                .all(|b| matches!(b, b'|' | b'-' | b':' | b'>' | b' ' | b'\t' | b'\r'))
    };
    if !source.lines().any(rule) {
        return source.into();
    }
    let mut out = String::with_capacity(source.len() * 2);
    let mut done = 0;
    for table in wide(source, room) {
        out.push_str(&source[done..table.at.start]);
        list(source, &table, &mut out);
        done = table.at.end;
    }
    out.push_str(&source[done..]);
    out.into()
}

fn wide(source: &str, room: usize) -> Vec<Table> {
    // As Rune reads it.
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::TABLES_INTERRUPT_PARAGRAPH
        | Options::NO_TABLE_CELL_PADDING;
    let mut all = vec![];
    let mut open: Option<Table> = None;
    for (event, at) in Parser::new_ext(source, options).into_offset_iter() {
        match (event, &mut open) {
            (Event::Start(Tag::Table(columns)), _) if columns.len() > room => {
                open = Some(Table { at, rows: vec![] });
            }
            (Event::Start(Tag::TableHead | Tag::TableRow), Some(table)) => table.rows.push(vec![]),
            (Event::Start(Tag::TableCell), Some(table)) => {
                table
                    .rows
                    .last_mut()
                    .into_iter()
                    .for_each(|r| r.push(at.clone()));
            }
            (Event::End(TagEnd::Table), _) => all.extend(open.take()),
            _ => {}
        }
    }
    all
}

fn list(source: &str, table: &Table, out: &mut String) {
    // A table in a quote or a list goes on there.
    let whole = &source[table.at.clone()];
    let inside: String = whole
        .split_once('\n')
        .map_or("", |(_, rest)| rest)
        .chars()
        .take_while(|c| matches!(c, '>' | ' ' | '\t'))
        .collect();
    // Outside a table, a bar needs no backslash.
    let cell = |at: &Range<usize>| {
        let text = source[at.clone()].trim();
        text.strip_prefix('|')
            .unwrap_or(text)
            .trim()
            .replace("\\|", "|")
    };
    let Some((heads, rows)) = table.rows.split_first() else {
        return out.push_str(whole);
    };
    let names: Vec<String> = heads
        .iter()
        .enumerate()
        .map(|(i, head)| match cell(head) {
            name if name.is_empty() => format!("**Column {}:**", i + 1),
            // One that's formatted keeps its own look.
            name if name.contains(['*', '_', '`', '[', '<', '\\']) => format!("{name}:"),
            name => format!("**{name}:**"),
        })
        .collect();
    // The first row is still on its way.
    let none = [vec![]];
    let rows = if rows.is_empty() { &none[..] } else { rows };
    let mut first = true;
    for row in rows {
        for (i, name) in names.iter().enumerate() {
            if !std::mem::take(&mut first) {
                out.push_str(&inside);
            }
            // Few answers use this mark, so it starts a list of its own.
            out.push_str(if i == 0 { "+ " } else { "  " });
            out.push_str(name);
            if let Some(value) = row.get(i).map(cell).filter(|value| !value.is_empty()) {
                out.push(' ');
                out.push_str(&value);
            }
            // Two spaces break the line.
            out.push_str(if i + 1 < names.len() { "  \n" } else { "\n" });
        }
    }
    if !whole.ends_with('\n') {
        out.pop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_tables_name_every_value() {
        let table = "| A | `b` | |\n|---|:-:|--:|\n| 1 | x \\| y | 3 |\n| 4 | |\n";
        assert_eq!(fit(table, 3), table);
        let list = "+ **A:** 1  \n  `b`: x | y  \n  **Column 3:** 3\n\
                    + **A:** 4  \n  `b`:  \n  **Column 3:**\n";
        assert_eq!(fit(table, 2), list);
        let around = format!("Before:\n\n{table}\nAfter | that.");
        assert_eq!(fit(&around, 2), format!("Before:\n\n{list}\nAfter | that."));
    }

    #[test]
    fn a_wide_table_stays_in_its_quote_or_list() {
        assert_eq!(
            fit("> A | B | C\n> --|---|--\n> 1 | 2 | 3\n", 2),
            "> + **A:** 1  \n>   **B:** 2  \n>   **C:** 3\n"
        );
        assert_eq!(
            fit("- | A | B | C |\n  |---|---|---|\n  | 1 | 2 | 3 |", 2),
            "- + **A:** 1  \n    **B:** 2  \n    **C:** 3"
        );
    }

    #[test]
    fn only_tables_change() {
        let code = "```\n| A | B | C |\n|---|---|---|\n| 1 | 2 | 3 |\n```\n";
        assert_eq!(fit(code, 2), code);
        let begun = "| A | B | C |\n|---|---|---|";
        assert_eq!(fit(begun, 2), "+ **A:**  \n  **B:**  \n  **C:**");
    }
}
