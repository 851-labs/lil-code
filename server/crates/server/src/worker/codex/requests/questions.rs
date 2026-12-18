//! Only ordinary, non-secret questions may use Lil Code's answer channel.
use super::{Peer, Pending, Reply};
use lil_code_protocol::{QuestionField, QuestionOption};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Input {
    thread_id: String,
    turn_id: String,
    item_id: String,
    questions: Vec<InputField>,
    auto_resolution_ms: Option<u64>,
    #[serde(rename = "isBlocking")]
    _blocking: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct InputField {
    id: String,
    header: String,
    question: String,
    #[serde(default)]
    is_other: bool,
    #[serde(default)]
    is_secret: bool,
    options: Option<Vec<QuestionOption>>,
}

// Codex also routes some MCP permission requests through requestUserInput.
// Reject both known approval namespaces and permission choices. Never convert
// a permission request or a secret prompt into a general-purpose question.
// See openai/codex 1009efd5 core/src/mcp_tool_call.rs:1755,2083,2555.
fn ordinary(field: &InputField) -> bool {
    !field.is_secret
        && !field.id.starts_with("mcp_tool_call_approval")
        && !field.id.starts_with("codex-mcp-conversation-grant-")
        && !field
            .header
            .trim()
            .eq_ignore_ascii_case("Approve app tool call?")
        && !field.options.iter().flatten().any(|o| {
            let label = o.label.trim().to_ascii_lowercase();
            matches!(label.as_str(), "allow" | "accept" | "approve") || label.starts_with("allow ")
        })
}

pub(super) fn question(io: &mut Peer, request: &Value, params: &Value) -> Option<Pending> {
    if params.to_string().len() > 64 * 1024 {
        return None;
    }
    let input: Input = serde_json::from_value(params.clone()).ok()?;
    if input.thread_id.is_empty()
        || input.turn_id.is_empty()
        || input.item_id.is_empty()
        || input.item_id.len() > 256
        || !(1..=3).contains(&input.questions.len())
    {
        return None;
    }
    let mut names = Vec::new();
    let mut fields = Vec::new();
    for q in input.questions {
        if !ordinary(&q) || q.id.trim().is_empty() || q.id.len() > 256 || names.contains(&q.id) {
            return None;
        }
        names.push(q.id);
        fields.push(QuestionField {
            field_id: names.len().to_string(),
            header: q.header,
            question: q.question,
            allow_text: q.is_other || q.options.is_none(),
            options: q.options.unwrap_or_default(),
        });
    }
    let visible = fields.iter().flat_map(|field| {
        [&field.header, &field.question].into_iter().chain(
            field
                .options
                .iter()
                .flat_map(|option| [&option.label, &option.description]),
        )
    });
    if !io.metadata.allows(io.provider.redaction_key(), visible) {
        return None;
    }
    let provider = io.provider.clone();
    let sink = io.output.sink.clone();
    Some(Pending {
        id: request.clone(),
        item: input.item_id,
        reply: Reply::Question(Box::pin(async move {
            let mut replies = serde_json::Map::new();
            let answer = sink
                .ask(fields, input.auto_resolution_ms, provider.redaction_key())
                .await?;
            if let Some(answers) = answer {
                for (name, answer) in names.into_iter().zip(answers) {
                    replies.insert(name, json!({ "answers": [answer.value] }));
                }
            }
            Ok(json!({ "answers": replies }))
        })),
    })
}
