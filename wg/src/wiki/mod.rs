//! Memory as an LLM wiki (design v2 §7): one git repo of markdown per target repo, next to the
//! v1 file it replaces (`~/.workgraph/memory/<owner>__<repo>/`). The folder is the data model: a
//! rule's state is its folder, model stats are pages, and `index.md` carries the counters. The
//! kernel reads it into the exact v1 value the factory has always had, and writes that value back
//! as pages in one git commit per save; a failed save is reset to the last commit.

pub mod knowledge;
pub mod lint;
pub mod page;

use crate::git::git;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const SCHEMA: i64 = 1;
pub const ACTIVE: &str = "rules/active";
pub const STOPGAP: &str = "rules/stopgap";
pub const RETIRED: &str = "rules/retired";
pub const MODELS: &str = "models";

/// The wiki of the v1 file at `memory_json`.
pub fn dir_for(memory_json: &Path) -> PathBuf {
    memory_json.with_extension("")
}

pub fn exists(dir: &Path) -> bool {
    dir.join("index.md").is_file()
}

/// What a load found: the v1 value, and the rule pages the sanitizer kept out.
#[derive(Debug)]
pub struct Read {
    pub value: Value,
    pub quarantined: Vec<(String, String)>,
}

fn rel(dir: &Path, p: &Path) -> String {
    p.strip_prefix(dir)
        .unwrap_or(p)
        .to_string_lossy()
        .into_owned()
}

/// The `.md` pages of one folder, sorted, each with its text.
fn pages(dir: &Path, folder: &str) -> Result<Vec<(PathBuf, String)>, String> {
    let d = dir.join(folder);
    let entries = match std::fs::read_dir(&d) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(format!("cannot list {}: {e}", d.display())),
    };
    let mut out = Vec::new();
    for e in entries {
        let p = e
            .map_err(|e| format!("cannot list {}: {e}", d.display()))?
            .path();
        if p.extension().is_some_and(|x| x == "md") {
            let text = std::fs::read_to_string(&p)
                .map_err(|e| format!("cannot read {}: {e}", p.display()))?;
            out.push((p, text));
        }
    }
    out.sort();
    Ok(out)
}

fn parsed(dir: &Path, p: &Path, text: &str) -> Result<(toml::Table, String), String> {
    page::parse(text).map_err(|e| format!("{} {e}", rel(dir, p)))
}

/// A rule page as a v1 rule: `id` and `text` first, then the frontmatter in its order.
fn rule_value(front: &toml::Table, body: &str) -> Value {
    let mut o = Map::new();
    o.insert(
        "id".into(),
        front.get("id").map_or(Value::Null, page::to_json),
    );
    o.insert("text".into(), Value::String(body.to_string()));
    // TOML sorts its keys; v1's own field order comes first, anything else after it.
    let fields = page::object(front);
    for k in ["scope", "sig", "a", "b", "check", "checkName"] {
        if let Some(v) = fields.get(k) {
            o.insert(k.into(), v.clone());
        }
    }
    for (k, v) in fields {
        o.entry(k).or_insert(v);
    }
    Value::Object(o)
}

/// Orders `items` by the `order` the index recorded; anything it does not name goes last, sorted.
fn ordered(mut items: Vec<(String, Value)>, order: &[String]) -> Vec<Value> {
    items.sort_by_key(|(k, _)| {
        (
            order.iter().position(|o| o == k).unwrap_or(usize::MAX),
            k.clone(),
        )
    });
    items.into_iter().map(|(_, v)| v).collect()
}

fn strs(front: &toml::Table, key: &str) -> Vec<String> {
    front
        .get(key)
        .and_then(toml::Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|s| s.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// Reads the folder into the v1 value. `Err` names the first page that cannot be parsed: nothing
/// is then saved over it.
pub fn read(dir: &Path) -> Result<Read, String> {
    let index = std::fs::read_to_string(dir.join("index.md"))
        .map_err(|e| format!("cannot read {}: {e}", dir.join("index.md").display()))?;
    let (front, _) = parsed(dir, &dir.join("index.md"), &index)?;
    let int = |k: &str| {
        front
            .get(k)
            .and_then(toml::Value::as_integer)
            .filter(|i| *i >= 0)
            .ok_or(format!("index.md: {k} must be a non-negative integer"))
    };
    let (runs, next_id) = (int("runs")?, int("next_id")?);
    let mut rules = Vec::new();
    let mut quarantined = Vec::new();
    for folder in [ACTIVE, STOPGAP] {
        for (p, text) in pages(dir, folder)? {
            let (f, body) = parsed(dir, &p, &text)?;
            let id = f.get("id").and_then(toml::Value::as_str).unwrap_or("");
            if let Err(why) = crate::untrusted::rules::sanitize(&body) {
                quarantined.push((rel(dir, &p), why));
                continue;
            }
            rules.push((id.to_string(), rule_value(&f, &body)));
        }
    }
    let mut models = Vec::new();
    for (p, text) in pages(dir, MODELS)? {
        let (f, _) = parsed(dir, &p, &text)?;
        let key = f
            .get("key")
            .and_then(toml::Value::as_str)
            .ok_or(format!("{} has no key", rel(dir, &p)))?
            .to_string();
        let tiers = f.get("tiers").map_or(json!({}), page::to_json);
        models.push((key.clone(), json!([key, tiers])));
    }
    let models: Map<String, Value> = ordered(models, &strs(&front, "models"))
        .into_iter()
        .map(|kv| (kv[0].as_str().unwrap_or("").to_string(), kv[1].clone()))
        .collect();
    let value = json!({
        "version": 1,
        "runs": runs,
        "nextId": next_id,
        "checks": strs(&front, "checks"),
        "rules": ordered(rules, &strs(&front, "rules")),
        "models": models,
    });
    Ok(Read { value, quarantined })
}

/// A file name for a model key (`worker:small` → `worker_small`).
fn model_file(key: &str) -> String {
    key.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn safe_id(id: &str) -> Result<(), String> {
    let ok = !id.is_empty()
        && id.len() <= 32
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if ok {
        Ok(())
    } else {
        Err(format!("rule id {id:?} cannot name a page"))
    }
}

/// Every page the save will write, by path relative to the wiki, and the rule folders by id.
/// Path (or rule id) → its content (or its folder).
type Pages = BTreeMap<String, String>;

fn render_all(v: &Value) -> Result<(Pages, Pages), String> {
    let mut files = BTreeMap::new();
    let mut folders = BTreeMap::new();
    for r in v["rules"].as_array().into_iter().flatten() {
        let o = r.as_object().ok_or("a rule is not an object")?;
        let id = o.get("id").and_then(Value::as_str).unwrap_or("");
        safe_id(id)?;
        let stopgap = o.get("check").is_some_and(|c| !c.is_null());
        let folder = if stopgap { STOPGAP } else { ACTIVE };
        let mut front = Map::new();
        for (k, x) in o.iter().filter(|(k, x)| *k != "text" && !x.is_null()) {
            front.insert(k.clone(), x.clone());
        }
        let body = o.get("text").and_then(Value::as_str).unwrap_or("");
        files.insert(
            format!("{folder}/{id}.md"),
            page::render(&page::table(&front)?, body),
        );
        folders.insert(id.to_string(), folder.to_string());
    }
    let mut names: Vec<String> = Vec::new();
    for (key, tiers) in v["models"].as_object().into_iter().flatten() {
        let mut name = model_file(key);
        while names.contains(&name) {
            name.push('_');
        }
        names.push(name.clone());
        let front = page::table(json!({ "key": key, "tiers": tiers }).as_object().unwrap())?;
        files.insert(
            format!("{MODELS}/{name}.md"),
            page::render(&front, &format!("Model stats for `{key}`.")),
        );
    }
    Ok((files, folders))
}

fn index(dir: &Path, v: &Value) -> Result<String, String> {
    let ids: Vec<Value> = v["rules"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| r["id"].clone())
        .collect();
    let models: Vec<&String> = v["models"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(k, _)| k)
        .collect();
    let front = page::table(
        json!({ "schema": SCHEMA, "runs": v["runs"], "next_id": v["nextId"], "checks": v["checks"],
                "rules": ids, "models": models })
        .as_object()
        .expect("an object"),
    )?;
    let mut body = String::from(
        "# Memory\n\nWritten by the kernel on every save; edit pages, not this file.\n\n## Rules\n",
    );
    for r in v["rules"].as_array().into_iter().flatten() {
        let folder = if r.get("check").is_some_and(|c| !c.is_null()) {
            STOPGAP
        } else {
            ACTIVE
        };
        let first = r["text"]
            .as_str()
            .unwrap_or("")
            .lines()
            .next()
            .unwrap_or("");
        body.push_str(&format!(
            "- [{id}]({folder}/{id}.md): {first}\n",
            id = r["id"].as_str().unwrap_or("")
        ));
    }
    body.push_str("\n## Models\n");
    for k in models {
        body.push_str(&format!("- [{k}]({MODELS}/{}.md)\n", model_file(k)));
    }
    let mut known = Vec::new();
    for folder in knowledge::FOLDERS {
        for (p, _) in pages(dir, folder)? {
            known.push(rel(dir, &p));
        }
    }
    if !known.is_empty() {
        body.push_str("\n## Knowledge\n");
        for k in known {
            body.push_str(&format!("- [{}]({k})\n", k.trim_end_matches(".md")));
        }
    }
    Ok(page::render(&front, body.trim_end()))
}

const IDENT: [(&str, &str); 4] = [
    ("GIT_AUTHOR_NAME", "workgraph"),
    ("GIT_AUTHOR_EMAIL", "workgraph@localhost"),
    ("GIT_COMMITTER_NAME", "workgraph"),
    ("GIT_COMMITTER_EMAIL", "workgraph@localhost"),
];

fn g(dir: &Path, args: &[&str]) -> Result<String, String> {
    let mut all = vec![
        "-c",
        "commit.gpgsign=false",
        "-c",
        "core.hooksPath=/dev/null",
    ];
    all.extend_from_slice(args);
    git(dir, &all, &IDENT)
}

fn has_head(dir: &Path) -> bool {
    g(dir, &["rev-parse", "--verify", "-q", "HEAD"]).is_ok()
}

/// Commits whatever is in the tree; `false` when nothing changed.
fn commit(dir: &Path, message: &str) -> Result<bool, String> {
    g(dir, &["add", "-A"])?;
    if g(dir, &["status", "--porcelain"])?.is_empty() {
        return Ok(false);
    }
    g(dir, &["commit", "-q", "-m", message])?;
    Ok(true)
}

/// Writes `v` as pages in one commit. Owner hand edits are committed first, so a failed save
/// resets to a commit that still holds them.
pub fn write(dir: &Path, v: &Value) -> Result<(), String> {
    write_with(dir, v, &[], "").map(|_| ())
}

/// [`write`], plus admitted knowledge edits in the same commit, their pages stamped with `head`.
/// Returns the edits refused against the wiki's state (§7.5).
pub fn write_with(
    dir: &Path,
    v: &Value,
    knowledge: &[wg_factory::api::KnowledgeEdit],
    head: &str,
) -> Result<Vec<(String, String)>, String> {
    crate::memory::validate(v)?;
    crate::state_dirs::private_dir(dir)?;
    if !dir.join(".git").exists() {
        g(dir, &["init", "-q"])?;
    }
    if has_head(dir) {
        commit(dir, "owner edits")?;
    }
    let mut refused = Vec::new();
    let saved = write_pages(dir, v, |log| {
        let (applied, no) = knowledge::apply(dir, knowledge, head)?;
        log.extend(applied);
        refused = no;
        Ok(())
    })
    .and_then(|line| commit(dir, &line).map(|_| ()));
    match saved {
        Ok(()) => Ok(refused),
        Err(e) => {
            if has_head(dir) {
                g(dir, &["reset", "-q", "--hard", "HEAD"])?;
                g(dir, &["clean", "-q", "-fd"])?;
            }
            Err(format!(
                "memory not saved, wiki reset to its last commit: {e}"
            ))
        }
    }
}

/// The page writes of one save, and its log line.
fn write_pages(
    dir: &Path,
    v: &Value,
    mut extra: impl FnMut(&mut Vec<String>) -> Result<(), String>,
) -> Result<String, String> {
    let (files, folders) = render_all(v)?;
    let put = |path: &str, text: &str| {
        let p = dir.join(path);
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d)
                .map_err(|e| format!("cannot create {}: {e}", d.display()))?;
        }
        std::fs::write(&p, text).map_err(|e| format!("cannot write {}: {e}", p.display()))
    };
    let remove = |p: &Path| {
        std::fs::remove_file(p).map_err(|e| format!("cannot remove {}: {e}", p.display()))
    };
    let mut log: Vec<String> = Vec::new();
    // Pages that leave: a stopgap is retired (kept as a record), an active rule is deleted (git
    // keeps it). A page the sanitizer rejects is quarantined, never touched.
    for folder in [ACTIVE, STOPGAP] {
        for (p, text) in pages(dir, folder)? {
            let Ok((f, body)) = page::parse(&text) else {
                continue;
            };
            if crate::untrusted::rules::sanitize(&body).is_err() {
                continue;
            }
            let id = f
                .get("id")
                .and_then(toml::Value::as_str)
                .unwrap_or("")
                .to_string();
            match folders.get(&id) {
                Some(now) if now == folder => {}
                Some(now) => {
                    remove(&p)?;
                    log.push(format!("{id} {folder} → {now}"));
                }
                None if folder == STOPGAP => {
                    put(&format!("{RETIRED}/{id}.md"), &text)?;
                    remove(&p)?;
                    log.push(format!("{id} → {RETIRED}"));
                }
                None => {
                    remove(&p)?;
                    log.push(format!("-{id}"));
                }
            }
        }
    }
    for (p, _) in pages(dir, MODELS)? {
        if !files.contains_key(&rel(dir, &p)) {
            remove(&p)?;
        }
    }
    for (path, text) in &files {
        let p = dir.join(path);
        let old = std::fs::read_to_string(&p).ok();
        if old.as_deref() != Some(text.as_str()) {
            if old.is_none() && path.starts_with("rules/") {
                log.push(format!("+{}", path.trim_end_matches(".md")));
            }
            put(path, text)?;
        }
    }
    extra(&mut log)?;
    put("index.md", &index(dir, v)?)?;
    let line = format!(
        "## [{}] save | runs {}: {}",
        today(),
        v["runs"],
        if log.is_empty() {
            "counts only".to_string()
        } else {
            log.join(", ")
        }
    );
    let mut text = std::fs::read_to_string(dir.join("log.md")).unwrap_or_else(|_| "# Log\n".into());
    text.push_str(&format!("\n{line}\n"));
    put("log.md", &text)?;
    Ok(line.trim_start_matches("## ").to_string())
}

/// Today's UTC date, `YYYY-MM-DD` (Hinnant's civil-from-days).
pub fn today() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let z = (secs / 86_400) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

#[cfg(test)]
mod tests;
