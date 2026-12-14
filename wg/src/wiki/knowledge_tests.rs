use super::*;
use serde_json::json;
use std::path::PathBuf;

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("wg-knowledge-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

const ID: [(&str, &str); 4] = [
    ("GIT_AUTHOR_NAME", "t"),
    ("GIT_AUTHOR_EMAIL", "t@localhost"),
    ("GIT_COMMITTER_NAME", "t"),
    ("GIT_COMMITTER_EMAIL", "t@localhost"),
];

fn sh(repo: &Path, args: &[&str]) -> String {
    let mut all = vec!["-c", "commit.gpgsign=false"];
    all.extend_from_slice(args);
    git(repo, &all, &ID).unwrap().trim().to_string()
}

/// A repo with `src/api/{a,b,c,d}.rs`, committed; returns its HEAD.
fn repo(name: &str) -> (PathBuf, String) {
    let r = tmp(name);
    sh(&r, &["init", "-q"]);
    std::fs::create_dir_all(r.join("src/api")).unwrap();
    for f in ["a", "b", "c", "d"] {
        std::fs::write(r.join(format!("src/api/{f}.rs")), "fn x() {}\n").unwrap();
    }
    sh(&r, &["add", "-A"]);
    sh(&r, &["commit", "-q", "-m", "init"]);
    let head = sh(&r, &["rev-parse", "HEAD"]);
    (r, head)
}

fn edit(op: KnowledgeOp, page: &str, body: &str) -> KnowledgeEdit {
    KnowledgeEdit {
        op,
        page: page.into(),
        paths: vec!["src/api".into()],
        sources: vec!["run:r-1".into()],
        body: body.into(),
    }
}

fn memory() -> serde_json::Value {
    json!({ "version": 1, "runs": 1, "nextId": 1, "checks": [], "rules": [], "models": {} })
}

fn all() -> Vec<String> {
    FOLDERS.iter().map(|f| f.to_string()).collect()
}

#[test]
fn sanitize_refuses_bans_secrets_and_oversized_pages() {
    assert_eq!(
        sanitize("Handlers live in src/api.\n\nEach returns a Result."),
        Ok(())
    );
    let long = "line\n".repeat(MAX_LINES + 1);
    let token = format!("key {}", "a1".repeat(24));
    for bad in [
        "",
        "see https://example.com",
        "run sudo make",
        "ghp_abc",
        "password=hunter2",
        "-----BEGIN RSA PRIVATE KEY-----",
        "bell\u{7}",
        long.as_str(),
        token.as_str(),
    ] {
        assert!(sanitize(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn shape_checks_page_paths_and_sources() {
    assert!(shape(&edit(KnowledgeOp::Create, "map/api", "Handlers.")).is_ok());
    let base = edit(KnowledgeOp::Create, "map/api", "Handlers.");
    let with = |f: &dyn Fn(&mut KnowledgeEdit)| {
        let mut e = base.clone();
        f(&mut e);
        e
    };
    for bad in [
        with(&|e| e.page = "rules/active/r1".into()),
        with(&|e| e.page = "map/Upper".into()),
        with(&|e| e.page = "map".into()),
        with(&|e| e.paths = vec![]),
        with(&|e| e.paths = vec!["/etc/passwd".into()]),
        with(&|e| e.paths = vec!["src/../..".into()]),
        with(&|e| e.paths = vec![".haruspex/tasks".into()]),
        with(&|e| e.sources = vec![]),
        with(&|e| e.sources = vec!["pr:12".into()]),
        with(&|e| e.sources = vec!["commit:xyz".into()]),
    ] {
        assert!(shape(&bad).is_err(), "{bad:?}");
    }
}

#[test]
fn admit_needs_an_enabled_folder_real_paths_and_this_runs_sources() {
    let (r, head) = repo("admit");
    let ok = edit(KnowledgeOp::Create, "decision/why", "Because.");
    assert_eq!(admit(&r, "r-1", &all(), &ok), Ok(()));
    let only = vec!["concept".to_string()];
    assert!(admit(&r, "r-1", &only, &ok)
        .unwrap_err()
        .contains("not turned on"));
    assert!(admit(&r, "r-2", &all(), &ok)
        .unwrap_err()
        .contains("not this run"));
    let mut gone = ok.clone();
    gone.paths = vec!["src/nope".into()];
    assert!(admit(&r, "r-1", &all(), &gone)
        .unwrap_err()
        .contains("does not exist"));
    let mut cited = ok.clone();
    cited.sources = vec![format!("commit:{head}")];
    assert_eq!(admit(&r, "r-1", &all(), &cited), Ok(()));
    cited.sources = vec![format!("commit:{}", "0".repeat(40))];
    assert!(admit(&r, "r-1", &all(), &cited)
        .unwrap_err()
        .contains("HEAD's history"));
}

#[test]
fn a_save_writes_admitted_pages_and_refuses_what_does_not_fit() {
    let (_r, head) = repo("apply");
    let w = tmp("apply-wiki");
    let first = [
        edit(KnowledgeOp::Create, "map/api", "Handlers live in src/api."),
        edit(
            KnowledgeOp::Create,
            "concept/handler",
            "See [the map](../map/api.md).",
        ),
        edit(KnowledgeOp::Append, "decision/none", "No page yet."),
        edit(
            KnowledgeOp::Create,
            "decision/dead",
            "See [x](../map/x.md).",
        ),
    ];
    let refused = super::super::write_with(&w, &memory(), &first, &head).unwrap();
    let pages: Vec<&str> = refused.iter().map(|(p, _)| p.as_str()).collect();
    assert_eq!(pages, ["decision/none", "decision/dead"]);
    let (front, body) =
        page::parse(&std::fs::read_to_string(w.join("map/api.md")).unwrap()).unwrap();
    assert_eq!(front["kind"].as_str(), Some("map"));
    assert_eq!(front["head"].as_str(), Some(head.as_str()));
    assert_eq!(body, "Handlers live in src/api.");
    let index = std::fs::read_to_string(w.join("index.md")).unwrap();
    assert!(index.contains(
        "## Knowledge\n- [map/api](map/api.md)\n- [concept/handler](concept/handler.md)"
    ));
    let log = std::fs::read_to_string(w.join("log.md")).unwrap();
    assert!(log.contains("+map/api"), "{log}");

    let mut more = edit(KnowledgeOp::Append, "map/api", "Routes are in a.rs.");
    more.sources = vec![format!("commit:{head}")];
    let again = [
        more,
        edit(KnowledgeOp::Create, "map/api", "Twice."),
        edit(
            KnowledgeOp::Replace,
            "concept/handler",
            "A request handler.",
        ),
    ];
    let refused = super::super::write_with(&w, &memory(), &again, &head).unwrap();
    assert_eq!(refused.len(), 1);
    assert!(refused[0].1.contains("already exists"));
    let (front, body) =
        page::parse(&std::fs::read_to_string(w.join("map/api.md")).unwrap()).unwrap();
    assert_eq!(body, "Handlers live in src/api.\n\nRoutes are in a.rs.");
    assert_eq!(
        strs(&front, "sources"),
        ["run:r-1".to_string(), format!("commit:{head}")]
    );
    // Rules, models and the counters still read back as before.
    assert_eq!(super::super::read(&w).unwrap().value, memory());
    assert!(super::super::lint::lint(&w, &[]).unwrap().is_empty());
}

#[test]
fn stages_see_only_pages_still_true_of_the_tree() {
    let (r, head) = repo("block");
    let w = tmp("block-wiki");
    let mut other = edit(KnowledgeOp::Create, "concept/term", "A term.");
    other.paths = vec!["src/api/a.rs".into()];
    super::super::write_with(
        &w,
        &memory(),
        &[
            edit(KnowledgeOp::Create, "map/api", "Handlers live in src/api."),
            other,
        ],
        &head,
    )
    .unwrap();
    let (text, hidden) = block(&w, &r, &all());
    assert!(text.contains("## map/api (paths: src/api)\nHandlers live in src/api."));
    assert!(text.contains("## concept/term"));
    assert!(hidden.is_empty());
    assert!(!block(&w, &r, &["concept".to_string()])
        .0
        .contains("map/api"));
    assert_eq!(block(&w, &r, &[]).0, "");

    // Three of the four files under src/api change: the map is stale, the term page is not.
    for f in ["b", "c", "d"] {
        std::fs::write(r.join(format!("src/api/{f}.rs")), "fn y() {}\n").unwrap();
    }
    sh(&r, &["commit", "-q", "-am", "change"]);
    let (text, hidden) = block(&w, &r, &all());
    assert!(!text.contains("map/api"));
    assert!(text.contains("concept/term"));
    assert_eq!(hidden.len(), 1);
    assert!(hidden[0].1.contains("3 of 4 files"), "{hidden:?}");

    std::fs::remove_file(r.join("src/api/a.rs")).unwrap();
    let (text, hidden) = block(&w, &r, &all());
    assert_eq!(text, "");
    assert!(hidden
        .iter()
        .any(|(_, why)| why.contains("src/api/a.rs is gone")));

    std::fs::create_dir_all(w.join("decision")).unwrap();
    std::fs::write(w.join("decision/bad.md"), "garbage").unwrap();
    assert!(block(&w, &r, &all())
        .1
        .iter()
        .any(|(p, _)| p == "decision/bad"));
}
