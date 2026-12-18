use super::*;

#[test]
fn alternate_mount_paths_cannot_hide_directory_overlap() {
    let s = Setup::new();
    let real = s.home.canonicalize().unwrap();
    let alias = Path::new("/System/Volumes/Data").join(real.strip_prefix("/").unwrap());
    if alias.is_dir() {
        assert!(overlaps(s._root.path(), &alias).unwrap());
        assert!(overlaps(&alias, s._root.path()).unwrap());
        assert!(!overlaps(&s.cwd, &alias).unwrap());
    }
}

#[test]
fn network_is_opt_in_and_paths_are_separate_arguments() {
    let s = Setup::new();
    for network in [false, true] {
        let cmd = s.shell("true", false, network).unwrap();
        let args: Vec<_> = cmd.as_std().get_args().collect();
        let policy = args.windows(2).find(|pair| pair[0] == "-p").unwrap()[1]
            .to_str()
            .unwrap();
        assert_eq!(policy.contains("network-outbound"), network);
        assert!(policy.contains("(deny default)"));
        assert!(!policy.contains("(allow default)"));
    }
}

#[test]
fn only_online_app_server_gets_the_system_ca_file() {
    let s = Setup::new();
    for mode in ["app-server", "acp", "other"] {
        for network in [false, true] {
            let cmd = command(
                Path::new("/bin/sh"),
                &[mode],
                &s.cwd,
                &s.home,
                false,
                network,
            )
            .unwrap();
            let expected = (mode == "app-server" && network)
                .then_some(std::ffi::OsStr::new("/private/etc/ssl/cert.pem"));
            for key in ["CODEX_CA_CERTIFICATE", "SSL_CERT_FILE"] {
                let actual = cmd
                    .as_std()
                    .get_envs()
                    .find(|(name, _)| *name == key)
                    .and_then(|(_, value)| value);
                assert_eq!(actual, expected, "{mode} network={network} {key}");
            }
        }
    }
}

#[test]
fn codex_can_consult_managed_preferences_without_network_or_keychain_access() {
    let s = Setup::new();
    for mode in ["app-server", "acp", "other"] {
        let cmd = command(Path::new("/bin/sh"), &[mode], &s.cwd, &s.home, false, false).unwrap();
        let args: Vec<_> = cmd.as_std().get_args().collect();
        let policy = args.windows(2).find(|pair| pair[0] == "-p").unwrap()[1]
            .to_str()
            .unwrap();
        for rule in [
            "com.apple.cfprefsd.agent",
            "com.apple.cfprefsd.daemon",
            "apple.cfprefs.",
            "com.openai.codex",
        ] {
            assert_eq!(policy.contains(rule), mode == "app-server");
        }
        assert!(!policy.contains("user-preference-write"));
        assert!(!policy.contains("securityd"));
        assert!(!policy.contains("network-outbound"));
    }
}

#[tokio::test]
async fn macos_can_start_an_isolated_node_fixture() {
    if !Path::new("/opt/homebrew/bin/node").is_file() {
        return;
    }
    let s = Setup::new();
    let script = s.home.join("script.mjs");
    fs::write(
        &script,
        "#!/usr/bin/env node\nconsole.log('fixture ready')\n",
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
    let output = command(&script, &[], &s.cwd, &s.home, false, false)
        .unwrap()
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .await
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"fixture ready\n");
}

#[tokio::test]
async fn only_network_enabled_acp_can_start_a_private_local_service() {
    if !Path::new("/opt/homebrew/bin/node").is_file() {
        return;
    }
    let s = Setup::new();
    let script = s.home.join("service.mjs");
    fs::write(
        &script,
        r#"#!/usr/bin/env node
import http from 'node:http'
import {randomBytes} from 'node:crypto'
const secret = randomBytes(32).toString('base64url')
const local = http.createServer((req, res) => {
  res.statusCode = req.headers.authorization === 'Bearer ' + secret ? 204 : 401
  res.end()
})
local.on('error', e => process.exit(e.code === 'EPERM' || e.code === 'EACCES' ? 7 : 8))
local.listen(0, '127.0.0.1', () => {
  http.get({host: '127.0.0.1', port: local.address().port, headers: {Authorization: 'Bearer ' + secret}}, res => {
    local.close()
    process.exit(res.statusCode === 204 ? 0 : 9)
  })
})
"#,
    ).unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
    for (arg, network, expected) in [("acp", false, 7), ("app-server", true, 7), ("acp", true, 0)] {
        let mut cmd = command(&script, &[arg], &s.cwd, &s.home, false, network).unwrap();
        let output = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            cmd.stderr(Stdio::piped()).output(),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(
            output.status.code(),
            Some(expected),
            "{arg} network={network} {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn unsigned_fixture_cannot_enable_native_login_access() {
    let s = Setup::new();
    let scratch = s._root.path().join("empty");
    DirBuilder::new().mode(0o700).create(&scratch).unwrap();
    let unsigned = s._root.path().join("unsigned");
    fs::write(&unsigned, "#!/bin/sh\nexit 0\n").unwrap();
    fs::set_permissions(&unsigned, fs::Permissions::from_mode(0o700)).unwrap();
    let result = command(&unsigned, CLAUDE_ARGS, &scratch, &s.home, false, true);
    assert!(
        result
            .unwrap_err()
            .to_string()
            .contains("signed native Claude")
    );
    let cmd = command(&unsigned, CLAUDE_ARGS, &scratch, &s.home, false, false).unwrap();
    for arg in cmd.as_std().get_args() {
        let arg = arg.to_string_lossy();
        assert!(!arg.contains("LOGIN_DB"));
        assert!(!arg.contains("securityd"));
        assert!(!arg.contains("network-outbound"));
    }
}
