//! Schedules, times and server codes in plain words.

use crate::ui::visible;
use lil_rune_core::{
    model::Kept,
    protocol::{Access, TaskRepeat, TaskTrigger},
};
use rune::LocalTime;
use rune_kit::{DateTimeValue, DateValue, TimeValue};

const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
/// A month as a screen reader says it.
pub fn month(year: i32, month: u8) -> String {
    let name = MONTHS.get(usize::from(month).wrapping_sub(1));
    format!("{} {year}", name.copied().unwrap_or_default())
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// `Thu 24 Dec 2026 at 14:30`, in this computer's time zone.
pub fn at(ms: u64, h24: bool) -> String {
    let Ok(ms) = i64::try_from(ms) else {
        return "an unknown time".into();
    };
    moment(LocalTime::at(ms), h24)
}

pub fn moment(t: LocalTime, h24: bool) -> String {
    let clock = if h24 {
        format!("{:02}:{:02}", t.hour, t.minute)
    } else {
        let half = if t.hour < 12 { "AM" } else { "PM" };
        let hour = match t.hour % 12 {
            0 => 12,
            hour => hour,
        };
        format!("{hour}:{:02} {half}", t.minute)
    };
    let month = MONTHS
        .get(t.month.saturating_sub(1) as usize)
        .unwrap_or(&"");
    let days = civil_days(t.year, t.month, t.day);
    let weekday = DAYS[(days + 4).rem_euclid(7) as usize];
    format!("{weekday} {} {month} {} at {clock}", t.day, t.year)
}

/// Days since 1970-01-01 (Howard Hinnant's `days_from_civil`).
fn civil_days(year: i32, month: u32, day: u32) -> i64 {
    let year = i64::from(year) - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let of_era = year.rem_euclid(400);
    let of_year = (153 * ((i64::from(month) + 9) % 12) + 2) / 5 + i64::from(day) - 1;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}

/// The instant a clock here shows this time. `None` when a clock change
/// skips it. A repeated hour means its first occurrence.
pub fn instant(value: DateTimeValue) -> Option<u64> {
    instant_in(value, LocalTime::at)
}

fn instant_in(value: DateTimeValue, clock: impl Fn(i64) -> LocalTime) -> Option<u64> {
    let (date, time) = (value.date(), value.time());
    let days = civil_days(date.year(), date.month().into(), date.day().into());
    let wall = (days * 86_400 + i64::from(time.to_seconds())) * 1000;
    // Offsets on both sides of any nearby clock change.
    let day = 86_400_000;
    [wall - day, wall + day]
        .into_iter()
        .map(|near| wall - i64::from(clock(near).offset) * 1000)
        .filter(|ms| wall - i64::from(clock(*ms).offset) * 1000 == *ms)
        .min()
        .and_then(|ms| u64::try_from(ms).ok())
}

/// The next full hour, as a starting point for a new schedule.
pub fn next_hour(now_ms: u64) -> Option<DateTimeValue> {
    let hour = 3_600_000;
    let t = LocalTime::at(i64::try_from((now_ms / hour + 1) * hour).ok()?);
    Some(DateTimeValue::new(
        DateValue::new(t.year, t.month as u8, t.day as u8)?,
        TimeValue::hm(t.hour as u8, 0)?,
    ))
}

/// `hour`, `2 days`, `90 seconds`: what follows “every”.
pub fn every(seconds: u64) -> String {
    let (size, unit) = [
        (604_800, "week"),
        (86_400, "day"),
        (3600, "hour"),
        (60, "minute"),
    ]
    .into_iter()
    .find(|(size, _)| seconds > 0 && seconds.is_multiple_of(*size))
    .unwrap_or((1, "second"));
    match seconds / size {
        1 => unit.into(),
        count => format!("{count} {unit}s"),
    }
}

/// When a task starts. Unknown kinds keep the server's own name.
pub fn schedule(trigger: &Kept<TaskTrigger>, h24: bool) -> String {
    match trigger {
        Kept::Known(TaskTrigger::Schedule {
            due_at,
            repeat: None,
        }) => format!("Once, {}", at(*due_at, h24)),
        Kept::Known(TaskTrigger::Schedule {
            due_at,
            repeat: Some(repeat),
        }) => format!(
            "Every {} from {}, {} runs in total",
            every(repeat.interval_seconds),
            at(*due_at, h24),
            repeat.max_runs
        ),
        Kept::Known(TaskTrigger::Event { event_type }) => {
            format!("When the event “{}” is sent", visible(event_type))
        }
        Kept::Unknown(value) => match value.get("kind").and_then(|kind| kind.as_str()) {
            Some(kind) => format!("Unknown schedule ({})", visible(kind)),
            None => "Unknown schedule".into(),
        },
    }
}

/// The last slot of a repeating schedule.
pub fn last_due(due_at: u64, repeat: &TaskRepeat) -> u64 {
    let steps = repeat.max_runs.saturating_sub(1);
    due_at.saturating_add(
        repeat
            .interval_seconds
            .saturating_mul(1000)
            .saturating_mul(steps),
    )
}

pub fn access(access: Access) -> &'static str {
    match access {
        Access::None => "No project access",
        Access::Read => "Can read files",
        Access::Edit => "Can ask to edit",
    }
}

pub fn agent(name: &str) -> String {
    match name {
        "fake" => "Test agent",
        "codex" => "Codex",
        "claude" => "Claude Code",
        "opencode" => "OpenCode",
        "gemini" => "Gemini",
        "antigravity" => "Antigravity",
        other => return visible(other),
    }
    .into()
}

/// A server failure code in words. Unfamiliar codes stay visible.
pub fn problem(code: &str) -> String {
    match code {
        "busy" => "Another conversation was using this project.",
        "checkout_unavailable" => "The folder it works in was moved, replaced or removed.",
        "untrusted" => "The project isn’t trusted on this computer.",
        "reauth_required" => "The account needs to be connected again.",
        "agent_unavailable" => "The agent isn’t set up on this computer.",
        "network_disabled" => "Agents can’t use the network on this computer.",
        "rate_limited" => "The provider asked to slow down. Wait before trying again.",
        "usage_limit" => "The account reached its usage limit.",
        "model_unavailable" => "The model isn’t available. Choose another one.",
        "timeout" => "It took too long and was stopped.",
        "worker_lost" => "The server stopped while this was running.",
        "sandbox_unavailable" => "This computer can’t isolate the agent, so it didn’t run.",
        "resume_unavailable" => "The agent’s earlier session couldn’t be reopened.",
        "worker_failed" => "The agent stopped unexpectedly.",
        _ => return format!("It ended with the code “{}”.", visible(code)),
    }
    .into()
}

/// The first line of a prompt, which is how people tell tasks apart.
/// Another program or computer may have written it.
pub fn title(prompt: &str) -> String {
    let line = prompt.lines().map(str::trim).find(|line| !line.is_empty());
    line.map_or_else(|| "Untitled".into(), visible)
}

/// A short form for control names and notices.
pub fn brief(prompt: &str) -> String {
    let title = title(prompt);
    match title.char_indices().nth(40) {
        Some((cut, _)) => format!("{}…", title[..cut].trim_end()),
        None => title,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(date: (i32, u8, u8), time: (u8, u8)) -> DateTimeValue {
        DateTimeValue::new(
            DateValue::new(date.0, date.1, date.2).unwrap(),
            TimeValue::hm(time.0, time.1).unwrap(),
        )
    }

    /// Central Europe's clock changes in 2026.
    fn berlin(ms: i64) -> LocalTime {
        let summer = (1_774_746_000_000..1_792_890_000_000).contains(&ms);
        LocalTime::at_offset(ms, if summer { 7200 } else { 3600 })
    }

    #[test]
    fn local_times_survive_clock_changes() {
        let ms = instant_in(value((2026, 12, 24), (14, 30)), berlin).unwrap();
        assert_eq!(ms, 1_798_119_000_000);
        assert_eq!(moment(berlin(ms as i64), true), "Thu 24 Dec 2026 at 14:30");
        assert_eq!(
            moment(berlin(ms as i64), false),
            "Thu 24 Dec 2026 at 2:30 PM"
        );
        // 02:30 doesn't exist on the last Sunday of March.
        assert_eq!(instant_in(value((2026, 3, 29), (2, 30)), berlin), None);
        // 02:30 happens twice on the last Sunday of October. Use the first.
        let first = instant_in(value((2026, 10, 25), (2, 30)), berlin).unwrap();
        assert_eq!(berlin(first as i64).offset, 7200);
    }

    #[test]
    fn schedules_read_as_words_and_unknown_kinds_stay_unknown() {
        assert_eq!(every(3600), "hour");
        assert_eq!(every(172_800), "2 days");
        assert_eq!(every(90), "90 seconds");
        let event = Kept::Known(TaskTrigger::Event {
            event_type: "build.done".into(),
        });
        assert_eq!(
            schedule(&event, true),
            "When the event “build.done” is sent"
        );
        let odd = Kept::Unknown(serde_json::json!({"kind": "lunar"}));
        assert_eq!(schedule(&odd, true), "Unknown schedule (lunar)");
        assert!(problem("solar_flare").contains("solar_flare"));
        let repeat = TaskRepeat {
            interval_seconds: 3600,
            max_runs: 3,
        };
        assert_eq!(last_due(1000, &repeat), 7_201_000);
        assert_eq!(brief(&"a".repeat(60)).chars().count(), 41);
    }
}
