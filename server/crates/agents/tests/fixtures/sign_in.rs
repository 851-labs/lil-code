//! Synthetic Claude CLI. No provider connection, API key or usable token.
use std::{
    env, fs,
    io::{BufRead, BufReader, Write},
    net::{Ipv4Addr, TcpListener},
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::Command,
};

fn main() {
    let home = PathBuf::from(env::var_os("CLAUDE_CONFIG_DIR").unwrap());
    let file = home.join(".credentials.json");
    let args: Vec<_> = env::args().skip(1).collect();
    assert!(env::var_os("LIL_CODE_TOKEN").is_none());
    assert!(env::var_os("ANTHROPIC_API_KEY").is_none());
    assert_eq!(fs::read_dir(".").unwrap().count(), 0);
    if args == ["auth", "status", "--json"] {
        assert_eq!(fs::read(&file).unwrap(), b"synthetic");
        println!(
            r#"{{"loggedIn":true,"authMethod":"claude.ai","apiProvider":"firstParty","subscriptionType":"pro"}}"#
        );
        return;
    }
    assert_eq!(args, ["auth", "login", "--claudeai"]);
    assert!(!file.exists());
    let server = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = server.local_addr().unwrap().port();
    let url = format!(
        concat!(
            "https://claude.com/cai/oauth/authorize?code=true&response_type=code",
            "&client_id=9d1c250a-e61b-44d9-88ed-5944d1962f5e",
            "&redirect_uri=http%3A%2F%2Flocalhost%3A{}%2Fcallback",
            "&scope=org:create_api_key+user:profile+user:inference+user:sessions:claude_code+user:mcp_servers+user:file_upload+user:plugins+user:privacy_consents:write+org:desktop_config",
            "&code_challenge=fake-pkce-abcdefghijklmnopqrstuvwxyz0123456&code_challenge_method=S256",
            "&state=test-state-abcdefghijklmnopqrstuvwxyz012345"
        ),
        port
    );
    assert!(
        Command::new(env::var_os("BROWSER").unwrap())
            .arg(url)
            .status()
            .unwrap()
            .success()
    );
    let (mut stream, _) = server.accept().unwrap();
    let line = BufReader::new(&mut stream).lines().next().unwrap().unwrap();
    assert!(line.starts_with("GET /callback?code=once&state=test-state-"));
    fs::write(&file, b"synthetic").unwrap();
    fs::set_permissions(file, fs::Permissions::from_mode(0o600)).unwrap();
    stream.write_all(b"HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1/ignore\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
}
