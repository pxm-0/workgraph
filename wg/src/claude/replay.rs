//! Resume (design §7.4): the answers an interrupted run already got are fed again instead of
//! calling `claude` twice. Only a run of the same binary and assets replays; its raw envelopes come
//! from its own log under the agent-denied `~/.workgraph/runs/`, and each is parsed again by the
//! same validators, so a replayed answer is trusted exactly as much as a live one. A run whose guard
//! log holds an incident never replays.

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// One recorded answer: its label, the provider that gave it, and the raw stdout.
#[derive(Clone, Debug, PartialEq)]
pub struct Recorded {
    pub label: String,
    pub provider: String,
    pub stdout: String,
}

#[derive(Debug, Default)]
pub struct Replay {
    pub from: Option<PathBuf>,
    left: Mutex<Vec<Recorded>>,
}

/// The binary's version stamp: sha256 of its own file, 12 hex digits.
pub fn binary_hash() -> String {
    std::env::current_exe()
        .ok()
        .and_then(|p| crate::haruspex::cli::sha256_file(&p).ok())
        .map(|h| h[..12].to_string())
        .unwrap_or_else(|| "unknown".into())
}

/// What the run journal says about versions: `(binary, assets)` of its `run_started`.
pub fn versions(journal: &[Value]) -> Option<(String, String)> {
    let s = journal.iter().find(|e| e["kind"] == "run_started")?;
    Some((
        s["binary"].as_str()?.to_string(),
        s["assets"].as_str()?.to_string(),
    ))
}

/// Decisions a rerun may carry and still reuse the earlier run's Reading and challenge: the owner
/// answers each outside the plan (an allowed check, a fixed baseline, edits on top of dirty files).
pub const MECHANICAL: &[&str] = &["CHECKS", "BASELINE", "DIRTY"];

/// The labels a planning replay keeps: the Reading, its gate retry and the challenge.
const PLANNING: &[&str] = &[
    "read",
    "read!retry",
    "read!gate",
    "challenge",
    "challenge!retry",
];

/// What `run_started` records so a rerun can tell it plans the same thing.
pub fn planning_stamp(task: &str, head: &str, user_changes: &[String]) -> Value {
    json!({
        "task_sha256": format!("{:x}", Sha256::digest(task.as_bytes())),
        "head": head,
        "user_changes": user_changes,
    })
}

impl Replay {
    /// The Reading and challenge `run_dir` recorded, for a rerun of the same task at the same
    /// commit and uncommitted files whose decisions are all `MECHANICAL`; else why not.
    pub fn planning(
        run_dir: &Path,
        binary: &str,
        assets: &str,
        stamp: &Value,
        decided: &[String],
    ) -> Result<Replay, String> {
        if let Some(d) = decided.iter().find(|d| !MECHANICAL.contains(&d.as_str())) {
            return Err(format!("decision {d} may change the plan"));
        }
        let journal = crate::journal::read(&run_dir.join("journal.jsonl"))?;
        let started = journal
            .iter()
            .find(|e| e["kind"] == "run_started")
            .ok_or("the run journal has no run_started")?;
        for key in ["task_sha256", "head", "user_changes"] {
            if started[key].is_null() || started[key] != stamp[key] {
                return Err(format!("the earlier run planned another {key}"));
            }
        }
        let r = Replay::load(run_dir, binary, assets)?;
        let kept: Vec<Recorded> = r
            .left
            .into_inner()
            .map_err(|_| "the replay lock is poisoned")?
            .into_iter()
            .filter(|rec| PLANNING.contains(&rec.label.as_str()))
            .collect();
        Ok(Replay {
            from: r.from,
            left: Mutex::new(kept),
        })
    }

    pub fn none() -> Replay {
        Replay::default()
    }

    /// The answers `run_dir` recorded, if its binary and assets equal `(binary, assets)`.
    pub fn load(run_dir: &Path, binary: &str, assets: &str) -> Result<Replay, String> {
        let journal = crate::journal::read(&run_dir.join("journal.jsonl"))?;
        match versions(&journal) {
            Some((b, a)) if b == binary && a == assets => {}
            Some((b, a)) => {
                return Err(format!(
                    "version pin: the run used binary {b} and assets {a}, this is {binary} and {assets}"
                ))
            }
            None => return Err("the run journal has no run_started".into()),
        }
        let guard = std::fs::read_to_string(run_dir.join("guard.jsonl")).unwrap_or_default();
        if guard
            .lines()
            .any(|l| l.contains("\"decision\":\"incident\""))
        {
            return Err("the run had a guard incident; it is never replayed".into());
        }
        let mut left = Vec::new();
        for e in journal
            .iter()
            .filter(|e| e["kind"] == "llm_finished" && e["outcome"] == "ok")
        {
            let (Some(label), Some(seq), Some(provider)) = (
                e["label"].as_str(),
                e["call_seq"].as_u64(),
                e["provider"].as_str(),
            ) else {
                continue;
            };
            let path = run_dir
                .join("logs")
                .join(format!("{}.json", super::runner::file_stem(seq, label)));
            let text = std::fs::read_to_string(&path)
                .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
            let log: Value = serde_json::from_str(&text)
                .map_err(|e| format!("{} is not JSON: {e}", path.display()))?;
            if log["label"] != label {
                return Err(format!("{} does not hold {label}", path.display()));
            }
            left.push(Recorded {
                label: label.into(),
                provider: provider.into(),
                stdout: log["stdout"].as_str().unwrap_or_default().into(),
            });
        }
        Ok(Replay {
            from: Some(run_dir.to_path_buf()),
            left: Mutex::new(left),
        })
    }

    /// The next recorded answer for `label`, removed so it is used once.
    pub fn take(&self, label: &str) -> Option<Recorded> {
        let mut g = self.left.lock().ok()?;
        let i = g.iter().position(|r| r.label == label)?;
        Some(g.remove(i))
    }

    pub fn len(&self) -> usize {
        self.left.lock().map(|g| g.len()).unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn run(name: &str, binary: &str, incident: bool) -> PathBuf {
        run_with(name, binary, incident, json!({}), &[])
    }

    fn run_with(
        name: &str,
        binary: &str,
        incident: bool,
        stamp: Value,
        more: &[(u64, &str, &str)],
    ) -> PathBuf {
        let d = std::env::temp_dir().join(format!("wg-replay-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("logs")).unwrap();
        let j = crate::journal::Journal::open(&d.join("journal.jsonl"), "r-1").unwrap();
        let mut started = json!({ "binary": binary, "assets": "a1" });
        if let (Some(s), Some(extra)) = (started.as_object_mut(), stamp.as_object()) {
            s.extend(extra.clone());
        }
        j.append("run_started", started).unwrap();
        let base = [(2, "read", "ok"), (3, "work:a", "Died"), (4, "read", "ok")];
        for &(seq, label, outcome) in base.iter().chain(more) {
            j.append("llm_finished", json!({ "label": label, "call_seq": seq, "outcome": outcome, "provider": "subscription" })).unwrap();
            let stem = crate::claude::runner::file_stem(seq, label);
            std::fs::write(
                d.join("logs").join(format!("{stem}.json")),
                json!({ "label": label, "stdout": format!("out{seq}") }).to_string(),
            )
            .unwrap();
        }
        if incident {
            std::fs::write(d.join("guard.jsonl"), "{\"decision\":\"incident\"}\n").unwrap();
        }
        d
    }

    #[test]
    fn ok_answers_replay_once_each_in_order() {
        let r = Replay::load(&run("ok", "b1", false), "b1", "a1").unwrap();
        assert_eq!(r.len(), 2);
        assert_eq!(r.take("read").unwrap().stdout, "out2");
        assert_eq!(r.take("read").unwrap().stdout, "out4");
        assert!(r.take("read").is_none() && r.take("work:a").is_none());
        assert!(r.is_empty() && Replay::none().is_empty());
    }

    #[test]
    fn another_version_or_an_incident_never_replays() {
        assert!(Replay::load(&run("v", "b1", false), "b2", "a1")
            .unwrap_err()
            .contains("version pin"));
        assert!(Replay::load(&run("v2", "b1", false), "b1", "a2")
            .unwrap_err()
            .contains("version pin"));
        assert!(Replay::load(&run("inc", "b1", true), "b1", "a1")
            .unwrap_err()
            .contains("incident"));
        assert!(Replay::load(Path::new("/nonexistent"), "b", "a").is_err());
        assert_eq!(binary_hash().len(), 12);
    }

    fn planned(name: &str) -> PathBuf {
        let stamp = planning_stamp("add x", "h1", &["wip.md".to_string()]);
        run_with(
            name,
            "b1",
            false,
            stamp,
            &[
                (5, "read!gate", "ok"),
                (6, "challenge", "ok"),
                (7, "review#1", "ok"),
            ],
        )
    }

    #[test]
    fn a_mechanical_rerun_replays_only_the_reading_and_challenge() {
        let stamp = planning_stamp("add x", "h1", &["wip.md".to_string()]);
        let decided = vec!["CHECKS".to_string(), "BASELINE".to_string()];
        let r = Replay::planning(&planned("plan"), "b1", "a1", &stamp, &decided).unwrap();
        assert_eq!(
            r.len(),
            4,
            "read twice, read!gate and challenge; never review#1"
        );
        assert_eq!(r.take("challenge").unwrap().stdout, "out6");
        assert!(r.take("review#1").is_none() && r.take("work:a").is_none());
    }

    #[test]
    fn a_planning_decision_or_another_task_commit_or_dirty_set_never_replays() {
        let stamp = planning_stamp("add x", "h1", &["wip.md".to_string()]);
        let d = planned("never");
        let err = |s: &Value, decided: &[&str]| {
            let decided: Vec<String> = decided.iter().map(|s| s.to_string()).collect();
            Replay::planning(&d, "b1", "a1", s, &decided).unwrap_err()
        };
        assert!(err(&stamp, &["CHECKS", "FM-002"]).contains("FM-002"));
        let other = |task: &str, head: &str, dirty: &[&str]| {
            let dirty: Vec<String> = dirty.iter().map(|s| s.to_string()).collect();
            planning_stamp(task, head, &dirty)
        };
        assert!(err(&other("add y", "h1", &["wip.md"]), &[]).contains("task_sha256"));
        assert!(err(&other("add x", "h2", &["wip.md"]), &[]).contains("head"));
        assert!(err(&other("add x", "h1", &[]), &[]).contains("user_changes"));
        let unstamped = run("unstamped", "b1", false);
        assert!(Replay::planning(&unstamped, "b1", "a1", &stamp, &[]).is_err());
        assert!(Replay::planning(&d, "b2", "a1", &stamp, &[])
            .unwrap_err()
            .contains("version pin"));
    }
}
