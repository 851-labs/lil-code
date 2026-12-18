//! Add tooling-specific redaction assertions to the shared CLI test client.
use crate::support::Server;
use serde_json::{Value, json};
use std::{path::Path, time::Duration};

impl Server {
    pub(super) async fn new(profile: &Path) -> Self {
        let mut command = Self::command(profile);
        command.env("LIL_CODE_TEST_SECRET", "test-parent-environment");
        Self::spawn(
            command,
            "disposable tooling profile",
            Duration::from_secs(18),
        )
        .await
    }

    pub(super) async fn call(&self, who: &str, method: &str, params: Value, status: u16) -> Value {
        let reply = self.send(who, method, &params).await;
        let code = reply.status().as_u16();
        let raw = reply.text().await.unwrap();
        assert!(
            !raw.contains("test-parent-environment")
                && !raw.contains("private error")
                && !raw.contains("private metadata")
        );
        let result: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(status, code, "{} {:?}", method, result["error"]);
        result
    }

    pub(super) async fn ok(&self, method: &str, params: Value) -> Value {
        self.call(&self.owner, method, params, 200).await
    }

    pub(super) async fn project(&self, path: &Path, trusted: bool) -> Value {
        let result = self
            .ok(
                "project.register",
                json!({"requestId":uuid::Uuid::new_v4().to_string(),"path":path,"trusted":trusted}),
            )
            .await;
        result["projectId"].clone()
    }
}
