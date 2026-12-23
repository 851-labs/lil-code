#![forbid(unsafe_code)]

use lil_code_protocol::{Grant, Issue, Scope};
use serde_json::{from_value, json, to_value};

#[test]
fn project_restrictions_and_scope_checks_are_independent() {
    let grant: Grant = from_value(json!({
        "clientId":"c1", "scopes":["read", "run"], "projectId":"p1", "accountId":"a1"
    }))
    .unwrap();
    assert!(grant.allows("discover"));
    assert!(grant.allows("read"));
    assert!(grant.allows("run"));
    assert!(!grant.allows("approve"));
    assert!(!grant.allows("admin"));
    assert!(grant.permits("p1"));
    assert!(!grant.permits("p10"));
    assert!(!grant.unrestricted());
    assert!(grant.permits_thread(Some("p1"), Some("a1")));
    assert!(!grant.permits_thread(Some("p1"), Some("a2")));
    assert!(!grant.permits_thread(Some("p2"), Some("a1")));
    assert!(!grant.permits_thread(Some("p1"), None));
    assert!(!grant.permits_thread(None, Some("a1")));
    assert_eq!(grant.account_id.as_deref(), Some("a1"));
}

#[test]
fn an_account_without_a_project_is_limited_to_that_accounts_folderless_threads() {
    let grant: Grant = from_value(json!({
        "clientId":"c1", "scopes":["read", "run"], "accountId":"a1"
    }))
    .unwrap();
    assert!(!grant.unrestricted());
    assert!(!grant.permits("p1"));
    assert!(grant.permits_thread(None, Some("a1")));
    assert!(!grant.permits_thread(None, Some("a2")));
    assert!(!grant.permits_thread(None, None));
    assert!(!grant.permits_thread(Some("p1"), Some("a1")));
}

#[test]
fn ordinary_readers_keep_their_project_or_group_visibility() {
    let mut grant: Grant = from_value(json!({"clientId":"reader","scopes":["read"]})).unwrap();
    assert!(grant.unrestricted());
    assert!(grant.permits("p1"));
    assert!(grant.permits_thread(None, Some("a1")));
    assert!(grant.permits_thread(Some("p1"), None));
    assert!(!grant.allows("run"));
    grant.project_id = Some("p1".into());
    assert!(!grant.unrestricted());
    assert!(!grant.permits_thread(None, Some("a1")));
    assert!(grant.permits_thread(Some("p1"), Some("a1")));
    assert!(grant.permits_thread(Some("p1"), Some("a2")));
    assert!(grant.permits_thread(Some("p1"), None));
}

#[test]
fn owner_and_implicit_discovery_permissions_cannot_be_issued() {
    let owner: Grant = from_value(json!({"clientId":"owner", "scopes":["admin"]})).unwrap();
    assert!(owner.allows("approve"));
    assert!(owner.allows("terminal"));
    assert!(owner.permits("any-project"));
    assert!(owner.permits_thread(None, None));
    for scope in ["admin", "discover"] {
        let request = json!({"requestId":"r1", "scopes":["read", scope]});
        assert!(from_value::<Issue>(request).is_err());
    }
}

#[test]
fn client_scope_names_round_trip_without_implicitly_confirming_shell_access() {
    let request = json!({
        "requestId":"r1", "projectId":"p1",
        "scopes":["read","organize","run","approve","fileRead","fileWrite","git","mcp","extension","terminal"]
    });
    let issue: Issue = from_value(request.clone()).unwrap();
    assert!(!issue.allow_host_shell);
    let names: Vec<_> = issue.scopes.iter().copied().map(Scope::as_str).collect();
    assert_eq!(to_value(names).unwrap(), request["scopes"]);
    assert_eq!(to_value(issue.scopes).unwrap(), request["scopes"]);
}
