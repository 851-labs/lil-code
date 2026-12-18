//! Check the dependency boundaries Cargo actually builds. Test-only peers may
//! use Axum or inspect a disposable database without pulling either into the CLI.
#![forbid(unsafe_code)]

use serde::Deserialize;
use std::{path::PathBuf, process::Command};

#[derive(Deserialize)]
struct Workspace {
    packages: Vec<Package>,
}

#[derive(Deserialize)]
struct Package {
    name: String,
    manifest_path: PathBuf,
    dependencies: Vec<Dependency>,
    targets: Vec<Target>,
}

#[derive(Deserialize)]
struct Dependency {
    name: String,
    kind: Option<String>,
}

#[derive(Deserialize)]
struct Target {
    name: String,
    kind: Vec<String>,
    src_path: PathBuf,
}

fn workspace() -> Workspace {
    let result = Command::new(env!("CARGO"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args([
            "metadata",
            "--no-deps",
            "--locked",
            "--offline",
            "--format-version",
            "1",
        ])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    serde_json::from_slice(&result.stdout).unwrap()
}

#[test]
fn one_executable_and_public_tests_beside_each_crate() {
    let mut binaries = vec![];
    for package in workspace().packages {
        let tests = package.manifest_path.parent().unwrap().join("tests");
        let mut public_tests = false;
        for target in package.targets {
            if target.kind == ["bin"] {
                binaries.push(target.name);
            } else if target.kind == ["test"] {
                assert!(
                    target.src_path.starts_with(&tests),
                    "Keep {} in {}",
                    target.name,
                    tests.display()
                );
                public_tests = true;
            }
        }
        assert!(
            public_tests,
            "Exercise {} through its public API under tests/",
            package.name
        );
    }
    assert_eq!(binaries, ["lil-code"]);
}

#[test]
fn production_dependencies_keep_storage_networking_and_the_cli_separate() {
    for package in workspace().packages {
        for dependency in package.dependencies.iter().filter(|d| d.kind.is_none()) {
            // The executable may start the HTTP server and use the public
            // client. It should not reach around either to operate a profile.
            if package.name == "lil-code" && dependency.name.starts_with("lil-code-") {
                assert!(
                    matches!(
                        dependency.name.as_str(),
                        "lil-code-client" | "lil-code-server" | "lil-code-protocol"
                    ),
                    "CLI bypasses the public API through {}",
                    dependency.name
                );
            }
            let owner = match dependency.name.as_str() {
                "rusqlite" => "lil-code-store",
                "iroh" => "lil-code-transport",
                "axum" | "lil-code-runtime" => "lil-code-server",
                "lil-code-client" | "lil-code-server" => "lil-code",
                _ => continue,
            };
            assert_eq!(
                package.name, owner,
                "{} belongs in {owner}",
                dependency.name
            );
        }
    }
}
