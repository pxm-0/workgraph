//! Flaky check triage, Phase 1: with `[limits].flake_reruns`, the kernel reruns a failed check at
//! the same tree. A check flaky at the baseline stays in the gate and its later flakes count as
//! passed; a flake that appears only after an edit counts as failed and goes to the Fixer.

mod support;

use serde_json::{json, Value};
use std::sync::Arc;
use support::*;

const RERUN: &str = "flake_reruns = 1";

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

/// Fails `label`'s attempts whose per-label count is in `fails`.
fn fails_at(label: &'static str, fails: &'static [u32]) -> Checker {
    Arc::new(move |l, _, n| (l == label && fails.contains(&n)).then(|| B_FAIL.to_string()))
}

fn attempts(o: &Out, label: &str) -> Vec<Value> {
    o.journal
        .iter()
        .filter(|e| e["kind"] == "checks_run" && e["label"] == label)
        .map(|e| e["results"][0]["attempts"].clone())
        .collect()
}

#[test]
fn reruns_are_off_by_default_so_one_failure_still_goes_to_the_fixer() {
    let o = run(Opts {
        units: vec![unit("a", json!({}))],
        checker: fails_at("check:L1", &[1]),
        ..Opts::default()
    });
    assert!(o.calls.contains(&"fix:a#1".to_string()));
    assert_eq!(attempts(&o, "check:L1"), [json!([1]), json!([0])]);
    assert_eq!(o.result["flakyChecks"], json!([]));
}

#[test]
fn a_check_flaky_at_the_baseline_stays_in_the_gate_and_its_later_flake_costs_no_fixer() {
    let checker: Checker = Arc::new(|l, _, n| {
        ((l == "check:baseline" || l == "check:L1") && n == 1).then(|| B_FAIL.to_string())
    });
    let o = run(Opts {
        units: vec![unit("a", json!({}))],
        checker,
        config_extra: RERUN.into(),
        ..Opts::default()
    });
    assert_eq!(
        o.result["checks"],
        json!(["test"]),
        "today it would be left out"
    );
    assert_eq!(o.result["checksAlreadyFailing"], json!([]));
    assert_eq!(
        o.calls,
        s(&[
            "read",
            "challenge",
            "check:baseline",
            "work:a",
            "check:L1",
            "review#1"
        ]),
        "no Fixer, and nothing for Learn to turn into a rule"
    );
    assert_eq!(attempts(&o, "check:L1"), [json!([1, 0])]);
    assert_eq!(o.result["status"], "ready_for_review");
    assert_eq!(o.result["verified"], true);
    let flaky = o.result["flakyChecks"].as_array().unwrap();
    assert_eq!(flaky.len(), 2);
    assert!(flaky
        .iter()
        .all(|f| f["counted"] == "passed" && f["attempts"] == json!([1, 0])));
}

#[test]
fn a_flake_that_appears_only_after_an_edit_counts_as_failed_and_the_fixer_is_told() {
    let o = run(Opts {
        units: vec![unit("a", json!({}))],
        checker: fails_at("check:L1", &[1]),
        config_extra: RERUN.into(),
        ..Opts::default()
    });
    assert!(o.calls.contains(&"fix:a#1".to_string()));
    assert!(
        o.prompt("fix:a#1")
            .contains("intermittent: failed 1 of 2 attempts at this tree"),
        "the Fixer hears it may be a race"
    );
    assert_eq!(
        o.result["flakyChecks"][0],
        json!({ "name": "test", "label": "check:L1", "tree": o.result["flakyChecks"][0]["tree"],
                "attempts": [1, 0], "counted": "failed" })
    );
}

#[test]
fn a_failure_on_every_attempt_is_real_and_a_baseline_one_is_still_left_out() {
    let o = run(Opts {
        units: vec![unit("a", json!({}))],
        checks: vec![("test", "npm test"), ("lint", "npm run lint")],
        checker: Arc::new(|l, cmd, n| {
            (cmd == "npm run lint" || (l == "check:L1" && n <= 2)).then(|| B_FAIL.to_string())
        }),
        config_extra: RERUN.into(),
        ..Opts::default()
    });
    assert_eq!(o.result["checksAlreadyFailing"], json!(["lint"]));
    assert!(o.calls.contains(&"fix:a#1".to_string()));
    assert!(!o.prompt("fix:a#1").contains("intermittent"));
    assert_eq!(o.result["flakyChecks"], json!([]));
    assert_eq!(o.result["status"], "ready_for_review");
}
