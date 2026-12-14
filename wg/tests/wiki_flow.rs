//! Design v2 §7.4 and §7.5 through the real driver: knowledge pages reach Read, Challenge and
//! Learn as fenced data, and Learn's edits are written only when `[wiki].knowledge` is on and
//! each one checks out against the repo.

mod support;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;
use support::*;
use wg_factory::api::{KnowledgeEdit, KnowledgeOp};

const ON: &str = "[wiki]\nknowledge = true\n";
const SEEDED: &str = "Redirects return 302 because the proxy rewrites 301.";

fn git(repo: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@localhost",
        ])
        .args(args)
        .current_dir(repo)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

/// A committed repo with `src/api/a.rs`, and a wiki holding one decision page about it.
fn seeded() -> Setup {
    Arc::new(|repo: &Path, memory: &Path| {
        std::fs::create_dir_all(repo.join("src/api")).unwrap();
        std::fs::write(repo.join("src/api/a.rs"), "fn a() {}\n").unwrap();
        git(repo, &["init", "-q"]);
        git(repo, &["add", "-A"]);
        git(repo, &["commit", "-q", "-m", "init"]);
        let head = git(repo, &["rev-parse", "HEAD"]);
        let empty = json!({ "version": 1, "runs": 1, "nextId": 1, "checks": [], "rules": [], "models": {} });
        let page = KnowledgeEdit {
            op: KnowledgeOp::Create,
            page: "decision/why-302".into(),
            paths: vec!["src/api".into()],
            sources: vec![format!("commit:{head}")],
            body: SEEDED.into(),
        };
        wg::wiki::write_with(&wg::wiki::dir_for(memory), &empty, &[page], &head).unwrap();
    })
}

fn learning(config: &str) -> Out {
    let wiki = json!([
        { "op": "create", "page": "map/api", "paths": ["src/api"], "sources": ["run:run-abc123"],
          "body": "Request handlers live in src/api, one file per route." },
        { "op": "create", "page": "map/gone", "paths": ["src/gone"], "sources": ["run:run-abc123"],
          "body": "Nothing here." },
    ]);
    run(Opts {
        units: vec![unit("b", json!({}))],
        config_extra: config.into(),
        setup: Some(seeded()),
        checker: Arc::new(|label: &str, _: &str, n| {
            (label == "check:L1" && n == 1).then(|| B_FAIL.to_string())
        }),
        answer: Arc::new(move |label: &str, _: &str| {
            (label == "learn")
                .then(|| json!({ "rules": [], "proposals": [], "wiki": wiki.clone() }))
        }),
        ..Opts::default()
    })
}

fn wiki_dir(o: &Out) -> std::path::PathBuf {
    wg::wiki::dir_for(
        &wg::state_dirs::Dirs {
            home: o.home.clone(),
        }
        .memory("o__r"),
    )
}

fn refused(o: &Out) -> Vec<(String, String)> {
    o.journal
        .iter()
        .filter(|e| e["kind"] == "wiki_edit_refused")
        .map(|e| {
            let d = if e["data"].is_object() { &e["data"] } else { e };
            (
                d["page"].as_str().unwrap_or("").to_string(),
                d["why"].as_str().unwrap_or("").to_string(),
            )
        })
        .collect()
}

#[test]
fn knowledge_reaches_read_challenge_and_learn_and_learn_writes_checked_pages() {
    let o = learning(ON);
    for label in ["read", "learn"] {
        let p = &o.call(label).prompt;
        assert!(p.contains("Repo knowledge (data"), "{label}");
        assert!(p.contains(SEEDED), "{label}");
    }
    for c in o.proc_calls.iter().filter(|c| c.prompt.contains(SEEDED)) {
        assert!(
            ["read", "challenge", "learn"]
                .iter()
                .any(|r| c.label.starts_with(r)),
            "{} saw the wiki",
            c.label
        );
    }
    assert!(o
        .call("learn")
        .prompt
        .contains("This run's source is run:run-abc123."));
    let written: Vec<&Value> = o
        .journal
        .iter()
        .filter(|e| e["kind"] == "wiki_written")
        .collect();
    assert_eq!(written.len(), 1, "{:?}", o.journal);
    let r = refused(&o);
    assert_eq!(r.len(), 1, "{r:?}");
    assert_eq!(r[0].0, "map/gone");
    assert!(r[0].1.contains("does not exist"));
    let w = wiki_dir(&o);
    let page = std::fs::read_to_string(w.join("map/api.md")).unwrap();
    assert!(
        page.contains("kind = \"map\"") && page.contains("one file per route"),
        "{page}"
    );
    assert!(!w.join("map/gone.md").exists());
    assert!(wg::wiki::lint::lint(&w, &[]).unwrap().is_empty());
}

#[test]
fn knowledge_is_off_by_default() {
    let o = learning("");
    assert!(!o.call("read").prompt.contains("Repo knowledge"));
    assert!(!o.call("learn").prompt.contains("This run's source"));
    let r = refused(&o);
    assert_eq!(r.len(), 2, "{r:?}");
    assert!(r.iter().all(|(_, why)| why.contains("[wiki].knowledge")));
    assert!(!wiki_dir(&o).join("map/api.md").exists());
}
