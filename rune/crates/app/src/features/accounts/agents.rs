//! What each agent can do on this computer. Only checked on request, because
//! a check can start the provider's program.

use super::{Entry, agent_name};
use crate::{
    App,
    app::Outcome,
    features::connection::{self, Missing},
    ui,
};
use lil_rune_core::{
    Failure, Gate,
    model::Open,
    protocol::{
        AccountAuth, Agent, AgentUsage, CredentialStatus, InspectAgent, InspectionStatus,
        methods::AGENT_INSPECT,
    },
};
use rune::{El, col, row, text};
use rune_kit::{Badge, BadgeVariant, ButtonVariant, DescriptionList, Kit, Progress};
use serde::Deserialize;
use std::collections::BTreeMap;

/// The result of `agent.inspect`, keeping states this build doesn't know.
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Inspection {
    pub agent: String,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
    pub available: bool,
    pub ready: bool,
    pub status: Open<InspectionStatus>,
    #[serde(default)]
    pub models: Vec<InspectedModel>,
    #[serde(default)]
    pub cli_reasoning_efforts: Vec<String>,
    #[serde(default)]
    pub limits: Vec<Limit>,
    #[serde(default)]
    pub usage: Option<AgentUsage>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InspectedModel {
    pub id: String,
    #[serde(default)]
    pub input_modalities: Vec<String>,
    #[serde(default)]
    pub default: Option<bool>,
    #[serde(default)]
    pub reasoning_efforts: Vec<String>,
    #[serde(default)]
    pub default_reasoning_effort: Option<String>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Limit {
    pub window: String,
    pub used_percent: f64,
    #[serde(default)]
    pub window_duration_mins: Option<u64>,
    /// Seconds since 1970, unlike the server's other times.
    #[serde(default)]
    pub resets_at: Option<u64>,
}

type Subject = (String, Option<String>);

#[derive(Default)]
struct Check {
    gate: Gate,
    result: Option<Inspection>,
    failure: Option<Failure>,
    /// The result includes limits, or the provider had none to give.
    usage: bool,
}

#[derive(Default)]
pub(super) struct Checks(BTreeMap<Subject, Check>);

impl Checks {
    fn get(&self, agent: &str, account_id: Option<&str>) -> Option<&Check> {
        self.0.get(&(agent.to_owned(), account_id.map(Into::into)))
    }

    /// The account's sign-in changed, so what it could do may have too.
    pub(super) fn outdate(&mut self, account_id: &str) {
        for ((_, account), check) in &mut self.0 {
            if account.as_deref() == Some(account_id) {
                check.gate.reset();
                check.result = None;
                check.failure = None;
            }
        }
    }
}

impl super::State {
    /// The last inspection of this agent with this account, if any.
    pub fn inspection(&self, agent: &str, account_id: Option<&str>) -> Option<&Inspection> {
        self.checks.get(agent, account_id)?.result.as_ref()
    }

    /// Models from the last inspection. Empty when never inspected or when the
    /// provider doesn't list any. That doesn't make a typed model wrong.
    pub fn models(&self, agent: &str, account_id: Option<&str>) -> &[InspectedModel] {
        self.inspection(agent, account_id)
            .map_or(&[], |found| &found.models)
    }

    pub fn inspecting(&self, agent: &str, account_id: Option<&str>) -> bool {
        self.checks
            .get(agent, account_id)
            .is_some_and(|check| check.gate.busy())
    }

    /// Why the last inspection didn't finish.
    pub fn inspection_failure(&self, agent: &str, account_id: Option<&str>) -> Option<&Failure> {
        self.checks.get(agent, account_id)?.failure.as_ref()
    }
}

/// Ask the server about an agent, optionally with one account. Call this only
/// for a person's request. `usage` also asks the provider for limits, which
/// can be slow, so leave it off when finding models.
pub fn inspect(app: &mut App, agent: &str, account_id: Option<&str>, usage: bool) {
    let subject: Subject = (agent.to_owned(), account_id.map(Into::into));
    let check = app
        .features
        .accounts
        .checks
        .0
        .entry(subject.clone())
        .or_default();
    if check.gate.busy() {
        return;
    }
    let Some(ticket) = check.gate.begin() else {
        return;
    };
    check.failure = None;
    let input = InspectAgent {
        agent: subject.0.clone(),
        account_id: subject.1.clone(),
        include_usage: usage,
    };
    app.load(
        AGENT_INSPECT,
        input,
        None,
        move |app, result: Outcome<Inspection>| {
            let checks = &mut app.features.accounts.checks.0;
            let Some(check) = checks.get_mut(&subject) else {
                return;
            };
            if check.gate.finish(ticket).is_none() {
                return;
            }
            match result {
                Ok(found) => {
                    check.result = Some(found);
                    check.usage = usage;
                }
                Err(failure) => check.failure = Some(failure),
            }
        },
    );
}

/// What a check found, in words. Only `ready` means the sign-in was tested.
fn meaning(found: &Inspection, add: impl Fn(Missing) -> String) -> (String, String, BadgeVariant) {
    use BadgeVariant::{Neutral, Success, Warning};
    let Open::Known(status) = &found.status else {
        let Open::Unknown(name) = &found.status else {
            return (String::new(), String::new(), Neutral);
        };
        return (
            format!("Unknown ({name})"),
            "This app is older than the server and doesn’t know this state.".into(),
            Neutral,
        );
    };
    let setup;
    let (name, detail, look) = match status {
        InspectionStatus::Ready if found.ready => ("Ready", "", Success),
        InspectionStatus::Ready => ("Not ready", "The server didn’t confirm sign-in.", Warning),
        InspectionStatus::KeyConfigured => (
            "Key saved",
            "The key wasn’t tested. A conversation will show whether it works.",
            Neutral,
        ),
        InspectionStatus::NotConfigured => (
            "Not set up",
            {
                setup = add(Missing::Agent(&found.agent));
                setup.as_str()
            },
            Neutral,
        ),
        InspectionStatus::InvalidExecutable => (
            "Can’t use the program",
            "The program is missing, unsafe or an unsupported version.",
            Warning,
        ),
        InspectionStatus::ProbeFailed => (
            "Check failed",
            "The agent’s program didn’t answer as expected. Update it, then check again.",
            Warning,
        ),
        InspectionStatus::TimedOut => (
            "No answer in time",
            "The agent’s program took too long. Try again.",
            Warning,
        ),
        InspectionStatus::AccountRequired => (
            "Installed",
            "Check one of its accounts to test sign-in and see its models.",
            Neutral,
        ),
        InspectionStatus::NetworkDisabled => (
            "Network is off",
            {
                setup = add(Missing::Network);
                setup.as_str()
            },
            Warning,
        ),
        InspectionStatus::UnsupportedPlatform => (
            "Not supported here",
            "This agent can’t run safely on this computer.",
            Warning,
        ),
        InspectionStatus::CredentialConflict => (
            "Two sign-ins",
            "This account has a saved key and a local sign-in. Remove one.",
            Warning,
        ),
        InspectionStatus::ReauthenticationRequired => (
            "Sign in again",
            "Sign in with the agent’s own program, then check again.",
            Warning,
        ),
    };
    (name.into(), detail.into(), look)
}

pub(super) fn check_button(
    app: &App,
    k: &Kit,
    agent: &str,
    account: Option<(&str, &str)>,
    known: bool,
) -> El {
    let id = account.map(|(id, _)| id);
    let busy = app.features.accounts.inspecting(agent, id);
    let subject = account.map_or_else(|| agent_name(agent).into(), |(_, name)| name.to_owned());
    let (agent, id) = (agent.to_owned(), id.map(str::to_owned));
    ui::button(
        k,
        &format!("check-{agent}-{}", id.as_deref().unwrap_or("none")),
        if busy { "Checking…" } else { "Check" },
        ButtonVariant::Neutral,
        !busy && known && app.allows(AGENT_INSPECT, None),
        move |app, _| inspect(app, &agent, id.as_deref(), false),
    )
    .label(format!("Check {subject}"))
}

/// Everything the last check reported, or nothing before the first.
pub(super) fn result(app: &App, k: &Kit, agent: &str, account: Option<&Entry>) -> Option<El> {
    let id = account.map(|entry| entry.account_id.as_str());
    let check = app.features.accounts.checks.get(agent, id)?;
    let mut body = col().w_full().gap(10.0);
    if let Some(failure) = &check.failure {
        body = body.child(if failure.is("busy") {
            ui::note(k, "Another check is running. Try again when it’s done.").role("alert")
        } else {
            ui::failure(k, failure)
        });
        return Some(body);
    }
    let found = check.result.as_ref()?;
    let (name, mut detail, look) = meaning(found, |missing| connection::how_to_add(app, missing));
    // Signing in with the agent's own program helps only an account that uses it.
    if found.status == Open::Known(InspectionStatus::ReauthenticationRequired)
        && let Some(entry) = account
    {
        let here = matches!(
            entry.credential_status,
            Open::Known(CredentialStatus::LocalLogin)
        );
        if entry.is(AccountAuth::ApiKey) {
            detail = "This account needs an API key. Add one, then check again.".into();
        } else if entry.is(AccountAuth::Subscription) && !here {
            detail = "This account isn’t connected on this computer yet. Choose “Use this computer’s sign-in”, then check again.".into();
        }
    }
    body = body.child(
        row()
            .w_full()
            .gap(8.0)
            .center_y()
            .role("status")
            .label(format!("Check result: {name}"))
            .child(Badge::new(name).variant(look).build(k))
            .child(
                text(detail)
                    .font(k.ty.ui)
                    .color(k.c.text_muted)
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .wrap_anywhere(),
            )
            .key("outcome"),
    );
    let mut facts = DescriptionList::new()
        .label("Check details")
        .label_width(120.0);
    let mut any = false;
    if let Some(version) = &found.version {
        facts = facts.item("Version", version.clone());
        any = true;
    }
    if let Some(path) = &found.path {
        facts = facts.item_el(
            "Program",
            text(path.clone())
                .font(k.ty.mono)
                .color(k.c.text_base)
                .w_full()
                .wrap_anywhere(),
        );
        any = true;
    }
    if !found.models.is_empty() {
        let models: Vec<_> = found.models.iter().map(describe).collect();
        facts = facts.item("Models", models.join("\n"));
        any = true;
    }
    if !found.cli_reasoning_efforts.is_empty() {
        facts = facts.item("Efforts", found.cli_reasoning_efforts.join(", "));
        any = true;
    }
    if let Some(usage) = &found.usage {
        if let Some(count) = usage.lifetime_tokens {
            facts = facts.item("Tokens so far", count.to_string());
            any = true;
        }
        if let Some(count) = usage.peak_daily_tokens {
            facts = facts.item("Busiest day", format!("{count} tokens"));
            any = true;
        }
    }
    if any {
        body = body.child(facts.build(k).key("facts"));
    }
    for limit in &found.limits {
        body = body.child(limit_bar(k, limit).key(format!("limit-{}", limit.window)));
    }
    // Only a signed-in Codex subscription publishes limits.
    if let Some(entry) = account.filter(|entry| agent == "codex" && entry.bound()) {
        if check.usage && found.limits.is_empty() {
            body =
                body.child(ui::note(k, "The provider didn’t report any limits.").key("no-limits"));
        } else if !check.usage {
            let id = entry.account_id.clone();
            body = body.child(
                row()
                    .child(
                        ui::button(
                            k,
                            &format!("limits-{id}"),
                            "Show limits",
                            ButtonVariant::Ghost,
                            app.allows(AGENT_INSPECT, None)
                                && !app.features.accounts.inspecting(agent, Some(&id)),
                            move |app, _| inspect(app, "codex", Some(&id), true),
                        )
                        .label(format!("Show limits for {}", ui::visible(&entry.name))),
                    )
                    .key("more"),
            );
        }
    }
    Some(body)
}

fn describe(model: &InspectedModel) -> String {
    let mut words = model.id.clone();
    if model.default == Some(true) {
        words += " (default)";
    }
    if !model.reasoning_efforts.is_empty() {
        words += &format!(", effort {}", model.reasoning_efforts.join(", "));
    }
    if let Some(effort) = &model.default_reasoning_effort {
        words += &format!(", usually {effort}");
    }
    words
}

fn limit_bar(k: &Kit, limit: &Limit) -> El {
    let window = match limit.window_duration_mins {
        Some(mins) if mins > 0 && mins % 1440 == 0 => format!("{}-day limit", mins / 1440),
        Some(mins) if mins > 0 && mins % 60 == 0 => format!("{}-hour limit", mins / 60),
        Some(mins) => format!("{mins}-minute limit"),
        None => match limit.window.as_str() {
            "primary" => "Main limit".into(),
            "secondary" => "Second limit".into(),
            other => format!("{other} limit"),
        },
    };
    let used = limit.used_percent.clamp(0.0, 100.0);
    let mut words = format!("{used:.0}% used");
    if let Some(at) = limit.resets_at {
        words += &format!(", {}", resets(at, crate::app::now_ms() / 1000));
    }
    Progress::new(Some((used / 100.0) as f32))
        .label(format!("{window}: {words}"))
        .build(k)
}

fn resets(at: u64, now: u64) -> String {
    match at.saturating_sub(now) {
        0 => "resets now".into(),
        left @ 1..3600 => format!("resets in {}m", left.div_ceil(60)),
        left @ 3600..86_400 => format!("resets in {}h", left.div_ceil(3600)),
        left => format!("resets in {}d", left.div_ceil(86_400)),
    }
}

/// The agents this server knows, whether or not they're set up.
pub(super) fn view(app: &App, k: &Kit) -> El {
    let mut card = ui::card(k).child(ui::heading(
        k,
        "Agents on this computer",
        "Checking an agent can start its program. It never starts a conversation.",
    ));
    if app.shared.agents.iter().any(|agent| !agent.available) {
        let how = connection::how_to_add(app, Missing::AnyAgent);
        card = card.child(ui::note(k, &format!("To set one up: {how}")).key("setup"));
    }
    for (index, agent) in app.shared.agents.iter().enumerate() {
        if index > 0 {
            card = card.child(
                rune_kit::Divider::horizontal()
                    .build(k)
                    .key(format!("line-{index}")),
            );
        }
        card = card.child(agent_row(app, k, agent));
    }
    card
}

fn agent_row(app: &App, k: &Kit, agent: &Agent) -> El {
    let familiar = !super::methods_for(&agent.agent).is_empty();
    let detail = match (agent.available, agent.requires_account) {
        _ if !familiar => "This app doesn’t know this agent yet.",
        (false, _) => "Not set up.",
        (true, true) => "Set up. Needs an account.",
        (true, false) => "Built in. Needs no account.",
    };
    col()
        .key(format!("agent-{}", agent.agent))
        .w_full()
        .gap(10.0)
        .child(
            row()
                .w_full()
                .gap(10.0)
                .center_y()
                .child(
                    col()
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .gap(2.0)
                        .child(
                            text(agent_name(&agent.agent).to_owned())
                                .font(k.ty.ui_medium)
                                .color(k.c.text_base)
                                .truncate(),
                        )
                        .child(ui::note(k, detail)),
                )
                .child(check_button(app, k, &agent.agent, None, familiar)),
        )
        .children(result(app, k, &agent.agent, None).map(|el| el.key("check-result")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use lil_rune_core::model;
    use serde_json::json;

    fn found(status: &str, ready: bool) -> Inspection {
        model::read(&json!({
            "agent": "codex", "available": true, "ready": ready, "status": status,
            "models": [], "cliReasoningEfforts": [], "limits": [], "addedLater": 1
        }))
        .unwrap()
    }

    #[test]
    fn only_a_tested_sign_in_reads_as_ready() {
        let meaning = |found: &Inspection| meaning(found, |missing| format!("{missing:?}"));
        assert_eq!(meaning(&found("ready", true)).0, "Ready");
        assert_eq!(meaning(&found("ready", false)).0, "Not ready");
        assert_eq!(meaning(&found("keyConfigured", false)).0, "Key saved");
        assert_eq!(meaning(&found("sleeping", true)).0, "Unknown (sleeping)");
        assert!(meaning(&found("notConfigured", false)).1.contains("Agent"));
        assert!(
            meaning(&found("networkDisabled", false))
                .1
                .contains("Network")
        );
    }

    #[test]
    fn reset_times_are_in_seconds() {
        assert_eq!(resets(100, 200), "resets now");
        assert_eq!(resets(160, 100), "resets in 1m");
        assert_eq!(resets(7300, 100), "resets in 2h");
        assert_eq!(resets(200_000, 0), "resets in 3d");
    }
}
