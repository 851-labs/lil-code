use super::*;

#[test]
fn sandbox_never_downgrades_read_only_or_extends_access() {
    let cwd = Path::new("/checkout");
    let read = json!({"type":"readOnly","networkAccess":false});
    let edit = json!({"type":"workspaceWrite","networkAccess":false,"writableRoots":[cwd]});
    assert!(matches_sandbox(&read, false, cwd));
    assert!(matches_sandbox(&edit, true, cwd));
    assert!(!matches_sandbox(&edit, false, cwd));
    for mut policy in [read, edit] {
        let write = policy["type"] == "workspaceWrite";
        policy["networkAccess"] = json!(true);
        assert!(!matches_sandbox(&policy, write, cwd));
        policy["networkAccess"] = json!(false);
        policy["writableRoots"] = json!([cwd, "/"]);
        assert!(!matches_sandbox(&policy, write, cwd));
    }
}

#[test]
fn only_explicit_sign_out_after_login_or_a_rejected_login_requires_authentication() {
    let signed_out = json!({"method":"account/updated","params":{"authMode":null}});
    assert!(check_account(&signed_out, false).is_ok());
    assert_eq!(
        check_account(&signed_out, true).unwrap_err().to_string(),
        "reauth_required"
    );
    let rejected = json!({
        "method":"account/login/completed",
        "params":{"success":false,"error":"private provider error"}
    });
    assert_eq!(
        check_account(&rejected, false).unwrap_err().to_string(),
        "reauth_required"
    );
    let signed_in = json!({"method":"account/updated","params":{"authMode":"apikey"}});
    assert!(check_account(&signed_in, true).is_ok());
}
