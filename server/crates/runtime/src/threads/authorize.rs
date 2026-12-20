//! Validate both the caller's authority and the provider's capabilities.
//! Subscription credentials and provider sessions stay on the execution host.

use crate::{
    accounts,
    error::{Error, Result},
    threads::Turns,
    worker::Provider,
};
use lil_code_protocol::{Access, AccountAuth, ReasoningEffort, Thread};
use std::sync::Arc;

impl Turns<'_> {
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
        match db.local::<bool>("nativeSession", &thread.thread_id)? {
            Some(original) if original != native => return Err(accounts::account_mismatch()),
            None => db.remember("nativeSession", &thread.thread_id, &native)?,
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
