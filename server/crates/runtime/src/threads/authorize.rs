//! Validate both the caller's authority and the provider's capabilities.
//! A local subscription login stays owner-only on its original device.

use super::location::Start;
use crate::{
    accounts,
    error::{Error, Result},
    threads::Turns,
    worker::Provider,
};
use lil_code_protocol::{Access, Location, ReasoningEffort, Thread};
use std::sync::Arc;

impl Turns<'_> {
    pub(super) fn authorize_account(&self, thread: &Thread) -> Result<()> {
        // A run grant alone must never spend an account's budget or expose
        // the selected provider key to tools on another client's behalf.
        // Only local owners and authenticated full members have pairedRun.
        // It is intentionally absent from the public client Scope enum.
        if thread.agent != "fake"
            && !self.scope.grant.allows("pairedRun")
            && (self.scope.grant.account_id.is_none()
                || self.scope.grant.account_id != thread.account_id)
        {
            return Err(Error::forbidden());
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

        Ok(())
    }

    pub(super) fn provider(&self, thread: &Thread, prompt: &str, start: Start) -> Result<Provider> {
        self.check_provider(thread)?;
        let native_login = match thread.account_id.as_deref() {
            Some(id) => accounts::native_bound(self.scope.db, id, &thread.agent)?,
            None => false,
        };
        if start != Start::New
            && self
                .scope
                .db
                .local::<bool>("nativeSession", &thread.thread_id)?
                .unwrap_or(false)
                != native_login
        {
            return Err(Error::conflict(
                "reauth_required",
                "Reconnect the original sign-in method for this thread",
            ));
        }
        // An issued run grant or a remote device can use an explicitly
        // portable account, never this machine's own interactive login.
        if native_login {
            return self.native_provider(thread);
        }
        if thread.agent == "fake" {
            if let Some(id) = &thread.account_id
                && accounts::agent(self.scope.db, id)? != "fake"
            {
                return Err(Error::invalid("Account does not match agent"));
            }
            return Ok(Provider::Fake);
        }

        let id = thread
            .account_id
            .as_deref()
            .ok_or_else(|| Error::invalid("Choose a named account"))?;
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

    fn native_provider(&self, thread: &Thread) -> Result<Provider> {
        if self.scope.grant.client_id != "owner" || !self.scope.grant.allows("admin") {
            return Err(Error::forbidden());
        }
        if !self.providers.network {
            return Err(Error::conflict(
                "network_disabled",
                "The local provider needs network access",
            ));
        }
        if thread.access != Access::Read || !matches!(thread.location, Location::Local) {
            return Err(Error::invalid(
                "A local login requires a read-only Local thread",
            ));
        }
        let id = thread.account_id.as_deref().ok_or_else(Error::forbidden)?;
        accounts::validate_native(self.scope.db, id, &thread.agent)?;
        self.scope
            .db
            .remember("nativeSession", &thread.thread_id, &true)?;

        match thread.agent.as_str() {
            "codex" => Ok(Provider::CodexLogin),
            "claude" => Ok(Provider::ClaudeLogin),
            _ => Err(Error::forbidden()),
        }
    }
}
