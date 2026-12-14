//! `wg wiki lint` (design v2 §7.6): mechanical checks only, no model. Unparseable pages,
//! quarantined rules, knowledge pages in the wrong folder or failing the sanitizer, pages past
//! the size cap, dead relative links, `index.md` drift, and a stopgap whose check name is no
//! longer approved for the repo.

use super::{page, pages, ACTIVE, MODELS, RETIRED, STOPGAP};
use serde_json::{json, Value};
use std::path::Path;

/// A page longer than this is hard to keep true; the knowledge-page cap of §7.5.
pub const MAX_LINES: usize = 120;

/// Relative markdown link targets: `](target)` with no scheme and no anchor-only target.
pub(crate) fn links(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(i) = rest.find("](") {
        rest = &rest[i + 2..];
        let Some(end) = rest.find(')') else { break };
        let t = rest[..end].split('#').next().unwrap_or("");
        if !t.is_empty() && !t.contains("://") && !t.starts_with("mailto:") {
            out.push(t.to_string());
        }
        rest = &rest[end..];
    }
    out
}

/// Problems as `{page, problem}`; `approved` is the repo's approved check names.
pub fn lint(dir: &Path, approved: &[String]) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    let mut flag = |p: &str, why: String| out.push(json!({ "page": p, "problem": why }));
    if !super::exists(dir) {
        return Ok(vec![
            json!({ "page": "index.md", "problem": "the wiki has no index.md" }),
        ]);
    }
    let mut all = vec![(
        dir.join("index.md"),
        std::fs::read_to_string(dir.join("index.md")).map_err(|e| e.to_string())?,
    )];
    for folder in [ACTIVE, STOPGAP, RETIRED, MODELS]
        .into_iter()
        .chain(super::knowledge::FOLDERS)
    {
        all.extend(pages(dir, folder)?);
    }
    let mut ids_on_disk = Vec::new();
    for (p, text) in &all {
        let name = super::rel(dir, p);
        let (front, body) = match page::parse(text) {
            Ok(x) => x,
            Err(e) => {
                flag(&name, format!("cannot be parsed: {e}"));
                continue;
            }
        };
        if text.lines().count() > MAX_LINES {
            flag(&name, format!("is over {MAX_LINES} lines"));
        }
        let base = p.parent().unwrap_or(dir);
        for l in links(&body) {
            if !base.join(&l).exists() {
                flag(&name, format!("links to {l}, which does not exist"));
            }
        }
        let is_rule = name.starts_with(ACTIVE) || name.starts_with(STOPGAP);
        if is_rule {
            if let Err(why) = crate::untrusted::rules::sanitize(&body) {
                flag(&name, format!("is quarantined: {why}"));
            }
            if let Some(id) = front.get("id").and_then(toml::Value::as_str) {
                ids_on_disk.push(id.to_string());
            }
        }
        if let Some(folder) = super::knowledge::FOLDERS
            .iter()
            .find(|f| name.starts_with(&format!("{f}/")))
        {
            if front.get("kind").and_then(toml::Value::as_str) != Some(folder) {
                flag(
                    &name,
                    format!("is in {folder}/ but its kind is not {folder}"),
                );
            }
            if let Err(why) = super::knowledge::sanitize(&body) {
                flag(&name, format!("is hidden from every stage: {why}"));
            }
        }
        if name.starts_with(STOPGAP) {
            match front.get("checkName").and_then(toml::Value::as_str) {
                Some(n) if approved.iter().any(|a| a == n) => flag(
                    &name,
                    format!("its check {n} is approved now; the next run retires it"),
                ),
                Some(_) => {}
                None => flag(&name, "is a stopgap with no checkName".into()),
            }
        }
    }
    if let Ok(r) = super::read(dir) {
        let indexed: Vec<String> = r.value["rules"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|x| x["id"].as_str().map(str::to_string))
            .collect();
        let index = std::fs::read_to_string(dir.join("index.md")).unwrap_or_default();
        for id in ids_on_disk
            .iter()
            .filter(|id| !index.contains(&format!("[{id}]")))
        {
            if indexed.contains(id) {
                flag(
                    "index.md",
                    format!("does not list rule {id}; the next save rewrites it"),
                );
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lint_names_each_problem_page() {
        let d = std::env::temp_dir().join(format!("wg-wiki-lint-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let v = json!({ "version": 1, "runs": 1, "nextId": 3, "checks": [], "models": {},
            "rules": [{ "id": "r1", "text": "See [the map](../../map/api.md).", "scope": "all", "sig": "x",
                        "a": 1, "b": 1, "check": "a lint", "checkName": "no-unwrap" },
                      { "id": "r2", "text": "Keep it short.", "scope": "all", "sig": "y", "a": 1, "b": 1 }] });
        super::super::write(&d, &v).unwrap();
        assert!(lint(&d, &[]).unwrap().iter().any(|p| p["problem"]
            .as_str()
            .unwrap()
            .contains("map/api.md, which does not exist")));
        let approved = lint(&d, &["no-unwrap".into()]).unwrap();
        assert!(approved
            .iter()
            .any(|p| p["problem"].as_str().unwrap().contains("retires it")));
        std::fs::write(d.join("rules/active/r2.md"), "garbage").unwrap();
        let broken = lint(&d, &[]).unwrap();
        assert!(broken.iter().any(|p| p["page"] == "rules/active/r2.md"
            && p["problem"].as_str().unwrap().contains("cannot be parsed")));
        assert_eq!(
            links("[a](x.md) [b](https://e.com) [c](#top) [d](y.md#s)"),
            ["x.md", "y.md"]
        );
    }

    #[test]
    fn lint_all_lists_each_wiki_with_its_repo() {
        let root = std::env::temp_dir().join(format!("wg-wiki-root-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let v = json!({ "version": 1, "runs": 0, "nextId": 1, "checks": [], "rules": [], "models": {} });
        super::super::write(&root.join("o__r"), &v).unwrap();
        std::fs::write(root.join("o__r.lock"), "1").unwrap();
        let cfg = crate::config::parse("").unwrap();
        let out = crate::cli::admin::lint_all(&root, &cfg).unwrap();
        assert_eq!(out["wikis"][0]["repo"], "o/r");
        assert_eq!(out["wikis"][0]["problems"], json!([]));
        let none = crate::cli::admin::lint_all(&root.join("missing"), &cfg).unwrap();
        assert_eq!(none["wikis"], json!([]));
    }
}
