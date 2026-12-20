use super::{SAMPLE, Server, prerequisites, text};
use serde_json::json;

#[tokio::test]
async fn partial_turns_keep_safe_output_and_resume_after_provider_errors() {
    if !prerequisites() {
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let cwd = root.path().join("demo");
    std::fs::create_dir(&cwd).unwrap();
    let mut server = Server::boot(&root.path().join("state")).await;
    let project = server
        .ok("project.register", json!({"path":cwd,"trusted":true}))
        .await;
    let account = server
        .ok(
            "account.save",
            json!({"agent":"opencode","name":"Scripted","auth":"apiKey","credential":SAMPLE}),
        )
        .await;
    let thread = server
        .ok(
            "thread.start",
            json!({
                "agent":"opencode","projectId":project["projectId"],"accountId":account["accountId"],
                "model":"openai/test","prompt":"hello","access":"read"
            }),
        )
        .await;
    server.until(&thread, "completed").await;

    for (prompt, expected) in [
        ("partial-rate", Some("rate_limited")),
        ("partial-quota", Some("usage_limit")),
        ("partial-timeout", Some("timeout")),
        ("partial-auth", Some("reauth_required")),
        ("partial-unknown", Some("worker_failed")),
        ("limited", Some("worker_failed")),
        ("partial-cancelled", None),
        ("partial-request-cancelled", None),
    ] {
        let receipt = server.next(&thread, prompt).await;
        let status = if expected.is_some() {
            "failed"
        } else {
            "interrupted"
        };
        let snapshot = server.until(&receipt, status).await;
        assert_eq!(snapshot["turns"][0]["error"], json!(expected), "{prompt}");
        assert_eq!(text(&snapshot), "partial", "{prompt}");
        assert_eq!(snapshot["pending"], json!([]), "{prompt}");
    }
    server.reply(&thread, "resume-check", "resumed").await;
    server.child.kill().await.unwrap();
}
