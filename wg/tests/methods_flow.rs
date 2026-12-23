//! Design v2 Phase 1 through the real driver: owner-enabled method cards reach only their role's
//! prompt, and a pinned skill pack that drifted (here: not installed) loses its skills before the
//! call, with the drift journalled.

mod support;
use serde_json::json;
use support::*;

const CARD: &str = "---\nsource: pstack\nupstream: cursor/plugins pstack/skills/principle-subtract-before-you-add/SKILL.md @ 0123abcd\nroles: worker\n---\nDelete dead code before adding the new shape.\n";

fn overlay_with_card() -> std::path::PathBuf {
    let dir = temp("methods-overlay");
    std::fs::create_dir_all(dir.join("prompts/methods")).unwrap();
    std::fs::write(dir.join("prompts/methods/subtract-first.md"), CARD).unwrap();
    dir
}

#[test]
fn the_reader_gets_the_approved_checks_and_the_reviewer_the_kernels_results() {
    let o = run(Opts {
        units: vec![unit("a", json!({}))],
        ..Opts::default()
    });
    assert!(o.prompt("read").contains("- test: npm test\n"));
    assert!(o.prompt("review#1").contains("- check:test exit 0\n"));
    let o = run(Opts {
        units: vec![unit("a", json!({}))],
        approve_checks: false,
        ..Opts::default()
    });
    assert!(!o.prompt("read").contains("The owner approved these"));
}

#[test]
fn an_enabled_card_reaches_its_role_and_no_other() {
    let o = run(Opts {
        units: vec![unit("b", json!({}))],
        overlay: Some(overlay_with_card()),
        config_extra: "[methods]\nworker = [\"subtract-first\"]\n".into(),
        ..Opts::default()
    });
    let work = o.prompt("work:b");
    assert!(work.contains("### subtract-first (from pstack)"), "{work}");
    assert!(work.contains("cannot add, drop or reorder steps"));
    for other in ["read", "challenge", "review#1"] {
        assert!(!o.prompt(other).contains("Method notes"), "{other}");
    }
}

#[test]
fn with_no_cards_on_the_prompts_carry_no_method_notes() {
    let o = run(Opts {
        units: vec![unit("b", json!({}))],
        ..Opts::default()
    });
    assert!(!o.prompt("work:b").contains("Method notes"));
    assert!(!o.prompt("work:b").contains("{{methods}}"));
}

/// The check runs first in `run_task`, so the run ends before any call is paid for.
#[test]
#[should_panic(expected = "method cards: [methods].worker: no method card")]
fn a_card_enabled_but_missing_ends_the_run_before_any_call() {
    run(Opts {
        units: vec![unit("b", json!({}))],
        config_extra: "[methods]\nworker = [\"no-such-card\"]\n".into(),
        ..Opts::default()
    });
}

#[test]
fn a_drifted_pack_runs_without_its_skills_and_the_journal_says_so() {
    let o = run(Opts {
        units: vec![unit("b", json!({}))],
        config_extra:
            "[[skill_pack]]\nplugin = \"mattpocock-skills\"\nversion = \"1.3.1\"\ninvoke = [\"tdd\", \"diagnosing-bugs\", \"code-review\"]\n"
                .into(),
        ..Opts::default()
    });
    let argv = o.call("work:b").argv.join(" ");
    assert!(!argv.contains("Skill(mattpocock-skills:tdd)"), "{argv}");
    let drift: Vec<_> = o
        .journal
        .iter()
        .filter(|e| e["kind"] == "skill_pack_drift")
        .collect();
    assert!(!drift.is_empty());
    assert_eq!(drift[0]["drift"][0]["plugin"], "mattpocock-skills");
    assert_eq!(drift[0]["drift"][0]["installed"], serde_json::Value::Null);
}

#[test]
fn without_packs_the_matt_pocock_skills_stay_allowed() {
    let o = run(Opts {
        units: vec![unit("b", json!({}))],
        ..Opts::default()
    });
    let argv = o.call("work:b").argv.join(" ");
    assert!(argv.contains("Skill(mattpocock-skills:tdd)"), "{argv}");
    assert!(!o.journal.iter().any(|e| e["kind"] == "skill_pack_drift"));
}

const POOL: &str = "[review]\nspecialists = [\"gstack-spec-security\", \"gstack-spec-api-contract\", \"gstack-spec-testing\", \"gstack-spec-cross-cutting\"]\n";

/// Design v2 §5: the kernel picks review specialists from the change's files, never an agent.
#[test]
fn the_kernel_adds_specialists_for_the_files_a_review_sees() {
    let big: &'static str = Box::leak(
        (0..250)
            .map(|i| format!("+line {i}\n"))
            .collect::<String>()
            .into_boxed_str(),
    );
    let o = run(Opts {
        units: vec![unit("b", json!({ "files": ["src/session/store.js"] }))],
        changed: [("check:L1", vec!["src/session/store.js"])]
            .into_iter()
            .collect(),
        diffs: [("check:L1", big)].into_iter().collect(),
        config_extra: POOL.into(),
        ..Opts::default()
    });
    let review = o.prompt("review#1");
    assert!(review.contains("Specialist notes"), "{review}");
    assert!(review.contains("### gstack-spec-security (from gstack)"));
    assert!(review.contains("### gstack-spec-testing (from gstack)"));
    assert!(review.contains("### gstack-spec-cross-cutting (from gstack)"));
    assert!(!review.contains("gstack-spec-api-contract"));
    assert!(!o.prompt("work:b").contains("Specialist notes"));
    let picked: Vec<_> = o
        .journal
        .iter()
        .filter(|e| e["kind"] == "specialists")
        .collect();
    assert_eq!(picked[0]["diff_lines"], 250);
}

#[test]
fn without_a_pool_a_review_gets_no_specialists() {
    let o = run(Opts {
        units: vec![unit("b", json!({ "files": ["src/session/store.js"] }))],
        changed: [("check:L1", vec!["src/session/store.js"])]
            .into_iter()
            .collect(),
        ..Opts::default()
    });
    assert!(!o.prompt("review#1").contains("Specialist notes"));
}

#[test]
#[should_panic(expected = "is not a specialist card")]
fn a_pool_naming_an_unknown_specialist_is_refused_at_load() {
    run(Opts {
        units: vec![unit("b", json!({}))],
        config_extra: "[review]\nspecialists = [\"pstack-unslop\"]\n".into(),
        ..Opts::default()
    });
}
