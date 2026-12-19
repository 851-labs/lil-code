//! Launch a synthetic native CLI with a disposable operating-system home.
//! The test runner never reads or mutates credentials in its own home.
#![cfg(target_os = "linux")]

use lil_code_agents::{
    Providers,
    login::{Agent, Answer, Error, Session, Verified},
};
use std::{env, fs, os::unix::fs::PermissionsExt, path::PathBuf, process::Command};

#[test]
fn subscription_is_activated_only_after_verification_and_commit() {
    if env::var_os("LIL_CODE_FIXTURE_CHILD").is_some() {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(exercise());
        return;
    }
    let root = tempfile::tempdir().unwrap();
    fs::set_permissions(root.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let binary = root.path().join("fixture");
    assert!(
        Command::new("rustc")
            .args(["--edition=2024", "tests/fixtures/sign_in.rs", "-o"])
            .arg(&binary)
            .status()
            .unwrap()
            .success()
    );
    fs::set_permissions(&binary, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(
        Command::new(env::current_exe().unwrap())
            .env_clear()
            .env("HOME", root.path())
            .env("LIL_CODE_FIXTURE_CHILD", "1")
            .env("LIL_CODE_TOKEN", "synthetic")
            .env("ANTHROPIC_API_KEY", "synthetic")
            .status()
            .unwrap()
            .success()
    );
}

fn answer(state: &str) -> Answer {
    serde_json::from_value(serde_json::json!({"code":"once","state":state})).unwrap()
}

async fn authorize(providers: &Providers) -> Verified {
    Session::begin(Agent::Claude, providers)
        .await
        .unwrap()
        .finish(answer("test-state-abcdefghijklmnopqrstuvwxyz012345"))
        .await
        .unwrap()
}

async fn exercise() {
    let home = PathBuf::from(env::var_os("HOME").unwrap());
    let root = home.join(".local/share/lil-code/claude");
    let login = root.join(".credentials.json");
    let mut providers = Providers {
        claude: Some(home.join("fixture")),
        ..Default::default()
    };
    assert!(matches!(
        Session::begin(Agent::Claude, &providers).await,
        Err(Error::Unavailable)
    ));
    providers.network = true;
    let pending = Session::begin(Agent::Claude, &providers).await.unwrap();
    assert!(matches!(
        Session::begin(Agent::Claude, &providers).await,
        Err(Error::Busy)
    ));
    pending.cancel().await;
    assert_eq!(root.read_dir().unwrap().count(), 0);
    let pending = Session::begin(Agent::Claude, &providers).await.unwrap();
    assert!(matches!(
        pending.finish(answer("unrelated")).await,
        Err(Error::Failed)
    ));
    assert_eq!(root.read_dir().unwrap().count(), 0);
    let staged = authorize(&providers).await;
    assert!(!login.exists());
    let installed = staged.install().unwrap();
    assert_eq!(fs::read(&login).unwrap(), b"synthetic");
    drop(installed);
    assert!(!login.exists());
    // A separate native login that does not take Lil Code's lock can win
    // during verification. Publication must still never replace its file.
    let racing = authorize(&providers).await;
    fs::write(&login, b"external").unwrap();
    assert!(matches!(racing.install(), Err(Error::Occupied)));
    assert_eq!(fs::read(&login).unwrap(), b"external");
    fs::remove_file(&login).unwrap();
    authorize(&providers).await.install().unwrap().commit();
    assert!(matches!(
        Session::begin(Agent::Claude, &providers).await,
        Err(Error::Occupied)
    ));
    assert_eq!(root.read_dir().unwrap().count(), 1);
    assert_eq!(fs::read(login).unwrap(), b"synthetic");
}
