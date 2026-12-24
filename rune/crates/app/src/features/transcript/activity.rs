//! What the agent did in a turn: its plan and the tools it used. Events are
//! replayed in order each time, and tools are matched by their ID.

use super::{State, chat::Chat, load};
use crate::{App, ui};
use lil_rune_core::{
    Failure,
    model::{Activity, Interaction, Kept},
    protocol::{
        InteractionEvent, PlanStatus, PlanStep, Question, QuestionAnswer, QuestionField, ToolKind,
        ToolOutcome, ToolProgress,
    },
};
use rune::{Color, El, Icon, col, icon, row, text};
use rune_kit::{ButtonVariant, Collapsible, Kit, Spinner, glyphs};
use serde_json::Value;

/// More steps than this start folded once the turn is over.
const FOLD: usize = 6;

/// The latest read of one turn's events.
#[derive(Default)]
pub struct Recorded {
    pub seq: i64,
    pub entries: Vec<Entry>,
    /// Waiting for an answer. Kept whole when it's unfamiliar.
    pub pending: Option<Kept<Question>>,
    pub failure: Option<Failure>,
}

pub enum Entry {
    Plan {
        explanation: Option<String>,
        steps: Vec<PlanStep>,
    },
    Tool(Tool),
    Answered(Vec<QuestionField>, Vec<QuestionAnswer>),
    Dismissed,
    Unknown(Value),
}

pub struct Tool {
    id: String,
    /// `None` when its start was never recorded.
    pub kind: Option<ToolKind>,
    pub progress: Option<ToolProgress>,
    pub outcome: Option<ToolOutcome>,
}

impl Recorded {
    pub fn new(reply: Interaction) -> Self {
        Self {
            seq: reply.seq,
            entries: replay(reply.events),
            pending: reply.pending,
            failure: None,
        }
    }

    pub fn shows(&self) -> bool {
        self.failure.is_some() || !self.entries.is_empty()
    }

    pub fn question(&self) -> Option<&Question> {
        self.pending.as_ref().and_then(Kept::known)
    }

    /// The tool in use right now, for the status line.
    pub fn current(&self) -> Option<&'static str> {
        self.entries.iter().rev().find_map(|entry| match entry {
            Entry::Tool(tool) if tool.outcome.is_none() => Some(tool.doing()),
            _ => None,
        })
    }
}

pub fn replay(events: Vec<Kept<InteractionEvent>>) -> Vec<Entry> {
    let mut entries: Vec<Entry> = vec![];
    for event in events {
        let event = match event {
            Kept::Known(event) => event,
            Kept::Unknown(value) => {
                entries.push(Entry::Unknown(value));
                continue;
            }
        };
        match event {
            InteractionEvent::PlanUpdated { explanation, steps } => {
                let plan = Entry::Plan { explanation, steps };
                match entries.iter_mut().find(|e| matches!(e, Entry::Plan { .. })) {
                    Some(old) => *old = plan,
                    None => entries.push(plan),
                }
            }
            InteractionEvent::ToolStarted {
                tool_id,
                tool: kind,
            } => {
                tool(&mut entries, tool_id, |tool| tool.kind = Some(kind));
            }
            InteractionEvent::ToolUpdated { tool_id, progress } => {
                tool(&mut entries, tool_id, |tool| tool.progress = Some(progress));
            }
            InteractionEvent::ToolEnded { tool_id, outcome } => {
                tool(&mut entries, tool_id, |tool| tool.outcome = Some(outcome));
            }
            InteractionEvent::QuestionAnswered {
                fields, answers, ..
            } => entries.push(Entry::Answered(fields, answers)),
            InteractionEvent::QuestionDismissed { .. } => entries.push(Entry::Dismissed),
        }
    }
    // An empty plan replaces the checklist with nothing.
    entries.retain(|entry| {
        !matches!(entry, Entry::Plan { explanation, steps }
            if steps.is_empty() && explanation.as_ref().is_none_or(|e| e.trim().is_empty()))
    });
    entries
}

/// Change the tool with this ID, or add it if its start is missing.
fn tool(entries: &mut Vec<Entry>, id: String, change: impl FnOnce(&mut Tool)) {
    for entry in entries.iter_mut() {
        if let Entry::Tool(tool) = entry
            && tool.id == id
        {
            return change(tool);
        }
    }
    let mut tool = Tool {
        id,
        kind: None,
        progress: None,
        outcome: None,
    };
    change(&mut tool);
    entries.push(Entry::Tool(tool));
}

impl Tool {
    fn doing(&self) -> &'static str {
        match self.kind {
            Some(ToolKind::Command) => "Running a command",
            Some(ToolKind::FileChange) => "Changing files",
            Some(ToolKind::Read) => "Reading",
            Some(ToolKind::Search) => "Searching",
            Some(ToolKind::Mcp) => "Using a connected tool",
            Some(ToolKind::Dynamic | ToolKind::Other) | None => "Using a tool",
        }
    }

    fn name(&self) -> &'static str {
        match self.kind {
            Some(ToolKind::Command) => "Command",
            Some(ToolKind::FileChange) => "File change",
            Some(ToolKind::Read) => "Read",
            Some(ToolKind::Search) => "Search",
            Some(ToolKind::Mcp) => "Connected tool",
            Some(ToolKind::Dynamic | ToolKind::Other) | None => "Tool",
        }
    }

    /// Its state in words. `over` means the turn ended.
    pub fn state(&self, over: bool) -> &'static str {
        match (self.outcome, over) {
            (Some(ToolOutcome::Completed), _) => "done",
            (Some(ToolOutcome::Failed), _) => "failed",
            (Some(ToolOutcome::Declined), _) => "declined",
            (Some(ToolOutcome::Interrupted), _) => "interrupted",
            // Never call a tool finished because its turn is.
            (None, true) => "no result recorded",
            (None, false) => match self.progress {
                Some(ToolProgress::Output) => "receiving output",
                Some(ToolProgress::Changed) => "changed files",
                Some(ToolProgress::Working) | None => "working",
            },
        }
    }
}

pub fn view(app: &App, chat: &Chat, turn_id: &str, k: &Kit) -> El {
    let state = &app.features.transcript;
    let Some(recorded) = state.activity.get(turn_id) else {
        return col();
    };
    let over = chat
        .turn(turn_id)
        .is_some_and(|turn| turn.status.activity() == Activity::Finished);
    let mut body = col().w_full().gap(8.0).role("group").label("Activity");
    if recorded.failure.is_some() {
        let turn = turn_id.to_owned();
        body = body.child(
            row()
                .w_full()
                .gap(8.0)
                .items_center()
                .child(
                    line(
                        k,
                        &glyphs::WARNING,
                        k.c.icon_muted,
                        "Couldn’t load what the agent did here.",
                    )
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0),
                )
                .child(ui::button(
                    k,
                    &format!("activity-retry-{turn_id}"),
                    "Try again",
                    ButtonVariant::Ghost,
                    true,
                    move |app, _| {
                        app.pass(format!("activity-retry-{turn}"), "composer-text");
                        app.features.transcript.activity.remove(&turn);
                        app.features.transcript.arrange();
                        load::newest(app);
                        load::past_activity(app);
                    },
                )),
        );
    }
    let mut run = vec![];
    for (i, entry) in recorded.entries.iter().enumerate() {
        if let Entry::Tool(tool) = entry {
            run.push(tool_line(k, tool, over));
            if matches!(recorded.entries.get(i + 1), Some(Entry::Tool(_))) {
                continue;
            }
            let steps = std::mem::take(&mut run);
            body = body.child(tools(state, k, format!("steps-{turn_id}-{i}"), steps, over));
            continue;
        }
        body = body.child(match entry {
            Entry::Plan { explanation, steps } => plan(k, explanation.as_deref(), steps, over),
            Entry::Answered(fields, answers) => answered(k, fields, answers),
            Entry::Dismissed => line(k, &glyphs::MINUS, k.c.icon_muted, "You skipped a question"),
            Entry::Unknown(value) => unknown(k, value),
            Entry::Tool(_) => col(),
        });
    }
    body
}

/// Consecutive tools. A long run folds once there's nothing left to watch.
fn tools(state: &State, k: &Kit, key: String, steps: Vec<El>, over: bool) -> El {
    let count = steps.len();
    let list = col()
        .w_full()
        .gap(4.0)
        .role("list")
        .label("Tools")
        .children(steps);
    if !over || count <= FOLD {
        return list;
    }
    let open = state.open.contains(&key);
    let toggled = key.clone();
    Collapsible::new(format!("Used {count} tools"), open)
        .key(key)
        .ghost()
        .arrow_always()
        .on_toggle(move |app: &mut App| app.features.transcript.toggle(&toggled))
        .child(list)
        .build(k)
}

fn plan(k: &Kit, explanation: Option<&str>, steps: &[PlanStep], over: bool) -> El {
    let done = steps
        .iter()
        .filter(|s| s.status == PlanStatus::Completed)
        .count();
    let mut card = ui::card(k)
        .padding(12.0)
        .gap(8.0)
        .role("group")
        .label("Plan")
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .child(text("Plan").font(k.ty.ui_medium).color(k.c.text_base))
                .child(
                    text(format!("{done} of {}", steps.len()))
                        .font(k.ty.small)
                        .color(k.c.text_muted),
                ),
        );
    if let Some(words) = explanation.filter(|words| !words.trim().is_empty()) {
        card = card.child(ui::note(k, words));
    }
    card.children(steps.iter().map(|step| {
        let (mark, state, ink) = match step.status {
            PlanStatus::Completed => (
                icon(&glyphs::CIRCLE_CHECK, 14.0).color(k.c.success.icon),
                "done",
                k.c.text_muted,
            ),
            PlanStatus::InProgress if !over => (
                Spinner::new().size(14.0).build(k),
                "in progress",
                k.c.text_base,
            ),
            PlanStatus::InProgress => (
                icon(&glyphs::MINUS, 14.0).color(k.c.icon_muted),
                "not finished",
                k.c.text_base,
            ),
            PlanStatus::Pending => (
                icon(&glyphs::DASH, 14.0).color(k.c.icon_faint),
                "not started",
                k.c.text_muted,
            ),
        };
        row()
            .w_full()
            .gap(8.0)
            .items_start()
            .role("listitem")
            .label(format!("{}, {state}", step.step))
            .child(gutter(mark))
            .child(words(k, &step.step, ink))
    }))
}

/// Keep marks centered on the first line of wrapped text.
fn gutter(mark: El) -> El {
    row().w(16.0).h(20.0).center().a11y_hidden().child(mark)
}

fn words(k: &Kit, words: &str, ink: Color) -> El {
    text(words.to_owned())
        .font(k.ty.ui)
        .color(ink)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .wrap_anywhere()
}

fn tool_line(k: &Kit, tool: &Tool, over: bool) -> El {
    let state = tool.state(over);
    let mark = match tool.outcome {
        Some(ToolOutcome::Completed) => icon(&glyphs::CHECK, 14.0).color(k.c.icon_muted),
        Some(ToolOutcome::Failed) => icon(&glyphs::CIRCLE_X, 14.0).color(k.c.danger.icon),
        Some(ToolOutcome::Declined | ToolOutcome::Interrupted) => {
            icon(&glyphs::MINUS, 14.0).color(k.c.icon_muted)
        }
        None if over => icon(&glyphs::DASH, 14.0).color(k.c.icon_faint),
        None => Spinner::new().size(14.0).build(k),
    };
    let label = format!("{}, {state}", tool.name());
    row()
        .w_full()
        .gap(8.0)
        .items_center()
        .role("listitem")
        .label(label)
        .child(gutter(mark))
        .child(text(tool.name()).font(k.ty.ui).color(k.c.text_muted))
        .child(text(state).font(k.ty.small).color(k.c.text_muted))
}

fn line(k: &Kit, mark: &'static Icon, ink: Color, label: &str) -> El {
    row()
        .w_full()
        .gap(8.0)
        .items_start()
        .child(gutter(icon(mark, 14.0).color(ink)))
        .child(words(k, label, k.c.text_muted))
}

fn answered(k: &Kit, fields: &[QuestionField], answers: &[QuestionAnswer]) -> El {
    col()
        .w_full()
        .gap(4.0)
        .role("group")
        .label("Your answer")
        .children(answers.iter().map(|answer| {
            let asked = fields.iter().find(|f| f.field_id == answer.field_id);
            let asked = asked.map_or("Question", |f| f.question.as_str());
            line(
                k,
                &glyphs::CHECK,
                k.c.icon_muted,
                &format!("{asked} You answered: {}", answer.value),
            )
        }))
}

/// Something this build can't describe. Name it rather than hide it.
fn unknown(k: &Kit, value: &Value) -> El {
    let kind = value["kind"].as_str().unwrap_or("no name");
    line(
        k,
        &glyphs::INFO,
        k.c.icon_muted,
        &format!(
            "Activity this version doesn’t recognize ({})",
            crate::ui::visible(kind)
        ),
    )
    .role("listitem")
}
