//! A synthetic public-client request. The HTTP client never follows a
//! redirect or contacts the provider. Only the local handoff is exercised.

use lil_code_agents::login::{Agent, Browser, Error};
use reqwest::{Client, StatusCode, redirect::Policy};
use std::net::{Ipv4Addr, TcpListener};
use tokio::time::{Duration, timeout};
use url::Url;

const STATE: &str = "test-state-abcdefghijklmnopqrstuvwxyz012345";
const PKCE: &str = "fake-pkce-abcdefghijklmnopqrstuvwxyz0123456";

fn request(port: u16) -> String {
    let mut url = Url::parse("https://claude.com/cai/oauth/authorize").unwrap();
    url.query_pairs_mut().extend_pairs([
        ("client_id", "9d1c250a-e61b-44d9-88ed-5944d1962f5e"),
        ("code", "true"),
        ("response_type", "code"),
        ("redirect_uri", &format!("http://localhost:{port}/callback")),
        ("scope", "org:create_api_key user:profile user:inference user:sessions:claude_code user:mcp_servers user:file_upload user:plugins user:privacy_consents:write org:desktop_config"),
        ("code_challenge", PKCE),
        ("code_challenge_method", "S256"),
        ("state", STATE),
    ]);
    url.into()
}

fn client() -> Client {
    Client::builder()
        .no_proxy()
        .redirect(Policy::none())
        .build()
        .unwrap()
}

fn port() -> u16 {
    TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

#[tokio::test]
async fn reject_unexpected_providers_redirects_and_pkce_before_binding() {
    let url = request(45678);
    for bad in [
        url.replace("claude.com", "claude.com.example.org"),
        url.replace("claude.com", "example.org@claude.com"),
        url.replace("localhost", "remote.example.org"),
        url.replace("callback", "admin"),
        url.replace("code=true", "code=false"),
        url.replace("client_id=", "client_id=other"),
        url.replace("S256", "plain"),
        url.replace(PKCE, "too-short"),
        url.replace(STATE, "bad"),
        url.replace("user%3Aprofile", "admin"),
        format!("{url}&state={STATE}"),
        format!("{url}&redirect_uri=http://localhost:45678/callback"),
        format!("{url}#fragment"),
        request(80),
    ] {
        assert!(matches!(
            Browser::bind(Agent::Claude, &bad).await,
            Err(Error::Unsupported)
        ));
    }
    assert!(matches!(
        Browser::bind(Agent::Codex, &url).await,
        Err(Error::Unsupported)
    ));
    let busy = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    assert!(matches!(
        Browser::bind(Agent::Claude, &request(busy.local_addr().unwrap().port())).await,
        Err(Error::PortBusy)
    ));
}

#[tokio::test]
async fn one_launch_one_matching_callback_and_no_forwarded_browser_fields() {
    let port = port();
    let challenge = request(port);
    let browser = Browser::bind(Agent::Claude, &challenge).await.unwrap();
    let launch = browser.launch_url();
    assert!(!launch.contains(STATE));
    let server = tokio::spawn(browser.wait());
    let http = client();
    let target = format!("http://127.0.0.1:{port}/callback");
    let host = format!("localhost:{port}");
    let valid = format!("{target}?code=temporary&state={STATE}&extra=discard");
    let check = |url: &str| http.get(url).header("Host", &host);
    assert_eq!(
        check(&valid).send().await.unwrap().status(),
        StatusCode::NOT_FOUND
    );
    let response = http.get(&launch).send().await.unwrap();
    assert_eq!(response.status(), StatusCode::FOUND);
    assert_eq!(response.headers()["location"], challenge);
    assert_eq!(response.headers()["cache-control"], "no-store");
    assert_eq!(
        http.get(&launch).send().await.unwrap().status(),
        StatusCode::NOT_FOUND
    );
    for wrong in [
        http.get(&valid),
        check(&valid.replace(STATE, "wrong")),
        check(&format!("{valid}&code=other")),
        check(&valid.replace("temporary", "")),
        check(&valid.replace("callback", "other")),
        http.post(&valid).header("Host", &host),
    ] {
        assert_eq!(wrong.send().await.unwrap().status(), StatusCode::NOT_FOUND);
    }
    let response = check(&valid).send().await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["referrer-policy"], "no-referrer");
    let page = response.text().await.unwrap();
    assert!(page.contains("history.replaceState(null,'','/complete')"));
    assert!(!page.contains("temporary") && !page.contains(STATE));
    let answer = timeout(Duration::from_secs(3), server)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(
        serde_json::to_value(answer).unwrap(),
        serde_json::json!({"state":STATE,"code":"temporary"})
    );
    assert!(check(&valid).send().await.is_err());
}

#[tokio::test]
async fn provider_decline_never_returns_a_code() {
    let port = port();
    let browser = Browser::bind(Agent::Claude, &request(port)).await.unwrap();
    let launch = browser.launch_url();
    let server = tokio::spawn(browser.wait());
    let http = client();
    http.get(launch).send().await.unwrap();
    http.get(format!(
        "http://127.0.0.1:{port}/callback?state={STATE}&error=access_denied&code=ignore"
    ))
    .header("Host", format!("localhost:{port}"))
    .send()
    .await
    .unwrap();
    assert!(matches!(server.await.unwrap(), Err(Error::Declined)));
}
