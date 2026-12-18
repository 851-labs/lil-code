//! Common status and JSON assertions for suites that need no raw-body checks.
use crate::support::Server;
use reqwest::StatusCode;
use serde_json::Value;

impl Server {
    pub(crate) async fn post(
        &self,
        token: &str,
        method: &str,
        params: &Value,
    ) -> (StatusCode, Value) {
        let reply = self.send(token, method, params).await;
        (reply.status(), reply.json().await.expect("JSON response"))
    }

    pub(crate) async fn ok_as(&self, token: &str, method: &str, params: Value) -> Value {
        let (status, body) = self.post(token, method, &params).await;
        assert_eq!(
            status,
            StatusCode::OK,
            "{method} {:?}",
            body["error"]["code"]
        );
        body
    }

    pub(crate) async fn ok(&self, method: &str, params: Value) -> Value {
        self.ok_as(&self.owner, method, params).await
    }

    pub(crate) async fn reject(&self, method: &str, params: Value, code: &str) {
        self.reject_as(&self.owner, method, params, code).await;
    }

    pub(crate) async fn reject_as(&self, token: &str, method: &str, params: Value, code: &str) {
        let (status, body) = self.post(token, method, &params).await;
        assert!(status.is_client_error(), "{method} returned {status}");
        assert_eq!(body["error"]["code"], code, "{method}");
    }
}
