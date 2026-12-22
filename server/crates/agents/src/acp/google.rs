//! Gemini CLI and Antigravity use different ACP authentication and model
//! interfaces. Neither provider receives project or host tool permissions.

use super::Policy;

pub(super) enum Google {
    Gemini,
    Antigravity,
}

impl Policy for Google {
    fn allows_model(&self, model: &str) -> bool {
        gemini_model(model)
    }

    fn auth_method(&self) -> Option<&'static str> {
        match self {
            // Gemini CLI reads the pinned authentication method in its private home.
            Self::Gemini => None,
            Self::Antigravity => Some("gemini-api-key"),
        }
    }

    fn legacy_models(&self) -> bool {
        matches!(self, Self::Gemini)
    }
}

/// Accept plain Gemini model IDs only. The chosen agent must independently
/// advertise the exact model before it receives any prompt.
pub fn gemini_model(model: &str) -> bool {
    model.len() <= 128
        && model.strip_prefix("gemini-").is_some_and(|id| {
            id.starts_with(|c: char| c.is_ascii_alphanumeric())
                && id.ends_with(|c: char| c.is_ascii_alphanumeric())
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.'))
        })
}
