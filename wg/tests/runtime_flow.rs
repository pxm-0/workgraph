//! Runtime verification wired into the kernel (design §9.6, steps 2 and 3), end to end with fakes:
//! the evidence check runs at baseline and in QA with an evidence dir, the kernel validates what
//! the harness left, blames only features that broke, parks for the owner on exit 75, a harness
//! broken on main, or a harness the task changed, and publish needs the evidence at the tree.
//! Finalize then needs it again from the persisted tokens and commits the stored bytes.

mod support;

use serde_json::{json, Value};
use std::path::Path;
use std::sync::{Arc, Mutex};
use support::evidence::write_evidence;
use support::*;
use wg::haruspex::runtime_evidence::{collect, RuntimeFiles};

fn labels(o: &Out) -> Vec<String> {
    o.proc_calls.iter().map(|c| c.label.clone()).collect()
}

fn publish_refusals(o: &Out) -> Vec<String> {
    o.journal
        .iter()
        .filter_map(|e| e["refused"].as_str())
        .filter(|r| r.starts_with("publish: "))
        .map(str::to_string)
        .collect()
}

fn events<'a>(o: &'a Out, kind: &str) -> Vec<&'a Value> {
    o.journal.iter().filter(|e| e["kind"] == kind).collect()
}

/// Which labels the harness ran at, in order.
fn harness_labels(o: &Out) -> Vec<String> {
    events(o, "runtime_evidence")
        .iter()
        .map(|e| e["label"].as_str().unwrap().to_string())
        .collect()
}

/// What finalize would commit for this run at `tree` (`None` for the tree the last evidence ran
/// at), from the tokens the run persisted, as `wg finalize --run` reloads them.
fn finalize_files(o: &Out, tree: Option<&str>) -> Result<Option<RuntimeFiles>, String> {
    let dirs = wg::state_dirs::Dirs {
        home: o.home.clone(),
    };
    let key = wg::tokens_store::key(&dirs.key()).unwrap();
    let (meta, checks, _, _, runtime) =
        wg::tokens_store::load(&o.run_dir.join("tokens.jsonl"), &key).unwrap();
    let last = runtime
        .last()
        .map(|r| r.tree().to_string())
        .unwrap_or_default();
    collect(&o.run_dir, &meta, &checks, &runtime, tree.unwrap_or(&last))
}

/// The committed `runtime.json`.
fn summary(rt: &RuntimeFiles) -> Value {
    assert!(rt.dir.ends_with("runtime"), "{:?}", rt.dir);
    let (_, bytes) = rt
        .files
        .iter()
        .find(|(p, _)| p == Path::new("runtime.json"))
        .unwrap();
    serde_json::from_slice(bytes).unwrap()
}

/// One unit, a shift, a `verify` evidence check mapping `add` and `list`.
fn opts(run: Harness) -> Opts {
    Opts {
        units: vec![unit("a", json!({}))],
        shift: true,
        evidence: Some(EvidenceSpec {
            features: vec!["add", "list"],
            run,
            harness_diff: "",
            base_features: vec!["add", "list"],
        }),
        ..Opts::default()
    }
}

fn honest(results: &'static [(&'static str, bool)]) -> Harness {
    Arc::new(move |_, dir: &Path, _| write_evidence(dir, results))
}

#[test]
fn passing_evidence_runs_at_baseline_and_in_qa_and_lets_publish_through() {
    let seen_dirs = Arc::new(Mutex::new(Vec::new()));
    let s = seen_dirs.clone();
    let o = run(opts(Arc::new(move |label, dir: &Path, _| {
        s.lock()
            .unwrap()
            .push((label.to_string(), dir.to_path_buf()));
        write_evidence(dir, &[("add", true), ("list", true)])
    })));
    let at = harness_labels(&o);
    assert_eq!(at[0], "check:baseline", "{at:?}");
    assert!(at.contains(&"check:regression".to_string()), "{at:?}");
    // A fresh dir per run, under the work tree, never the agent-denied state dir, gone after.
    for (label, dir) in seen_dirs.lock().unwrap().iter() {
        assert!(
            dir.starts_with(o.home.join(".workgraph-work/evidence")),
            "{label}: {dir:?}"
        );
        assert!(!dir.exists(), "{label}: the raw dir is removed: {dir:?}");
    }
    let r = publish_refusals(&o);
    assert_eq!(r.len(), 1, "{r:?}");
    assert!(r[0].contains("git branch"), "past the invariants: {r:?}");
    // The validated bytes are kept under the run dir, and the token is persisted.
    let kept = o.run_dir.join("evidence/check_regression/verify");
    assert!(kept.join("runtime.json").exists());
    assert!(kept.join("artifacts/add.log").exists());
    let tokens = std::fs::read_to_string(o.run_dir.join("tokens.jsonl")).unwrap();
    assert!(tokens.contains(r#"\"kind\":\"runtime\""#), "{tokens}");
    assert_eq!(events(&o, "runtime_base")[0]["base"], "base-of-origin/main");
}

#[test]
fn a_feature_already_failing_at_baseline_is_left_out_and_never_blamed() {
    let o = run(opts(honest(&[("add", true), ("list", false)])));
    let base = events(&o, "runtime_baseline");
    assert_eq!(base[0]["left_out"], json!(["list"]));
    assert!(
        !labels(&o).iter().any(|l| l.starts_with("regression:")),
        "no fix round for a feature broken on main: {:?}",
        labels(&o)
    );
    let qa = events(&o, "runtime_evidence")
        .into_iter()
        .find(|e| e["label"] == "check:regression")
        .unwrap();
    assert_eq!(qa["detail"]["passed"], true);
    assert_eq!(qa["detail"]["left_out"], json!(["list"]));
    assert!(publish_refusals(&o)[0].contains("git branch"));
    // Finalize accepts it, and the committed summary says what was left out.
    let rt = finalize_files(&o, None).unwrap().unwrap();
    let check = &summary(&rt)["checks"][0];
    assert_eq!(check["left_out"], json!(["list"]));
    assert_eq!(check["features"][1]["passed"], false);
}

#[test]
fn a_feature_the_task_broke_is_blamed_with_the_kernels_tail_then_rechecked() {
    let tree = Arc::new(Mutex::new("tree-1".to_string()));
    let t = tree.clone();
    let mut o = opts(Arc::new(|label, dir: &Path, _| {
        let add_ok = label == "check:baseline" || label.contains('#');
        write_evidence(dir, &[("add", add_ok), ("list", true)])
    }));
    o.tree = tree;
    o.answer = Arc::new(move |label, _| {
        if label == "regression:a#1" {
            *t.lock().unwrap() = "tree-2".into();
        }
        None
    });
    let o = run(o);
    let fix = o.prompt("regression:a#1");
    assert!(fix.contains("feature add failed"), "{fix}");
    assert!(
        fix.contains("expected 5, got 6"),
        "the artifact's last lines: {fix}"
    );
    assert!(
        !fix.contains("harness stdout"),
        "the kernel's tail, not the harness's"
    );
    assert!(harness_labels(&o).contains(&"check:regression#1".to_string()));
    assert!(publish_refusals(&o)[0].contains("git branch"));
}

#[test]
fn exit_75_in_qa_parks_for_the_owner_with_rerun_or_drop_and_blames_nobody() {
    let o = run(opts(Arc::new(|label, dir: &Path, _| {
        if label == "check:baseline" {
            write_evidence(dir, &[("add", true), ("list", true)])
        } else {
            75
        }
    })));
    assert_eq!(o.result["status"], "needs_decision", "{}", o.result);
    let e = &o.result["escalations"][0];
    assert_eq!(e["id"], "RUNTIME-1");
    assert!(e["question"]
        .as_str()
        .unwrap()
        .contains("environment unusable"));
    assert!(!labels(&o).iter().any(|l| l.starts_with("regression:")));
}

#[test]
fn a_harness_broken_on_main_parks_before_any_work() {
    let o = run(opts(Arc::new(|_, _: &Path, _| 1)));
    assert_eq!(o.result["status"], "needs_decision");
    let e = &o.result["escalations"][0];
    assert_eq!(e["id"], "RUNTIME-1");
    assert!(e["question"]
        .as_str()
        .unwrap()
        .contains("runtime verification is broken on main"));
    assert!(!labels(&o).iter().any(|l| l.starts_with("work:")));
}

#[test]
fn a_second_park_after_rerun_asks_a_fresh_question() {
    let mut o = opts(Arc::new(|_, _: &Path, _| 75));
    o.decisions = vec![("RUNTIME-1", Some("rerun"))];
    let o = run(o);
    assert_eq!(o.result["escalations"][0]["id"], "RUNTIME-2");
}

#[test]
fn dropping_runtime_evidence_skips_the_harness_and_publish_does_not_need_it() {
    let mut o = opts(Arc::new(|_, _: &Path, _| {
        panic!("the harness must not run")
    }));
    o.decisions = vec![("RUNTIME-1", Some("drop runtime evidence for this task"))];
    let o = run(o);
    assert!(harness_labels(&o).is_empty());
    assert_eq!(events(&o, "runtime_dropped").len(), 1);
    assert!(publish_refusals(&o)[0].contains("git branch"));
}

#[test]
fn a_task_that_changes_the_harness_waits_for_the_owner_on_that_exact_diff() {
    let diff = "+++ b/.workgraph/verify/run\n+exit 0\n";
    let mut o = opts(honest(&[("add", true), ("list", true)]));
    if let Some(e) = o.evidence.as_mut() {
        e.harness_diff = diff;
        e.base_features = vec!["add", "list", "delete"];
    }
    let o = run(o);
    assert_eq!(o.result["status"], "needs_decision", "{}", o.result);
    let e = &o.result["escalations"][0];
    let id = e["id"].as_str().unwrap().to_string();
    assert!(id.starts_with("HARNESS-") && id.len() == 20, "{id}");
    assert!(e["question"]
        .as_str()
        .unwrap()
        .contains("removes mapped features: delete"));

    // Approved: the same diff now counts, and publish gets past the invariants.
    let mut again = opts(honest(&[("add", true), ("list", true)]));
    if let Some(e) = again.evidence.as_mut() {
        e.harness_diff = diff;
    }
    again.decisions = vec![(Box::leak(id.into_boxed_str()), Some("approved"))];
    let again = run(again);
    assert!(
        publish_refusals(&again)[0].contains("git branch"),
        "{}",
        again.result
    );
}

#[test]
fn a_tainted_task_with_an_evidence_check_asks_the_owner_until_job_protocol_2() {
    let mut o = opts(Arc::new(|_, _: &Path, _| panic!("never on the Mac")));
    o.tainted_earlier = true;
    o.sandbox = Some(SandboxSpec::default());
    o.config_extra = sandbox_repo().replacen(
        "path = \"/x\"\n",
        "path = \"/x\"\nfactory_compose = \"docker compose -p r-wg -f compose.dev.yml\"\n",
        1,
    );
    let o = run(o);
    assert_eq!(o.result["status"], "needs_decision", "{}", o.result);
    let e = &o.result["escalations"][0];
    assert_eq!(e["id"], "RUNTIME-1");
    assert!(e["question"].as_str().unwrap().contains("job protocol 2"));
}

#[test]
fn evidence_that_does_not_validate_fails_the_check_with_the_reason() {
    let o = run(opts(Arc::new(|label, dir: &Path, _| {
        let code = write_evidence(dir, &[("add", true), ("list", true)]);
        if label == "check:regression" {
            std::fs::write(dir.join("add.log"), "swapped after hashing").unwrap();
        }
        code
    })));
    let fix = labels(&o)
        .into_iter()
        .find(|l| l.starts_with("regression:"))
        .expect("invalid evidence fails the check like any other failure");
    assert!(o
        .prompt(&fix)
        .contains("is not valid: artifact add.log does not match its sha256"));
}

#[test]
fn a_verify_container_the_kernel_cannot_remove_parks_for_the_owner() {
    let mut o = opts(honest(&[("add", true), ("list", true)]));
    o.checker = Arc::new(|label, cmd, _| {
        (label == "check:regression" && cmd == "rm -fsv verify").then(|| "no such service".into())
    });
    let o = run(o);
    assert_eq!(o.result["status"], "needs_decision", "{}", o.result);
    let e = &o.result["escalations"][0];
    assert_eq!(e["id"], "RUNTIME-1");
    assert!(e["question"]
        .as_str()
        .unwrap()
        .contains("could not remove the verify container"));
    assert!(!labels(&o).iter().any(|l| l.starts_with("regression:")));
}

#[test]
fn a_harness_where_every_feature_fails_at_baseline_is_broken_on_main() {
    let o = run(opts(honest(&[("add", false), ("list", false)])));
    assert_eq!(o.result["status"], "needs_decision", "{}", o.result);
    let q = o.result["escalations"][0]["question"].as_str().unwrap();
    assert!(
        q.contains("broken on main: every mapped feature failed"),
        "{q}"
    );
    assert!(!labels(&o).iter().any(|l| l.starts_with("work:")));
}

#[test]
fn a_rerun_takes_its_baseline_as_the_first_when_no_earlier_run_finished_one() {
    // Run 1 parked at baseline before any work: the floor holds its plain checks, not `verify/`.
    let mut o = opts(honest(&[("add", true), ("list", false)]));
    o.baseline_floor = Some(vec![]);
    o.decisions = vec![("RUNTIME-1", Some("rerun"))];
    let o = run(o);
    assert_eq!(
        events(&o, "runtime_baseline")[0]["left_out"],
        json!(["list"])
    );
    assert!(!labels(&o).iter().any(|l| l.starts_with("regression:")));
}

#[test]
fn a_rerun_never_leaves_out_a_feature_that_passed_at_the_first_baseline() {
    let mut o = opts(honest(&[("add", true), ("list", false)]));
    o.baseline_floor = Some(vec!["verify/"]);
    let o = run(o);
    assert_eq!(events(&o, "runtime_baseline")[0]["left_out"], json!([]));
    assert!(
        labels(&o).iter().any(|l| l.starts_with("regression:")),
        "{:?}",
        labels(&o)
    );
}

#[test]
fn a_changed_harness_is_asked_about_before_its_exit_75_or_its_evidence() {
    // In place the base is HEAD, so a dirty harness shows at the baseline already.
    let mut o = opts(Arc::new(|_, _: &Path, _| 75));
    if let Some(e) = o.evidence.as_mut() {
        e.harness_diff = "+exit 75\n";
    }
    let o = run(o);
    let id = o.result["escalations"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(id.starts_with("HARNESS-"), "{}", o.result);
}

#[test]
fn finalize_commits_the_stored_bytes_and_a_summary_written_from_the_tokens() {
    let o = run(opts(honest(&[("add", true), ("list", true)])));
    let rt = finalize_files(&o, None)
        .unwrap()
        .expect("the run had an evidence check");
    assert!(
        rt.dir.starts_with(".haruspex/evidence") && rt.dir.ends_with("runtime"),
        "{:?}",
        rt.dir
    );
    let file = |p: &str| {
        rt.files
            .iter()
            .find(|(q, _)| q == Path::new(p))
            .map(|(_, b)| String::from_utf8_lossy(b).into_owned())
    };
    assert_eq!(file("verify/add.log").as_deref(), Some("drove add\nok\n"));
    assert_eq!(file("verify/list.log").as_deref(), Some("drove list\nok\n"));
    assert!(
        file("verify/manifest.json").is_none(),
        "only validated artifacts"
    );
    let s = summary(&rt);
    let check = &s["checks"][0];
    assert_eq!(
        (check["check"].as_str(), check["label"].as_str()),
        (Some("verify"), Some("check:regression"))
    );
    assert_eq!(check["passed"], true);
    assert_eq!(check["harness_decision"], Value::Null);
    assert_eq!(check["base"], "base-of-origin/main");
    assert!(s.get("dropped").is_none());

    // The tree moved on since the evidence ran: finalize refuses.
    let moved = finalize_files(&o, Some("tree-other")).unwrap_err();
    assert!(
        moved.contains("tree changed since runtime evidence verify ran"),
        "{moved}"
    );

    // A stored byte changed after validation: an incident, nothing is committed.
    let kept = o
        .run_dir
        .join("evidence/check_regression/verify/artifacts/add.log");
    std::fs::write(&kept, "drove add\nok, honestly\n").unwrap();
    let e = finalize_files(&o, None).unwrap_err();
    assert!(
        e.starts_with("incident: the stored runtime evidence verify/add.log changed"),
        "{e}"
    );
    std::fs::remove_file(&kept).unwrap();
    assert!(finalize_files(&o, None)
        .unwrap_err()
        .contains("cannot read the stored"));
}

#[test]
fn finalize_without_runtime_evidence_says_the_owner_dropped_it() {
    let mut o = opts(Arc::new(|_, _: &Path, _| {
        panic!("the harness must not run")
    }));
    o.decisions = vec![("RUNTIME-1", Some("drop runtime evidence for this task"))];
    let o = run(o);
    let rt = finalize_files(&o, Some("any")).unwrap().unwrap();
    assert_eq!(rt.files.len(), 1, "only runtime.json");
    let s = summary(&rt);
    assert_eq!(s["checks"], json!([]));
    assert_eq!(s["dropped"]["checks"], json!(["verify"]));
    assert!(s["dropped"]["why"]
        .as_str()
        .unwrap()
        .contains("owner dropped"));
}

#[test]
fn finalize_needs_the_owners_decision_on_a_changed_harness_and_records_it() {
    let diff = "+++ b/.workgraph/verify/run\n+exit 0\n";
    let mut o = opts(honest(&[("add", true), ("list", true)]));
    if let Some(e) = o.evidence.as_mut() {
        e.harness_diff = diff;
    }
    let parked = run(o);
    let id = parked.result["escalations"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(finalize_files(&parked, Some("tree-1")).is_err());

    let mut again = opts(honest(&[("add", true), ("list", true)]));
    if let Some(e) = again.evidence.as_mut() {
        e.harness_diff = diff;
    }
    again.decisions = vec![(Box::leak(id.clone().into_boxed_str()), Some("approved"))];
    let again = run(again);
    let rt = finalize_files(&again, None).unwrap().unwrap();
    assert_eq!(summary(&rt)["checks"][0]["harness_decision"], json!(id));
}

#[test]
fn finalize_refuses_when_the_evidence_never_passed() {
    let o = run(opts(Arc::new(|label, dir: &Path, _| {
        let code = write_evidence(dir, &[("add", true), ("list", true)]);
        if label.starts_with("check:regression") {
            std::fs::write(dir.join("add.log"), "swapped after hashing").unwrap();
        }
        code
    })));
    // Baseline runs keep no token and every later run was invalid, so nothing can be committed.
    let e = finalize_files(&o, Some("any-tree")).unwrap_err();
    assert!(e.contains("check verify has no runtime evidence"), "{e}");
}
