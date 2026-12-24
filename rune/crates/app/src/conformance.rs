//! The client covers exactly what the server offers, and the app itself
//! exercised each method. `scripts/conformance.sh` runs both halves.

use crate::{features::FEATURES, testing::Ui};
use lil_rune_core::protocol::Catalog;
use std::collections::{BTreeMap, BTreeSet};

/// Methods whose success needs something a test can't have. Each still has a
/// control, and a test drives it and handles the server's rejection.
const ATTEMPTED_ONLY: &[(&str, &str)] = &[];

fn owned() -> Vec<&'static str> {
    FEATURES
        .iter()
        .flat_map(|feature| feature.methods.iter().copied())
        .collect()
}

#[test]
fn each_server_method_has_exactly_one_owner() {
    let ui = Ui::start();
    let live: Catalog = serde_json::from_value(ui.call("api.list", serde_json::json!({}))).unwrap();
    let mut live: BTreeSet<_> = live.methods.into_iter().map(|m| m.name).collect();
    live.insert("events".into());
    let owned = owned();
    let unique: BTreeSet<_> = owned.iter().map(|name| (*name).to_owned()).collect();
    assert_eq!(unique.len(), owned.len(), "a method has two owners");
    assert_eq!(unique, live);
}

#[test]
#[ignore = "scripts/conformance.sh runs this after every other test"]
fn the_app_exercised_every_method() {
    let path = std::env::var("LIL_RUNE_LEDGER_READ").expect("run scripts/conformance.sh");
    let ledger = std::fs::read_to_string(path).unwrap();
    let mut seen = BTreeMap::<&str, BTreeSet<&str>>::new();
    for (method, outcome) in ledger.lines().filter_map(|line| line.split_once('\t')) {
        seen.entry(method).or_default().insert(outcome);
    }
    let waived: BTreeMap<_, _> = ATTEMPTED_ONLY.iter().copied().collect();
    let mut gaps = vec![];
    for method in owned() {
        let outcomes = seen.get(method).cloned().unwrap_or_default();
        let ok = outcomes.contains("ok");
        match waived.get(method) {
            None if !ok => gaps.push(format!("{method}: {outcomes:?}")),
            Some(_) if ok => gaps.push(format!("{method}: works now, so remove its exception")),
            Some(why) if outcomes.is_empty() => gaps.push(format!("{method}: never sent ({why})")),
            _ => {}
        }
    }
    let proven = owned().len() - waived.len();
    println!(
        "{proven} methods succeeded, {} only attempted",
        waived.len()
    );
    assert!(gaps.is_empty(), "{} gaps:\n{}", gaps.len(), gaps.join("\n"));
}
