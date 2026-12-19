//! The controller only sees an instance ID and a secret control key. The
//! second client only receives a project-scoped HTTP bearer.
use super::{LIMIT, Profile};
use lil_code_client::Client;
use serde_json::{Value, json};
use std::{fs, time::Duration};
use tokio::time::{sleep, timeout};

impl Profile {
    pub(super) async fn api(&self, id: &str, method: &str, params: Value) -> Result<Value, String> {
        let input = format!("{}\n{params}", self.auth());
        self.run("api", &["--instance", id, "call", method, "-"], &input)
            .await
    }
}

pub(super) struct Managed {
    pub(super) profile: Profile,
    pub(super) id: String,
    pub(super) url: String,
    pub(super) reader: String,
    pub(super) project_id: String,
}

impl Managed {
    pub(super) async fn start() -> Self {
        let profile = Profile::new();
        let ready = profile.launch().await.unwrap();
        let id = ready["instanceId"].as_str().unwrap().to_owned();
        let url = ready["url"].as_str().unwrap().to_owned();
        let checkout = profile.home.path().join("project");
        fs::create_dir(&checkout).unwrap();
        let project = profile
            .api(
                &id,
                "project.register",
                json!({
                    "requestId":"register","path":checkout,"trusted":true
                }),
            )
            .await
            .unwrap();
        let project_id = project["projectId"].as_str().unwrap().to_owned();
        let grant = profile
            .api(
                &id,
                "client.issue",
                json!({
                    "requestId":"grant","projectId":project_id,"scopes":["read","run"]
                }),
            )
            .await
            .unwrap();
        let reader = grant["token"].as_str().unwrap().to_owned();
        Self {
            profile,
            id,
            url,
            reader,
            project_id,
        }
    }

    pub(super) fn client(&self) -> Client {
        Client::new(&self.url, self.reader.clone())
            .unwrap()
            .with_limits(LIMIT, 1 << 20)
    }

    pub(super) async fn api(&self, method: &str, params: Value) -> Value {
        self.profile.api(&self.id, method, params).await.unwrap()
    }

    pub(super) async fn stop(&self) -> bool {
        match self.profile.stop(&self.id).await {
            Ok(result) => {
                assert_eq!(result, json!({"state":"stopped"}));
                true
            }
            Err(error) => {
                assert!(error.contains("Service busy"), "{error}");
                false
            }
        }
    }

    pub(super) async fn restart(&mut self) {
        self.profile.wait_vacant().await;
        let new = self.profile.launch().await.unwrap();
        assert_ne!(self.id, new["instanceId"]);
        self.id = new["instanceId"].as_str().unwrap().to_owned();
        self.url = new["url"].as_str().unwrap().to_owned();
    }

    pub(super) async fn cleanup(&self) {
        if self.profile.discover().await["state"] == "ready" {
            timeout(LIMIT, async {
                while !self.stop().await {
                    sleep(Duration::from_millis(20)).await;
                }
            })
            .await
            .expect("Service did not become idle");
        }
        self.profile.wait_vacant().await;
    }
}

#[tokio::test]
async fn managed_pairing_can_accept_a_private_invitation_at_provisioning_time() {
    let founder = Managed::start().await;
    let member = Managed::start().await;
    let invite = founder
        .api("device.invite", json!({"requestId":"managed-invite"}))
        .await;
    let secret = invite["code"].as_str().unwrap();
    let input = format!("{}\n{secret}\n", member.profile.auth());
    let stale = member
        .profile
        .run(
            "pair",
            &["--instance", "incorrect", "join", "--code-stdin"],
            &input,
        )
        .await
        .unwrap_err();
    assert!(!stale.contains(secret));
    let joined = member
        .profile
        .run(
            "pair",
            &["--instance", &member.id, "join", "--code-stdin"],
            &input,
        )
        .await
        .unwrap();
    assert_eq!(joined, json!({"ok":true}));
    let members = member.api("device.list", json!({})).await;
    let owner = founder.api("device.list", json!({})).await;
    assert_eq!(members["founderId"], owner["deviceId"]);
    assert_eq!(members["devices"].as_array().unwrap().len(), 2);
    assert!(member.stop().await);
    assert!(founder.stop().await);
}
