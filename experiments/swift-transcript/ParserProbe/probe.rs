// Native parser experiment only. No Swift candidate links either engine.
use rune_markdown::{CodeBlockKind, Event, Options, Parser, Tag};
use std::hint::black_box;
use std::io::{self, BufRead, Read, Write};
use std::time::Instant;

#[repr(C)]
#[derive(Clone, Copy)]
struct Stats {
    events: u64,
    inlines: u64,
    text_bytes: u64,
    digest: u64,
    audit: u64,
}

impl Stats {
    fn new(audit: bool) -> Self {
        Self {
            events: 0,
            inlines: 0,
            text_bytes: 0,
            digest: 14695981039346656037,
            audit: u64::from(audit),
        }
    }

    fn counts(self) -> [u64; 3] {
        [self.events, self.inlines, self.text_bytes]
    }

    // Untimed diagnostic projection shared with sink.c.
    fn mix(&mut self, word: u64) {
        self.digest = (self.digest ^ word).wrapping_mul(1099511628211);
    }

    fn mark(&mut self, kind: u8) {
        self.mix(256 + u64::from(kind));
    }
    fn bytes(&mut self, text: &str) {
        for b in text.bytes() {
            self.mix(b.into());
        }
    }

    fn attribute(&mut self, text: &str) {
        self.bytes(text);
        self.mark(b'|');
    }

    fn project(&mut self, event: &Event) {
        match event {
            Event::Start(tag) => match tag {
                Tag::Paragraph => self.mark(b'P'),
                Tag::BlockQuote(_) => self.mark(b'>'),
                Tag::List(None) => self.mark(b'-'),
                Tag::List(Some(n)) => {
                    self.mark(b'1');
                    self.mix(*n);
                }
                Tag::Item => self.mark(b'+'),
                Tag::Heading { level, .. } => {
                    self.mark(b'#');
                    self.mix(*level as u64);
                }
                Tag::CodeBlock(CodeBlockKind::Indented) => self.mark(b'I'),
                Tag::CodeBlock(CodeBlockKind::Fenced(info)) => {
                    self.mark(b'F');
                    self.attribute(info);
                }
                Tag::HtmlBlock => self.mark(b'H'),
                Tag::Table(_) => self.mark(b'T'),
                Tag::TableHead | Tag::TableRow => self.mark(b'r'),
                Tag::TableCell => self.mark(b'c'),
                Tag::Emphasis => self.mark(b'e'),
                Tag::Strong => self.mark(b's'),
                Tag::Strikethrough => self.mark(b'~'),
                Tag::Link {
                    dest_url, title, ..
                }
                | Tag::Image {
                    dest_url, title, ..
                } => {
                    self.mark(if matches!(tag, Tag::Link { .. }) {
                        b'a'
                    } else {
                        b'i'
                    });
                    self.attribute(dest_url);
                    self.attribute(title);
                }
                Tag::FootnoteDefinition(_) => unreachable!("footnotes disabled"),
            },
            Event::End(_) => self.mark(b'/'),
            Event::Rule => self.mark(b'R'),
            Event::SoftBreak => self.mark(b'b'),
            Event::HardBreak => self.mark(b'B'),
            Event::TaskListMarker(done) => self.mark(if *done { b'x' } else { b'0' }),
            Event::Code(text) => {
                self.mark(b'k');
                self.bytes(text);
                self.mark(b'/');
            }
            Event::InlineHtml(text) => {
                self.mark(b'h');
                self.bytes(text);
                self.mark(b'/');
            }
            Event::Text(text) | Event::Html(text) => self.bytes(text),
            _ => unreachable!("math and footnotes disabled"),
        }
    }
}

unsafe extern "C" {
    fn consume_md4c(src: *const u8, size: u32, out: *mut Stats) -> i32;
}

#[inline(never)]
fn md4c(source: &str, audit: bool) -> Stats {
    let mut result = Stats::new(audit);
    let len = u32::try_from(source.len()).unwrap();
    // The local wrapper uses the supplied UTF-8 bytes synchronously, writing
    // only to the shared repr(C) Stats. No pointers survive the call.
    let status = unsafe { consume_md4c(source.as_ptr(), len, &mut result) };
    assert_eq!(status, 0);
    result
}

#[inline(never)]
fn rune(source: &str, audit: bool) -> Stats {
    let mut result = Stats::new(audit);
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_AUTOLINKS;
    for event in Parser::new_ext(source, options) {
        result.events += 1;
        match &event {
            Event::Start(
                Tag::Emphasis
                | Tag::Strong
                | Tag::Strikethrough
                | Tag::Link { .. }
                | Tag::Image { .. },
            ) => result.inlines += 1,
            Event::Code(text) | Event::InlineHtml(text) => {
                result.inlines += 1;
                result.text_bytes += text.len() as u64;
            }
            Event::Text(text) | Event::Html(text) => result.text_bytes += text.len() as u64,
            _ => (),
        }
        if audit {
            result.project(&event);
        }
    }
    result
}

struct Case {
    id: String,
    group: String,
    source: String,
    c: Stats,
    rust: Stats,
    projection: &'static str,
}

fn inputs() -> Vec<Case> {
    let mut input = io::stdin().lock();
    let mut rows = Vec::new();
    loop {
        let mut line = String::new();
        if input.read_line(&mut line).unwrap() == 0 {
            break;
        }
        let mut fields = line.trim_end().split('\t');
        let id = fields.next().unwrap().to_owned();
        let group = fields.next().unwrap().to_owned();
        let mut bytes = vec![0; fields.next().unwrap().parse().unwrap()];
        input.read_exact(&mut bytes).unwrap();
        let source = String::from_utf8(bytes).unwrap();
        let c = md4c(&source, true);
        let rust = rune(&source, true);
        // This extra untimed diagnostic never changes either measured input.
        let projection = if c.digest == rust.digest {
            "matched"
        } else if c.text_bytes == rust.text_bytes + 1
            && !source.ends_with(['\r', '\n'])
            && rune(&format!("{source}\n"), true).digest == c.digest
        {
            "rune_plus_lf"
        } else {
            "different"
        };
        rows.push(Case {
            id,
            group,
            source,
            c,
            rust,
            projection,
        });
    }
    rows
}

type Engine = fn(&str, bool) -> Stats;

fn timed(engine: Engine, text: &str, reference: Stats) -> u128 {
    let start = Instant::now();
    let stats = black_box(engine(black_box(text), false));
    let elapsed = start.elapsed().as_nanos();
    assert_eq!(stats.counts(), reference.counts());
    elapsed
}

fn main() {
    let rounds: i32 = std::env::args().nth(1).unwrap().parse().unwrap();
    let rows = inputs();
    assert_eq!(rows.len(), 1481);
    // Sanity checks for the common projection and the intentional HTML difference.
    let test = "A **strong** [link](url), *em*, ~~old~~ and `x`.";
    let left = md4c(test, true);
    let right = rune(test, true);
    assert_eq!(left.inlines, 5);
    assert_eq!(right.inlines, 5);
    assert_eq!(left.digest, right.digest);
    assert_ne!(
        md4c("<b>raw</b>", true).digest,
        rune("<b>raw</b>", true).digest
    );
    let mut timings = Vec::with_capacity(rows.len() * rounds as usize);
    for round in -5..rounds {
        for (index, row) in rows.iter().enumerate() {
            let first = (index as i32 + round) & 1 == 0;
            let (c, rust);
            if first {
                c = timed(md4c, &row.source, row.c);
                rust = timed(rune, &row.source, row.rust);
            } else {
                rust = timed(rune, &row.source, row.rust);
                c = timed(md4c, &row.source, row.c);
            }
            if round >= 0 {
                timings.push((round, index, first, c, rust));
            }
        }
    }
    let mut out = io::BufWriter::new(io::stdout().lock());
    writeln!(out, "round,id,group,bytes,first,md4c_ns,rune_ns,md4c_events,rune_events,md4c_inlines,rune_inlines,md4c_text_bytes,rune_text_bytes,md4c_digest,rune_digest,projection").unwrap();
    for (round, index, first, c_ns, rust_ns) in timings {
        let row = &rows[index];
        let (c, rust) = (row.c, row.rust);
        writeln!(
            out,
            "{round},{},{},{},{},{c_ns},{rust_ns},{},{},{},{},{},{},{:016x},{:016x},{}",
            row.id,
            row.group,
            row.source.len(),
            if first { "md4c" } else { "rune" },
            c.events,
            rust.events,
            c.inlines,
            rust.inlines,
            c.text_bytes,
            rust.text_bytes,
            c.digest,
            rust.digest,
            row.projection
        )
        .unwrap();
    }
    out.flush().unwrap();
}
