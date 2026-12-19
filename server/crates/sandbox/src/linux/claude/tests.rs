use super::{DIRECTORY, check_directory, native_binary, protected};
use std::{
    fs::{self, DirBuilder, Permissions},
    os::unix::fs::{DirBuilderExt, PermissionsExt, symlink},
    path::Path,
};

#[test]
fn new_profiles_cannot_land_inside_the_login_through_an_alias() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let login = root.join(DIRECTORY);
    let parent = login.parent().unwrap();
    let profile = parent.join("profile");
    assert!(!protected(&profile, &login).unwrap());
    assert!(protected(parent, &login).unwrap());
    assert!(protected(&login, &login).unwrap());
    fs::create_dir_all(&login).unwrap();
    let alias = root.join("alias");
    symlink(&login, &alias).unwrap();
    assert!(protected(&alias.join("not/created"), &login).unwrap());
    assert!(!login.join("not").exists());
    assert!(!protected(&profile, &login).unwrap());
    fs::create_dir(&profile).unwrap();
    assert!(!protected(&profile, &login).unwrap());
}

#[test]
fn only_a_private_unaliased_login_is_eligible() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    fs::set_permissions(&home, Permissions::from_mode(0o700)).unwrap();
    let source = home.join(DIRECTORY);
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&source)
        .unwrap();
    let placeholder = source.join(".credentials.json");
    let alias = home.join("other");
    assert!(check_directory(&source).is_err());
    fs::write(&placeholder, b"test").unwrap();
    fs::set_permissions(&placeholder, Permissions::from_mode(0o600)).unwrap();
    check_directory(&source).unwrap();
    for (path, mode, restore) in [
        (source.as_path(), 0o750, 0o700),
        (source.parent().unwrap(), 0o770, 0o700),
        (placeholder.as_path(), 0o640, 0o600),
        (placeholder.as_path(), 0o400, 0o600),
    ] {
        fs::set_permissions(path, Permissions::from_mode(mode)).unwrap();
        assert!(check_directory(&source).is_err());
        fs::set_permissions(path, Permissions::from_mode(restore)).unwrap();
    }
    fs::hard_link(&placeholder, &alias).unwrap();
    assert!(check_directory(&source).is_err());
    fs::remove_file(&alias).unwrap();
    fs::rename(&placeholder, &alias).unwrap();
    symlink(alias, &placeholder).unwrap();
    assert!(check_directory(&source).is_err());
    let redirect = home.join("redirect");
    symlink(&source, &redirect).unwrap();
    assert!(check_directory(&redirect).is_err());
}

#[test]
fn a_shell_wrapper_or_shared_writable_executable_cannot_get_a_login() {
    let dir = tempfile::tempdir().unwrap();
    let executable = dir.path().join("claude");
    fs::write(&executable, b"#!/bin/sh\nexit 0\n").unwrap();
    fs::set_permissions(&executable, Permissions::from_mode(0o700)).unwrap();
    assert!(native_binary(&executable).is_err());
    fs::copy(std::env::current_exe().unwrap(), &executable).unwrap();
    fs::set_permissions(&executable, Permissions::from_mode(0o770)).unwrap();
    assert!(native_binary(&executable).is_err());
    fs::set_permissions(&executable, Permissions::from_mode(0o700)).unwrap();
    native_binary(&executable).unwrap();
    assert!(native_binary(Path::new("/")).is_err());
}
