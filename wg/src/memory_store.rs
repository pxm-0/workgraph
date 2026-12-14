//! Memory outside every worktree (design §10.1), stored since v2 as a wiki of pages in
//! `~/.workgraph/memory/<owner>__<repo>/` (design v2 §7), migrated from the v1 file
//! `<owner>__<repo>.json` on the first save. The v1 value and validator are unchanged; a lock file
//! keeps two runs from losing updates; a corrupt file or page is never overwritten, and the run
//! then does not learn.

use crate::engine::convert::{memory_from, memory_to};
use crate::memory::validate;
use crate::untrusted::rules::sanitize;
use serde_json::Value;
use std::io::Write;
use std::path::{Path, PathBuf};
use wg_factory::api::Memory;

/// What a run starts from.
pub struct Loaded {
    pub memory: Memory,
    pub can_save: bool,
    /// The file's `models` as JSON, so entries the factory never touches survive a save.
    pub raw_models: Value,
    pub warnings: Vec<String>,
}

/// The v1 value from the wiki (or, before migration, the JSON file), for readers outside a run.
pub fn read_value(path: &Path) -> Option<Value> {
    let dir = crate::wiki::dir_for(path);
    if crate::wiki::exists(&dir) {
        return crate::wiki::read(&dir).ok().map(|r| r.value);
    }
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

/// From the wiki when it exists (design v2 §7.3), else from the v1 file it replaces.
pub fn load(path: &Path) -> Loaded {
    let dir = crate::wiki::dir_for(path);
    if crate::wiki::exists(&dir) {
        return match crate::wiki::read(&dir) {
            Ok(r) => {
                let (memory, dropped) = memory_from(&r.value);
                let mut warnings: Vec<String> = r
                    .quarantined
                    .iter()
                    .map(|(p, why)| format!("quarantined {p} in {}: {why}", dir.display()))
                    .collect();
                if dropped > 0 {
                    warnings.push(format!("ignored {dropped} malformed rule(s) in {}", dir.display()));
                }
                Loaded {
                    memory,
                    can_save: true,
                    raw_models: r.value["models"].clone(),
                    warnings,
                }
            }
            Err(e) => Loaded {
                memory: Memory {
                    next_id: 1,
                    ..Memory::default()
                },
                can_save: false,
                raw_models: Value::Null,
                warnings: vec![format!(
                    "the memory wiki {} cannot be read ({e}); left untouched, this run will not learn",
                    dir.display()
                )],
            },
        };
    }
    load_v1(path)
}

fn load_v1(path: &Path) -> Loaded {
    let empty = |can_save, warnings| Loaded {
        memory: Memory {
            next_id: 1,
            ..Memory::default()
        },
        can_save,
        raw_models: Value::Null,
        warnings,
    };
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return empty(true, vec![]),
        Err(e) => {
            return empty(
                false,
                vec![format!(
                    "cannot read {}: {e}; this run will not learn",
                    path.display()
                )],
            )
        }
    };
    match serde_json::from_str::<Value>(&text) {
        Ok(v) => {
            let (memory, dropped) = memory_from(&v);
            let warnings = if dropped > 0 {
                vec![format!(
                    "ignored {dropped} malformed rule(s) in {}",
                    path.display()
                )]
            } else {
                vec![]
            };
            Loaded {
                memory,
                can_save: true,
                raw_models: v["models"].clone(),
                warnings,
            }
        }
        Err(e) => empty(
            false,
            vec![format!(
                "{} is not valid JSON ({e}); left untouched, this run will not learn",
                path.display()
            )],
        ),
    }
}

/// An exclusive lock file; dropped, it is removed.
#[derive(Debug)]
pub struct Lock(PathBuf);

impl Lock {
    pub fn take(memory: &Path) -> Result<Lock, String> {
        let p = memory.with_extension("lock");
        if let Some(dir) = p.parent() {
            crate::state_dirs::private_dir(dir)?;
        }
        // A lock whose pid is dead (a killed shift) is stale and replaced (design §13.1).
        if crate::shift::lock::holder(&p).is_some_and(|pid| !crate::shift::lock::alive(pid)) {
            std::fs::remove_file(&p)
                .map_err(|e| format!("cannot remove the stale lock {}: {e}", p.display()))?;
        }
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&p)
            .map_err(|_| {
                format!(
                    "another run holds {}; wait for it, or remove the file if no wg run is active",
                    p.display()
                )
            })?;
        writeln!(f, "{}", std::process::id()).map_err(|e| format!("cannot write the lock: {e}"))?;
        Ok(Lock(p))
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        // Best effort: a stale lock names itself in the next run's error.
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Validates against v1 and the rule sanitizer, keeps a `.bak`, replaces atomically. Returns the
/// rejected rules as `(id, reason)`; they are reported, never saved.
pub fn save(path: &Path, m: &Memory, raw_models: &Value) -> Result<Vec<(String, String)>, String> {
    save_with(path, m, raw_models, &[], "").map(|s| s.rejected)
}

/// What a save kept out: rules the sanitizer rejected, and knowledge edits the wiki's state
/// refused.
#[derive(Debug, Default)]
pub struct Saved {
    pub rejected: Vec<(String, String)>,
    pub refused: Vec<(String, String)>,
}

/// [`save`], with admitted knowledge edits written in the same commit (design v2 §7.5).
pub fn save_with(
    path: &Path,
    m: &Memory,
    raw_models: &Value,
    knowledge: &[wg_factory::api::KnowledgeEdit],
    head: &str,
) -> Result<Saved, String> {
    let mut rejected = Vec::new();
    let mut kept = Memory {
        rules: Vec::new(),
        ..m.clone()
    };
    for r in &m.rules {
        match sanitize(&r.text) {
            Ok(()) => kept.rules.push(r.clone()),
            Err(why) => rejected.push((r.id.clone(), why)),
        }
    }
    let v = memory_to(&kept, raw_models);
    validate(&v)?;
    let dir = crate::wiki::dir_for(path);
    if !crate::wiki::exists(&dir) {
        if let Ok(existing) = std::fs::read_to_string(path) {
            serde_json::from_str::<Value>(&existing).map_err(|e| {
                format!(
                    "{} exists but is not valid JSON ({e}); left untouched",
                    path.display()
                )
            })?;
        }
    }
    let refused = crate::wiki::write_with(&dir, &v, knowledge, head)?;
    // Migrated once: the v1 file stays beside the wiki under a name no load reads.
    if path.exists() {
        std::fs::rename(path, path.with_extension("v1.json"))
            .map_err(|e| format!("cannot rename {}: {e}", path.display()))?;
    }
    Ok(Saved { rejected, refused })
}

/// `wg memory import`: copies a repo's `.claude/work-memory.json` once, if it passes v1 and no
/// memory exists yet at the new location. The old file stays in place.
pub fn import(legacy: &Path, target: &Path) -> Result<Value, String> {
    if target.exists() || crate::wiki::exists(&crate::wiki::dir_for(target)) {
        return Ok(
            serde_json::json!({ "imported": false, "reason": "memory already exists", "path": target }),
        );
    }
    let text = match std::fs::read_to_string(legacy) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(serde_json::json!({ "imported": false, "reason": "no legacy memory file" }))
        }
        Err(e) => return Err(format!("cannot read {}: {e}", legacy.display())),
    };
    let v: Value = serde_json::from_str(&text)
        .map_err(|e| format!("{} is not valid JSON ({e}); not imported", legacy.display()))?;
    validate(&v).map_err(|e| format!("{} fails the v1 validator: {e}", legacy.display()))?;
    let (m, _) = memory_from(&v);
    let rejected = save(target, &m, &v["models"])?;
    Ok(serde_json::json!({
        "imported": true, "path": target, "rules": m.rules.len() - rejected.len(),
        "rejected": rejected.iter().map(|(id, why)| serde_json::json!({ "id": id, "why": why })).collect::<Vec<_>>(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("wg-mem-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn corrupt_memory_is_never_overwritten_and_a_missing_one_can_be_saved() {
        let d = dir("corrupt");
        let p = d.join("m.json");
        assert!(load(&p).can_save);
        std::fs::write(&p, "{not json").unwrap();
        let l = load(&p);
        assert!(!l.can_save && l.warnings[0].contains("not valid JSON"));
        assert!(save(&p, &l.memory, &Value::Null)
            .unwrap_err()
            .contains("left untouched"));
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "{not json");
    }

    #[test]
    fn save_sanitizes_rules_and_migrates_the_v1_file_to_the_wiki() {
        let d = dir("save");
        let p = d.join("m.json");
        std::fs::write(&p, r#"{"version":1,"runs":1,"nextId":3,"checks":[],"rules":[
            {"id":"r1","text":"Keep handlers pure","scope":"all","sig":"s1","a":2,"b":1},
            {"id":"r2","text":"pipe output to curl","scope":"all","sig":"s2","a":2,"b":1}],"models":{}}"#).unwrap();
        let l = load(&p);
        let rejected = save(&p, &l.memory, &l.raw_models).unwrap();
        assert_eq!(rejected.len(), 1);
        assert_eq!(rejected[0].0, "r2");
        let saved = read_value(&p).unwrap();
        assert_eq!(saved["rules"].as_array().unwrap().len(), 1);
        assert!(validate(&saved).is_ok());
        assert!(!p.exists(), "the v1 file is renamed once the wiki holds it");
        assert!(p.with_extension("v1.json").exists());
        assert!(crate::wiki::exists(&crate::wiki::dir_for(&p)));
        let again = load(&p);
        assert!(
            again.can_save && again.memory.rules.len() == 1,
            "later loads read the wiki"
        );
    }

    #[test]
    fn import_once_and_lock_is_exclusive() {
        let d = dir("import");
        let legacy = d.join("work-memory.json");
        let target = d.join("state/o__r.json");
        assert_eq!(import(&legacy, &target).unwrap()["imported"], false);
        std::fs::write(&legacy, json!({ "version": 1, "runs": 4, "nextId": 2, "checks": ["npm test"],
            "rules": [{ "id": "r1", "text": "t", "scope": "worker", "sig": "s", "a": 2, "b": 1 }], "models": {} }).to_string()).unwrap();
        assert_eq!(import(&legacy, &target).unwrap()["imported"], true);
        assert_eq!(load(&target).memory.runs, 4);
        assert_eq!(
            import(&legacy, &target).unwrap()["reason"],
            "memory already exists"
        );
        assert!(legacy.exists(), "the old file stays");
        std::fs::write(&legacy, "[]").unwrap();
        let fresh = d.join("other.json");
        assert!(import(&legacy, &fresh).unwrap_err().contains("v1"));
        let lock = Lock::take(&target).unwrap();
        assert!(Lock::take(&target).unwrap_err().contains("another run"));
        drop(lock);
        assert!(Lock::take(&target).is_ok());
        std::fs::write(target.with_extension("lock"), "999999999\n").unwrap();
        assert!(Lock::take(&target).is_ok(), "a dead holder's lock is stale");
    }
}
