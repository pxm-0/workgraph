//! Knowledge pages (design v2 §7.4, §7.5): `map/`, `concept/`, `decision/` and `command/`. Learn
//! proposes at most five edits a run; the kernel checks each against the repo and writes the ones
//! that hold with the run's memory save. Read, Challenge and Learn see the pages that are still
//! true of the tree as one fenced data block. Off unless the owner sets `[wiki].knowledge`.

use super::page;
use crate::git::git;
use serde_json::json;
use std::path::Path;
use wg_factory::api::{KnowledgeEdit, KnowledgeOp};

pub const FOLDERS: [&str; 4] = ["map", "concept", "decision", "command"];
pub const MAX_EDITS: usize = 5;
pub const MAX_LINES: usize = super::lint::MAX_LINES;
const MAX_BYTES: usize = 8 * 1024;
const MAX_PATHS: usize = 16;
const MAX_SOURCES: usize = 8;
/// The block the stages see: page bodies up to this size, then names only.
pub const BLOCK_BYTES: usize = 12 * 1024;

/// Strings that look like a credential. Knowledge pages are derived from the target repo (zone
/// Z4), so one could carry a secret the run saw; it is refused, never stored.
const SECRET_MARKS: [&str; 9] = [
    "-----begin",
    "ghp_",
    "github_pat_",
    "sk-ant-",
    "akia",
    "xoxb-",
    "password=",
    "token=",
    "secret=",
];

/// The rule sanitizer's bans, a line at a time, plus secret-looking strings and long opaque
/// tokens. A page may span lines; a rule may not.
pub fn sanitize(body: &str) -> Result<(), String> {
    if body.trim().is_empty() {
        return Err("the page is empty".into());
    }
    if body.len() > MAX_BYTES {
        return Err(format!("the page is over {MAX_BYTES} bytes"));
    }
    if body.lines().count() > MAX_LINES {
        return Err(format!("the page is over {MAX_LINES} lines"));
    }
    if body
        .chars()
        .any(|c| c.is_control() && c != '\n' && c != '\t')
    {
        return Err("the page has control characters".into());
    }
    let lower = body.to_lowercase();
    if let Some(b) = crate::untrusted::rules::BANNED
        .iter()
        .chain(SECRET_MARKS.iter())
        .find(|b| lower.contains(*b))
    {
        return Err(format!("the page mentions {b:?}"));
    }
    let opaque = |w: &str| {
        w.len() >= 40
            && w.chars()
                .all(|c| c.is_ascii_alphanumeric() || "+/=_-".contains(c))
            && w.chars().any(|c| c.is_ascii_digit())
            && w.chars().any(|c| c.is_ascii_alphabetic())
    };
    if body.split_whitespace().any(opaque) {
        return Err("the page has a long opaque token that may be a secret".into());
    }
    Ok(())
}

/// `<folder>/<name>` → `(folder, name)`.
pub fn split(page: &str) -> Result<(&str, &str), String> {
    let (folder, name) = page
        .split_once('/')
        .ok_or("a knowledge page is <folder>/<name>")?;
    if !FOLDERS.contains(&folder) {
        return Err(format!("{folder:?} is not a knowledge folder"));
    }
    let ok = !name.is_empty()
        && name.len() <= 48
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
    if !ok {
        return Err("a page name is 1-48 of a-z 0-9 - _".into());
    }
    Ok((folder, name))
}

fn repo_path(p: &str) -> Result<(), String> {
    let ok = !p.is_empty()
        && p.len() <= 256
        && !p.starts_with('/')
        && !p.chars().any(char::is_control)
        && p.split('/').all(|s| s != ".." && s != ".")
        && !p.starts_with(".haruspex")
        && !p.starts_with(".git/")
        && p != ".git";
    if ok {
        Ok(())
    } else {
        Err(format!(
            "{:?} is not a repo-relative path",
            crate::ids::truncate(p, 40)
        ))
    }
}

fn is_hex(s: &str) -> bool {
    (7..=40).contains(&s.len()) && s.chars().all(|c| c.is_ascii_hexdigit())
}

fn source(s: &str) -> Result<(), String> {
    match s.split_once(':') {
        Some(("run", id)) if !id.is_empty() && id.len() <= 64 && repo_path(id).is_ok() => Ok(()),
        Some(("commit", c)) if is_hex(c) => Ok(()),
        _ => Err(format!(
            "source {:?} is not run:<id> or commit:<sha>",
            crate::ids::truncate(s, 40)
        )),
    }
}

/// What can be checked without the repo: the shape of each edit.
pub fn shape(e: &KnowledgeEdit) -> Result<(), String> {
    split(&e.page)?;
    if e.paths.is_empty() || e.paths.len() > MAX_PATHS {
        return Err(format!("{}: name 1-{MAX_PATHS} paths", e.page));
    }
    if e.sources.is_empty() || e.sources.len() > MAX_SOURCES {
        return Err(format!("{}: name 1-{MAX_SOURCES} sources", e.page));
    }
    e.paths.iter().try_for_each(|p| repo_path(p))?;
    e.sources.iter().try_for_each(|s| source(s))?;
    sanitize(&e.body).map_err(|why| format!("{}: {why}", e.page))
}

/// What needs the repo: the folder is one the owner turned on, every path exists, a run source is
/// this run, and a commit source is in HEAD's history.
pub fn admit(
    repo: &Path,
    run_id: &str,
    folders: &[String],
    e: &KnowledgeEdit,
) -> Result<(), String> {
    let (folder, _) = split(&e.page)?;
    if !folders.iter().any(|f| f == folder) {
        return Err(format!("{folder}/ is not turned on in [wiki].folders"));
    }
    if let Some(p) = e.paths.iter().find(|p| !repo.join(p).exists()) {
        return Err(format!("{}: path {p} does not exist", e.page));
    }
    for s in &e.sources {
        match s.split_once(':') {
            Some(("run", id)) if id != run_id => {
                return Err(format!("{}: {s} is not this run", e.page))
            }
            Some(("commit", c)) => {
                git(repo, &["merge-base", "--is-ancestor", c, "HEAD"], &[])
                    .map_err(|_| format!("{}: {s} is not in HEAD's history", e.page))?;
            }
            _ => {}
        }
    }
    Ok(())
}

/// The page's file, relative to the wiki.
pub fn file(page: &str) -> String {
    format!("{page}.md")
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

/// Pages refused, each with why.
pub type Refused = Vec<(String, String)>;

/// `a/../b/c.md` → `b/c.md`; `None` when it climbs out of the wiki.
fn norm(p: &str) -> Option<String> {
    let mut out: Vec<&str> = Vec::new();
    for part in p.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                out.pop()?;
            }
            x => out.push(x),
        }
    }
    Some(out.join("/"))
}

/// Writes the admitted edits into the wiki at `dir` (inside the save's commit). An edit whose
/// page state does not fit its op, or whose links lead nowhere, is refused; the rest are written.
/// Returns the log entries and the refusals.
pub fn apply(
    dir: &Path,
    edits: &[KnowledgeEdit],
    head: &str,
) -> Result<(Vec<String>, Refused), String> {
    let mut log = Vec::new();
    let mut refused = Vec::new();
    let created: Vec<String> = edits
        .iter()
        .filter(|e| e.op == KnowledgeOp::Create)
        .map(|e| file(&e.page))
        .collect();
    for e in edits {
        let path = dir.join(file(&e.page));
        let old = std::fs::read_to_string(&path).ok();
        let base = path.parent().unwrap_or(dir);
        let folder_of = e.page.split('/').next().unwrap_or("");
        let dead = super::lint::links(&e.body).into_iter().find(|l| {
            let in_batch = norm(&format!("{folder_of}/{l}")).is_some_and(|r| created.contains(&r));
            !base.join(l).exists() && !in_batch
        });
        let (mut sources, body) = match (e.op, &old) {
            (KnowledgeOp::Create, Some(_)) => {
                refused.push((e.page.clone(), "create: the page already exists".into()));
                continue;
            }
            (KnowledgeOp::Replace | KnowledgeOp::Append, None) => {
                refused.push((e.page.clone(), "the page does not exist".into()));
                continue;
            }
            (KnowledgeOp::Append, Some(text)) => match page::parse(text) {
                Ok((f, b)) => (strs(&f, "sources"), format!("{b}\n\n{}", e.body.trim_end())),
                Err(why) => {
                    refused.push((e.page.clone(), format!("the page {why}")));
                    continue;
                }
            },
            _ => (vec![], e.body.trim_end().to_string()),
        };
        if let Some(l) = dead {
            refused.push((
                e.page.clone(),
                format!("links to {l}, which does not exist"),
            ));
            continue;
        }
        if let Err(why) = sanitize(&body) {
            refused.push((e.page.clone(), why));
            continue;
        }
        for s in &e.sources {
            if !sources.contains(s) {
                sources.push(s.clone());
            }
        }
        let (folder, _) = split(&e.page)?;
        let front = page::table(
            json!({ "kind": folder, "paths": e.paths, "sources": sources, "head": head })
                .as_object()
                .expect("an object"),
        )?;
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)
                .map_err(|x| format!("cannot create {}: {x}", d.display()))?;
        }
        std::fs::write(&path, page::render(&front, &body))
            .map_err(|x| format!("cannot write {}: {x}", path.display()))?;
        let mark = match e.op {
            KnowledgeOp::Create => "+",
            KnowledgeOp::Replace => "~",
            KnowledgeOp::Append => ">",
        };
        log.push(format!("{mark}{}", e.page));
    }
    Ok((log, refused))
}

/// Why a page no longer describes the tree, if it does not: a path is gone, its `head` is unknown,
/// or more than half the files under its paths changed since `head`.
fn stale(repo: &Path, front: &toml::Table) -> Option<String> {
    let paths = strs(front, "paths");
    if let Some(p) = paths.iter().find(|p| !repo.join(p).exists()) {
        return Some(format!("path {p} is gone"));
    }
    let head = front
        .get("head")
        .and_then(toml::Value::as_str)
        .unwrap_or("");
    if !is_hex(head) {
        return Some("it has no head commit".into());
    }
    let mut files = vec!["ls-files", "--"];
    files.extend(paths.iter().map(String::as_str));
    let mut changed = vec!["diff", "--name-only", head, "HEAD", "--"];
    changed.extend(paths.iter().map(String::as_str));
    let count = |args: &[&str]| git(repo, args, &[]).map(|o| o.lines().count());
    match (count(&files), count(&changed)) {
        (Ok(all), Ok(ch)) if all > 0 && ch * 2 > all => Some(format!(
            "{ch} of {all} files under its paths changed since {head}"
        )),
        (Ok(_), Ok(_)) => None,
        _ => Some(format!("its head {head} is not in this repo")),
    }
}

/// The pages a stage may see, as one block of text (empty when there are none), and the pages
/// hidden because they are unreadable or stale.
pub fn block(dir: &Path, repo: &Path, folders: &[String]) -> (String, Vec<(String, String)>) {
    let mut shown = Vec::new();
    let mut hidden = Vec::new();
    for folder in FOLDERS.iter().filter(|f| folders.iter().any(|x| x == *f)) {
        let Ok(list) = super::pages(dir, folder) else {
            hidden.push((format!("{folder}/"), "cannot be listed".into()));
            continue;
        };
        for (p, text) in list {
            let name = super::rel(dir, &p).trim_end_matches(".md").to_string();
            match page::parse(&text) {
                Err(why) => hidden.push((name, why)),
                Ok((f, body)) => match stale(repo, &f).or_else(|| sanitize(&body).err()) {
                    Some(why) => hidden.push((name, why)),
                    None => shown.push((name, strs(&f, "paths"), body)),
                },
            }
        }
    }
    let mut out = String::new();
    let mut names_only = Vec::new();
    for (name, paths, body) in shown {
        let entry = format!("## {name} (paths: {})\n{body}\n\n", paths.join(", "));
        if out.len() + entry.len() <= BLOCK_BYTES {
            out.push_str(&entry);
        } else {
            names_only.push(name);
        }
    }
    if !names_only.is_empty() {
        out.push_str(&format!(
            "Not shown, over the size cap: {}\n",
            names_only.join(", ")
        ));
    }
    (out.trim_end().to_string(), hidden)
}

#[cfg(test)]
#[path = "knowledge_tests.rs"]
mod tests;
