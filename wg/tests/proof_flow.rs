//! Design v2 Phase 3 through the real driver: a bugfix's repro and a refactor's pin run once with
//! only the proof unit built. A proof that held joins the gate; one that did not stops the run,
//! and the task is never verified.

mod support;
use serde_json::{json, Value};
use std::sync::Arc;
use support::*;

const CHECKS: [(&str, &str); 2] = [("test", "npm test"), ("lint", "npm run lint")];

fn proof_units() -> Vec<Value> {
    vec![
        unit("r", json!({ "files": ["tests/r.test.js"] })),
        unit("b", json!({ "dependsOn": ["r"] })),
    ]
}

fn proved(playbook: &str, checker: Checker) -> Out {
    run(Opts {
        units: proof_units(),
        checks: CHECKS.to_vec(),
        checker,
        reading_extra: json!({ "playbook": playbook, "proof": { "unit": "r", "check": "test" } }),
        ..Opts::default()
    })
}

fn labels(o: &Out) -> Vec<&str> {
    o.journal
        .iter()
        .filter(|e| e["kind"] == "proof")
        .filter_map(|e| e["label"].as_str())
        .collect()
}

#[test]
fn a_repro_that_fails_before_the_fix_holds_and_joins_the_gate() {
    let o = proved(
        "bugfix",
        Arc::new(|label: &str, cmd: &str, _| {
            (label == "prove:L1" && cmd == "npm test").then(|| "FAIL repro".to_string())
        }),
    );
    assert_eq!(labels(&o), ["prove:L1"]);
    let proof = &o.result["haruspex"]["proof"];
    assert_eq!(proof["held"], true, "{}", o.result);
    assert_eq!(proof["mustFail"], true);
    assert_eq!(o.result["haruspex"]["playbook"], "bugfix");
    assert_eq!(o.result["verified"], true, "{}", o.result);
    let worked: Vec<&String> = o.calls.iter().filter(|c| c.starts_with("work:")).collect();
    assert_eq!(worked, ["work:r", "work:b"]);
}

#[test]
fn a_repro_that_already_passes_stops_the_run_unverified() {
    let o = proved("bugfix", Arc::new(|_: &str, _: &str, _| None));
    assert_eq!(o.result["haruspex"]["proof"]["held"], false);
    assert_eq!(o.result["verified"], false, "{}", o.result);
    assert!(!o.calls.iter().any(|c| c == "work:b"), "{:?}", o.calls);
    let stuck = o.result["stuck"].to_string();
    assert!(stuck.contains("does not reproduce the bug"), "{}", o.result);
}

#[test]
fn a_repro_of_a_check_failing_at_baseline_proves_nothing() {
    let o = proved(
        "bugfix",
        Arc::new(|label: &str, cmd: &str, _| {
            (cmd == "npm test" && (label == "check:baseline" || label == "prove:L1"))
                .then(|| "FAIL".to_string())
        }),
    );
    assert_eq!(o.result["haruspex"]["proof"]["held"], false);
    assert!(o.result["stuck"].to_string().contains("proves nothing"));
}

#[test]
fn a_refactor_pin_must_pass_on_unchanged_code() {
    let held = proved("refactor", Arc::new(|_: &str, _: &str, _| None));
    assert_eq!(held.result["haruspex"]["proof"]["held"], true);
    assert_eq!(held.result["verified"], true, "{}", held.result);
    let broken = proved(
        "refactor",
        Arc::new(|label: &str, _: &str, _| (label == "prove:L1").then(|| "FAIL pin".to_string())),
    );
    assert_eq!(broken.result["haruspex"]["proof"]["held"], false);
    assert!(broken.result["stuck"]
        .to_string()
        .contains("does not describe today's behavior"));
}

#[test]
fn a_proof_check_that_is_no_check_of_the_reading_is_refused() {
    let o = run(Opts {
        units: proof_units(),
        checks: CHECKS.to_vec(),
        reading_extra: json!({ "playbook": "bugfix", "proof": { "unit": "r", "check": "nope" } }),
        ..Opts::default()
    });
    assert_eq!(o.result["status"], "failed", "{}", o.result);
    assert!(!o.calls.iter().any(|c| c.starts_with("work:")));
}

#[test]
fn a_proof_check_the_task_does_not_require_needs_the_owner() {
    let mut checks: Vec<Value> = CHECKS
        .iter()
        .map(|(n, c)| json!({ "name": n, "command": c }))
        .collect();
    checks.push(json!({ "name": "repro", "command": "npm test -- r" }));
    let o = run(Opts {
        units: proof_units(),
        checks: CHECKS.to_vec(),
        reading_extra: json!({ "playbook": "bugfix", "checks": checks,
                               "proof": { "unit": "r", "check": "repro" } }),
        ..Opts::default()
    });
    assert_eq!(o.result["status"], "needs_decision", "{}", o.result);
    assert!(o.result.to_string().contains("PROOF"), "{}", o.result);
    assert!(!o.calls.iter().any(|c| c.starts_with("work:")));
}

#[test]
fn a_feature_reading_has_no_proof_run() {
    let o = run(Opts {
        units: vec![unit("b", json!({}))],
        checks: CHECKS.to_vec(),
        ..Opts::default()
    });
    assert!(labels(&o).is_empty());
    assert_eq!(o.result["haruspex"]["playbook"], "feature");
    assert_eq!(o.result["haruspex"]["proof"], Value::Null);
    assert_eq!(o.result["verified"], true, "{}", o.result);
}

fn reviewed_with_repro(checker: Checker) -> Out {
    run(Opts {
        units: vec![unit("b", json!({}))],
        checks: CHECKS.to_vec(),
        checker,
        review: Arc::new(|n| {
            if n == 1 {
                json!({ "passed": false, "criteria": [], "findings": [{
                    "id": "RF-1", "severity": "high", "file": "src/b.js", "summary": "empty input crashes",
                    "repro": { "command": "npm test -- -t empty", "output": "TypeError: empty input",
                               "expected": "[]" } }] })
            } else {
                pass()
            }
        }),
        ..Opts::default()
    })
}

fn fix_prompt(o: &Out) -> String {
    o.prompt("fix:b#r1").to_string()
}

#[test]
fn a_review_repro_the_rerun_proves_reaches_the_fixer() {
    let o = reviewed_with_repro(Arc::new(|label: &str, _: &str, _| {
        label
            .starts_with("repro:review#1")
            .then(|| "1 failing\nTypeError: empty input\n".to_string())
    }));
    let repros = &o.result["reviewRepros"];
    assert_eq!(repros[0]["id"], "RF-1", "{}", o.result);
    assert_eq!(repros[0]["proven"], true);
    assert!(fix_prompt(&o).contains("npm test -- -t empty"));
    assert_eq!(o.result["status"], "ready_for_review", "{}", o.result);
}

#[test]
fn a_refuted_review_repro_is_recorded_and_the_finding_still_blocks() {
    let o = reviewed_with_repro(Arc::new(|_: &str, _: &str, _| None));
    let repros = &o.result["reviewRepros"];
    assert_eq!(repros[0]["proven"], false, "{}", o.result);
    assert!(repros[0]["reason"].as_str().unwrap().contains("exited 0"));
    let fix = fix_prompt(&o);
    assert!(fix.contains("empty input crashes"));
    assert!(!fix.contains("npm test -- -t empty"), "{fix}");
}

const BENCH: &str = "[[check]]\nrepo = \"o/r\"\nname = \"bench\"\nproject = \"npm run bench\"\nfactory = \"npm run bench\"\nkind = \"bench\"\n[perf]\nmin_gain = 0.1\nruns = 3\n";

fn perf(config_extra: &str, final_ms: f64) -> Out {
    run(Opts {
        units: vec![unit("b", json!({}))],
        checks: CHECKS.to_vec(),
        config_extra: config_extra.into(),
        checker: Arc::new(move |label: &str, cmd: &str, _| {
            (cmd == "npm run bench").then(|| {
                let ms = if label == "bench:base" {
                    100.0
                } else {
                    final_ms
                };
                format!("PASS:warmup\nmean {ms}ms\n")
            })
        }),
        reading_extra: json!({ "playbook": "perf" }),
        ..Opts::default()
    })
}

#[test]
fn a_perf_task_is_verified_only_when_its_bench_beats_the_base() {
    let fast = perf(BENCH, 80.0);
    let b = &fast.result["haruspex"]["bench"];
    assert_eq!(
        (b["base"].as_f64(), b["final"].as_f64()),
        (Some(100.0), Some(80.0)),
        "{}",
        fast.result
    );
    assert_eq!(fast.result["verified"], true, "{}", fast.result);
    let slow = perf(BENCH, 95.0);
    assert_eq!(
        slow.result["verified"], false,
        "5% is under the 10% asked for"
    );
    let labels: Vec<&str> = slow
        .journal
        .iter()
        .filter(|e| e["kind"] == "bench")
        .filter_map(|e| e["label"].as_str())
        .collect();
    assert_eq!(labels, ["bench:base", "bench:final"]);
}

#[test]
fn a_perf_task_without_a_bench_check_asks_the_owner() {
    let o = perf("", 80.0);
    assert_eq!(o.result["status"], "needs_decision", "{}", o.result);
    assert!(o.result.to_string().contains("BENCH"));
}
