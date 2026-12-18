use super::{Interrupted, Outcome};

#[test]
fn provider_errors_only_publish_known_status_codes() {
    for code in [
        "reauth_required",
        "resume_unavailable",
        "model_unavailable",
        "sandbox_unavailable",
        "usage_limit",
        "rate_limited",
        "timeout",
    ] {
        assert_eq!(
            Outcome::provider_error(anyhow::anyhow!(code)),
            Outcome::Failed(code)
        );
    }
    assert_eq!(
        Outcome::provider_error(anyhow::anyhow!("reauth_required: private provider details")),
        Outcome::Failed("worker_failed")
    );
    assert_eq!(
        Outcome::provider_error(anyhow::Error::new(Interrupted).context("private context")),
        Outcome::Interrupted
    );
}
