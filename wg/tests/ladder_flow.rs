//! Design v2 §4.3 through the real driver: a failure that comes back although memory held a rule
//! for it needs a fix above `doc`. Without one the report and the journal name the sig.

mod support;
use serde_json::{json, Value};
use std::sync::Arc;
use support::*;

fn recurring(answer: Answer) -> Out {
    let memory = json!({ "version": 1, "runs": 2, "nextId": 2, "checks": ["npm test"], "models": {},
        "rules": [{ "id": "r1", "text": "Auth redirects return 302", "scope": "worker", "sig": B_SIG,
                    "a": 3, "b": 1 }] });
    run(Opts {
        units: vec![unit("b", json!({}))],
        memory: Some(memory.to_string()),
        checker: Arc::new(|label: &str, _: &str, n| {
            (label == "check:L1" && n == 1).then(|| B_FAIL.to_string())
        }),
        answer,
        ..Opts::default()
    })
}

#[test]
fn a_failure_that_came_back_under_a_rule_with_only_prose_climbs_the_ladder() {
    let o = recurring(Arc::new(|_: &str, _: &str| None));
    assert_eq!(o.result["fixLadder"][0]["sig"], B_SIG, "{}", o.result);
    assert!(o.journal.iter().any(|e| e["kind"] == "fix_ladder"));
}

#[test]
fn an_automated_check_for_the_recurring_sig_settles_it() {
    let o = recurring(Arc::new(|label: &str, _: &str| {
        (label == "learn").then(|| {
            json!({ "rules": [{ "sig": B_SIG, "text": "Redirect handlers return 302", "scope": "worker" }],
                    "proposals": [{ "category": "automated-check", "proposal": "an eslint rule",
                                    "evidence": "e", "sig": B_SIG, "checkName": "redirects",
                                    "level": "test" }] })
        })
    }));
    assert_eq!(o.result["fixLadder"], json!([]), "{}", o.result);
    assert_eq!(o.result["proposals"][0]["level"], "test");
}

#[test]
fn a_first_failure_needs_no_climb() {
    let o = run(Opts {
        units: vec![unit("b", json!({}))],
        checker: Arc::new(|label: &str, _: &str, n| {
            (label == "check:L1" && n == 1).then(|| B_FAIL.to_string())
        }),
        ..Opts::default()
    });
    assert_eq!(o.result["fixLadder"], Value::Array(vec![]), "{}", o.result);
}
