//! Accept only the browser flows emitted by the supported native CLIs.
//! These are public client identifiers. Never build a replacement OAuth flow.

use super::{Agent, Answer, Error};
use std::collections::BTreeMap;
use url::form_urlencoded;
use zeroize::Zeroizing;

const CODEX: &str = "https://auth.openai.com/oauth/authorize";
const CLAUDE: &str = "https://claude.com/cai/oauth/authorize";

pub(super) struct Challenge {
    pub url: Zeroizing<String>,
    pub host: &'static str,
    pub port: u16,
    pub path: &'static str,
    state: Zeroizing<String>,
}

fn fields(query: &str) -> Option<BTreeMap<String, String>> {
    if query.is_empty() || query.len() > 8192 || !query.bytes().all(|b| b.is_ascii_graphic()) {
        return None;
    }
    let mut fields = BTreeMap::new();
    for (name, value) in form_urlencoded::parse(query.as_bytes()) {
        if fields
            .insert(name.into_owned(), value.into_owned())
            .is_some()
        {
            return None;
        }
    }
    Some(fields)
}

fn nonce(value: &str) -> bool {
    value.len() == 43
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}

fn valid_code(code: &str) -> bool {
    !code.is_empty() && code.len() <= 4096 && code.bytes().all(|c| c.is_ascii_graphic())
}

impl Challenge {
    pub(super) fn parse(agent: Agent, raw: &str) -> Result<Self, Error> {
        Self::checked(agent, raw).ok_or(Error::Unsupported)
    }

    fn checked(agent: Agent, raw: &str) -> Option<Self> {
        let (origin, query) = raw.split_once('?')?;
        if query.contains('#') || query.contains('\\') {
            return None;
        }
        let mut params = fields(query)?;
        let state = params.remove("state")?;
        let client = params.remove("client_id")?;
        let redirect = params.remove("redirect_uri")?;
        let scope = params.remove("scope")?;
        if !nonce(&state)
            || !nonce(&params.remove("code_challenge")?)
            || params.remove("code_challenge_method")? != "S256"
            || params.remove("response_type")? != "code"
        {
            return None;
        }

        let (host, port, path) = match agent {
            Agent::Codex => {
                if origin != CODEX
                    || client != "app_EMoamEEZ73f0CkXaXp7hrann"
                    || redirect != "http://127.0.0.1:1455/auth/callback"
                    || scope
                        != "openid profile email offline_access api.connectors.read api.connectors.invoke"
                    || params.remove("id_token_add_organizations")? != "true"
                    || params.remove("codex_cli_simplified_flow")? != "true"
                    || params.remove("originator")? != "codex_cli_rs"
                {
                    return None;
                }
                ("127.0.0.1", 1455, "/auth/callback")
            }
            Agent::Claude => {
                let port: u16 = redirect
                    .strip_prefix("http://localhost:")?
                    .strip_suffix("/callback")?
                    .parse()
                    .ok()?;
                if origin != CLAUDE
                    || client != "9d1c250a-e61b-44d9-88ed-5944d1962f5e"
                    || port < 1024
                    || redirect != format!("http://localhost:{port}/callback")
                    || scope
                        != "org:create_api_key user:profile user:inference user:sessions:claude_code user:mcp_servers user:file_upload user:plugins user:privacy_consents:write org:desktop_config"
                    || params.remove("code")? != "true"
                {
                    return None;
                }
                ("localhost", port, "/callback")
            }
        };
        if !params.is_empty() {
            return None;
        }
        Some(Self {
            url: Zeroizing::new(raw.to_owned()),
            host,
            port,
            path,
            state: Zeroizing::new(state),
        })
    }

    pub(super) fn reply(&self, query: &str) -> Option<Result<Answer, Error>> {
        let mut params = fields(query)?;
        let state = params.remove("state")?;
        if state != *self.state {
            return None;
        }
        if params.contains_key("error") {
            return Some(Err(Error::Declined));
        }
        // Discard other browser fields. In particular, nothing the browser
        // sends gets to select the destination, path or HTTP headers.
        let answer = Answer {
            state,
            code: params.remove("code")?,
        };
        self.accepts(&answer).then_some(Ok(answer))
    }

    pub(super) fn accepts(&self, answer: &Answer) -> bool {
        answer.state == *self.state && valid_code(&answer.code)
    }
}
