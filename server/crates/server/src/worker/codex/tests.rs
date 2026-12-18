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
