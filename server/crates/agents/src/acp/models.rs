//! Prefer ACP's named model selector. Some providers explicitly opt into
//! the older session/set_model interface. A malformed selector never falls
//! back to a different selection mechanism.
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

use super::Rpc;

pub(super) struct Selection {
    config_id: Option<String>,
    model: String,
}

impl Selection {
    pub(super) fn confirm(&self, state: &Value) -> Result<()> {
        match &self.config_id {
            Some(id) => {
                let option = model_option(state)?.context("model_unavailable")?;
                ensure!(
                    option["id"] == *id && option["currentValue"] == self.model,
                    "model_unavailable"
                );
            }
            None => ensure!(
                state["models"]["currentModelId"] == self.model,
                "model_unavailable"
            ),
        }
        Ok(())
    }
}

pub(super) async fn select(
    rpc: &mut Rpc<'_>,
    session: &str,
    state: &Value,
    requested: Option<&str>,
) -> Result<Selection> {
    let (config_id, current, choices) = match model_option(state)? {
        Some(option) => (
            Some(
                option["id"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .context("model_unavailable")?,
            ),
            &option["currentValue"],
            &option["options"],
        ),
        None => {
            ensure!(rpc.policy.legacy_models(), "model_unavailable");
            let models = &state["models"];
            (None, &models["currentModelId"], &models["availableModels"])
        }
    };
    let model = requested
        .or_else(|| current.as_str())
        .context("model_unavailable")?;
    ensure!(
        rpc.policy.allows_model(model) && !rpc.io.provider.contains_credential(model),
        "model_unavailable"
    );
    let selection = Selection {
        config_id: config_id.map(str::to_owned),
        model: model.to_owned(),
    };
    if current == model {
        return Ok(selection);
    }
    let changed = if let Some(id) = config_id {
        ensure!(has_choice(choices, model), "model_unavailable");
        rpc.call(
            "session/set_config_option",
            json!({
                "sessionId":session,"configId":id,"value":model
            }),
            None,
        )
        .await?
    } else {
        ensure!(
            choices
                .as_array()
                .is_some_and(|items| items.iter().any(|item| item["modelId"] == model)),
            "model_unavailable"
        );
        rpc.call(
            "session/set_model",
            json!({
                "sessionId":session,"modelId":model
            }),
            None,
        )
        .await?
    };
    // A successful legacy setter normally acknowledges with an empty object.
    if config_id.is_some() || changed.get("models").is_some() {
        selection.confirm(&changed)?;
    }
    Ok(selection)
}

pub(super) fn model_option(state: &Value) -> Result<Option<&Value>> {
    let Some(options) = state.get("configOptions").filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let mut matching = options
        .as_array()
        .context("model_unavailable")?
        .iter()
        .filter(|option| option["category"] == "model" || option["id"] == "model");
    let option = matching.next();
    ensure!(
        option.is_none_or(|option| option["type"] == "select") && matching.next().is_none(),
        "model_unavailable"
    );
    Ok(option)
}

pub(super) fn has_choice(options: &Value, model: &str) -> bool {
    options.as_array().is_some_and(|choices| {
        choices
            .iter()
            .any(|choice| choice["value"] == model || has_choice(&choice["options"], model))
    })
}
