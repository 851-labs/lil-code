//! Validate both the caller's authority and the provider's capabilities.
//! Subscription credentials and provider sessions stay on the execution host.

use crate::{
    accounts,
    error::{Error, Result},
    threads::Turns,
    worker::Provider,
};
use miso_protocol::{Access, AccountAuth, ReasoningEffort, Thread};
use miso_store::kinds;
use std::sync::Arc;

impl Turns<'_> {
    // Reject unsupported contexts before opening a checkout or loading attachments.
    pub(super) fn check_target(&self, thread: &Thread) -> Result<()> {
        if accounts::uses_gemini_api(&thread.agent) {
            // Only local owners and clients explicitly scoped to this account.
            // A paired run grant is intentionally broader and cannot opt in.
            let grant = self.scope.grant;
            if thread.parent.is_some() || (grant.client_id != "owner" && grant.account_id.is_none())
            {
                return Err(Error::forbidden());
            }
            if thread.project_id.is_some() || thread.access != Access::None {
                return Err(Error::invalid(
                    "This agent requires a conversation without a project",
                ));
            }
        }
        Ok(())
    }

    fn check_provider(&self, thread: &Thread) -> Result<()> {
        if !self.providers.available(&thread.agent) {
            return Err(Error::conflict(
                "agent_unavailable",
                "Agent is not configured on this device",
            ));
        }
        if let Some(effort) = thread.effort {
            let supported = match thread.agent.as_str() {
                "codex" => effort != ReasoningEffort::Max,
                "claude" => !matches!(effort, ReasoningEffort::None | ReasoningEffort::Minimal),
                _ => false,
            };
            if !supported {
                return Err(Error::invalid("Choose an effort supported by this agent"));
            }
        }
        if thread.agent == "opencode"
            && !thread
                .model
                .as_deref()
                .is_some_and(|m| m.starts_with("openai/") && m.len() > 7)
        {
            return Err(Error::invalid("Choose an openai/ model for OpenCode"));
        }
        if accounts::uses_gemini_api(&thread.agent)
            && !thread
                .model
                .as_deref()
                .is_some_and(miso_agents::gemini_model)
        {
            return Err(Error::invalid("Choose an explicit Gemini model"));
        }

        Ok(())
    }

    /// The account fixes the billing source. Unbinding a subscription or
    /// clearing an API key cannot silently select an alternative.
    pub(super) fn provider(&self, thread: &Thread, prompt: &str) -> Result<Provider> {
        self.check_provider(thread)?;
        if thread.agent == "fake" {
            return Ok(Provider::Fake);
        }
        let id = thread
            .account_id
            .as_deref()
            .ok_or_else(|| Error::invalid("Choose a named account"))?;
        let db = self.scope.db;
        let auth = accounts::auth(db, id)?;
        let native = auth == AccountAuth::Subscription;
        // A prior turn or a branch can already have pinned the billing
        // method. Never overwrite that decision on a later admission.
        match db.read_local(kinds::NATIVE_SESSION, &thread.thread_id)? {
            Some(original) if original != native => return Err(accounts::account_mismatch()),
            None => db.write_local(kinds::NATIVE_SESSION, &thread.thread_id, &native)?,
            Some(_) => {}
        }
        match auth {
            AccountAuth::Subscription => self.subscription(thread, id),
            AccountAuth::ApiKey => self.api_key(thread, id, prompt),
            AccountAuth::None => Err(Error::forbidden()),
        }
    }

    fn api_key(&self, thread: &Thread, id: &str, prompt: &str) -> Result<Provider> {
        let key = accounts::credential(self.scope.db, id, &thread.agent)?;
        // Both fields become durable shared records.
        if prompt.contains(key.as_str())
            || thread
                .model
                .as_ref()
                .is_some_and(|value| value.contains(key.as_str()))
        {
            return Err(Error::invalid(
                "Keep the account credential out of prompts and model IDs",
            ));
        }
        match thread.agent.as_str() {
            "codex" => Ok(Provider::CodexKey(Arc::new(key))),
            "opencode" => Ok(Provider::OpenCode(Arc::new(key))),
            "gemini" => Ok(Provider::Gemini(Arc::new(key))),
            "antigravity" => Ok(Provider::Antigravity(Arc::new(key))),
            _ => Err(Error::forbidden()),
        }
    }

    fn subscription(&self, thread: &Thread, id: &str) -> Result<Provider> {
        // Issued client tokens cannot spend an owner's native subscription.
        if !self.scope.grant.allows("pairedRun") {
            return Err(Error::forbidden());
        }
        if !accounts::native_bound(self.scope.db, id, &thread.agent)? {
            return Err(Error::conflict(
                "reauth_required",
                "Connect this subscription on the execution machine",
            ));
        }
        accounts::validate_native(self.scope.db, id, &thread.agent)?;
        if !self.providers.network {
            return Err(Error::conflict(
                "network_disabled",
                "The local provider needs network access",
            ));
        }
        if thread.access != Access::None && !cfg!(any(target_os = "linux", target_os = "macos")) {
            return Err(Error::conflict(
                "agent_unavailable",
                "This host does not support subscription project tools",
            ));
        }
        match (thread.agent.as_str(), thread.access) {
            ("codex", Access::None) => Ok(Provider::CodexLogin),
            ("claude", Access::None) => Ok(Provider::ClaudeLogin),
            ("codex", Access::Read | Access::Edit) => Ok(Provider::CodexProject),
            ("claude", Access::Read | Access::Edit) => Ok(Provider::ClaudeProject),
            _ => Err(Error::forbidden()),
        }
    }
}

#[cfg(test)]
#[test]
fn paired_devices_and_delegates_cannot_spend_an_opt_in_acp_account() {
    use crate::{App, Providers, api::owner_grant, db::Db};
    use miso_protocol::{Grant, StartSubagent};
    use serde_json::json;

    let root = tempfile::tempdir().unwrap();
    let db = Db::open(&root.path().join("profile"), "synthetic ACP tests").unwrap();
    let providers = Providers {
        gemini: Some(root.path().join("never-launched")),
        antigravity: Some(root.path().join("never-launched")),
        ..Default::default()
    };
    let app = App::new(db, providers, None, [0; 32]);
    let remote = Grant {
        client_id: "device:peer".into(),
        scopes: vec!["run".into(), "approve".into(), "pairedRun".into()],
        project_id: None,
        account_id: None,
    };
    for agent in ["gemini", "antigravity"] {
        let saved = app
            .execute(
                app.owner,
                "account.save",
                json!({
                    "requestId":agent,"name":agent,"agent":agent,
                    "auth":"apiKey","credential":"fixture-only"
                }),
            )
            .unwrap();
        let input = || {
            serde_json::from_value(json!({
                "requestId":"start","accountId":saved["accountId"],
                "model":"gemini-2.5-flash","prompt":"hello"
            }))
            .unwrap()
        };
        let db = app.lock().unwrap();
        let tx = db.transaction().unwrap();
        assert!(
            matches!(app.turns(&db, &remote).start_thread(input()), Err(e) if e.code == "forbidden")
        );
        let owner = owner_grant();
        let turns = app.turns(&db, &owner);
        let parent = turns.start_thread(input()).unwrap();
        let child = StartSubagent {
            request_id: "child".into(),
            agent: agent.into(),
            parent_thread_id: parent.receipt.thread_id,
            parent_turn_id: parent.receipt.turn_id,
            prompt: "child".into(),
        };
        assert!(matches!(turns.start_subagent(child), Err(e) if e.code == "forbidden"));
        tx.rollback().unwrap();
    }
}
