//! The runtime evidence finalize commits (design §9.6 "Finalize"). Every evidence check's latest
//! token must pass at the current tree, with any harness change decided, and the bytes kept in the
//! run dir must still hash to what the kernel validated. `.haruspex/evidence/<task>/runtime/` gets
//! `runtime.json`, written from the MAC'd tokens, plus those bytes under `<check>/`; never a fresh
//! read of the harness's work dir.

use crate::engine::evidence::component;
use crate::engine::kernel::{evidence_holds, harness_escalation_id};
use crate::tokens::{CheckResult, RuntimeEvidence};
use crate::tokens_store::RunMeta;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::path::{Component, Path, PathBuf};

/// What finalize writes: `files` relative to `dir`, which is relative to the repo root.
#[derive(Debug, PartialEq)]
pub struct RuntimeFiles {
    pub dir: PathBuf,
    pub files: Vec<(PathBuf, Vec<u8>)>,
}

/// §9.5 step 1's runtime requirement and the files that prove it; `None` when the run had no
/// evidence checks. An error is the reason finalize refuses. The check's latest `CheckResult`
/// must be the passing run that minted the token: an invalid run mints no token, so an older one
/// alone proves nothing.
pub fn collect(
    run_dir: &Path,
    meta: &RunMeta,
    checks: &[CheckResult],
    runtime: &[RuntimeEvidence],
    tree: &str,
) -> Result<Option<RuntimeFiles>, String> {
    if meta.evidence.is_empty() && meta.evidence_dropped.is_empty() {
        return Ok(None);
    }
    crate::ids::task_id(&meta.task_id)?;
    let (mut summaries, mut files) = (Vec::new(), Vec::new());
    for check in &meta.evidence {
        crate::ids::check_name(check)?;
        let r = evidence_holds(runtime, &meta.decided, check, tree)?;
        let latest = checks.iter().rev().find(|c| c.name() == check);
        if !latest.is_some_and(|c| c.passed() && c.tree() == tree && c.nonce() == r.label()) {
            return Err(format!(
                "check {check}'s latest run at this tree left no passing runtime evidence"
            ));
        }
        let stored = run_dir
            .join("evidence")
            .join(component(r.label()))
            .join(check)
            .join("artifacts");
        for (path, sha) in r.artifacts() {
            let rel = plain(path)?;
            let bytes = std::fs::read(stored.join(&rel)).map_err(|e| {
                format!("cannot read the stored runtime evidence {check}/{path}: {e}")
            })?;
            if format!("{:x}", Sha256::digest(&bytes)) != sha {
                return Err(format!(
                    "incident: the stored runtime evidence {check}/{path} changed after validation"
                ));
            }
            files.push((Path::new(check).join(rel), bytes));
        }
        let mut v = r.to_json();
        v["harness_decision"] = json!(r.harness_change().map(harness_escalation_id));
        summaries.push(v);
    }
    let mut summary = json!({ "task": meta.task_id, "tree": tree, "checks": summaries });
    if !meta.evidence_dropped.is_empty() {
        summary["dropped"] = json!({ "checks": meta.evidence_dropped,
            "why": "the owner dropped runtime evidence for this task" });
    }
    let text = serde_json::to_string_pretty(&summary).expect("serializes") + "\n";
    files.push((PathBuf::from("runtime.json"), text.into_bytes()));
    Ok(Some(RuntimeFiles {
        dir: Path::new(".haruspex/evidence")
            .join(&meta.task_id)
            .join("runtime"),
        files,
    }))
}

/// A relative path of plain names only, so a join stays under its base.
fn plain(path: &str) -> Result<PathBuf, String> {
    let p = Path::new(path);
    if path.is_empty() || !p.components().all(|c| matches!(c, Component::Normal(_))) {
        return Err(format!(
            "runtime evidence path {path:?} is not a plain relative path"
        ));
    }
    Ok(p.to_path_buf())
}

impl RuntimeFiles {
    /// Every part of `dir` under `root` that exists is a real directory. The worktree is the
    /// agent's and the tree fingerprint ignores `.haruspex`, so a planted symlink there would send
    /// the delete and the write outside the repo, and git would commit only the link.
    pub fn check_dest(&self, root: &Path) -> Result<(), String> {
        let mut p = root.to_path_buf();
        for c in self.dir.components() {
            p.push(c);
            match std::fs::symlink_metadata(&p) {
                Ok(m) if m.is_dir() => {}
                Ok(_) => {
                    return Err(format!(
                        "incident: {} is not a plain directory",
                        p.display()
                    ))
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
                Err(e) => return Err(format!("cannot inspect {}: {e}", p.display())),
            }
        }
        Ok(())
    }

    /// Writes these files and stages exactly them, forced past any ignore rule the worktree
    /// holds, then checks the index has every one.
    pub fn stage(&self, root: &Path) -> Result<(), String> {
        self.write(root)?;
        let dir = self.dir.to_string_lossy();
        crate::git::git(root, &["add", "-f", "-A", "--", &dir], &[])?;
        let listed = crate::git::git(root, &["ls-files", "-z", "--", &dir], &[])?;
        let have: std::collections::BTreeSet<&str> =
            listed.split('\0').filter(|s| !s.is_empty()).collect();
        for (rel, _) in &self.files {
            let want = self.dir.join(rel);
            if !have.contains(want.to_string_lossy().as_ref()) {
                return Err(format!(
                    "runtime evidence {} was not staged",
                    want.display()
                ));
            }
        }
        Ok(())
    }

    /// Puts the index back to HEAD for `dir` after a finalize that stopped, so the next attempt's
    /// code commit cannot carry the evidence.
    pub fn unstage(&self, root: &Path) -> Result<(), String> {
        crate::git::git(
            root,
            &["reset", "-q", "--", &self.dir.to_string_lossy()],
            &[],
        )
        .map(|_| ())
    }

    /// Replaces `root/dir` with exactly these files, so nothing else the worktree held there is
    /// committed as evidence.
    pub fn write(&self, root: &Path) -> Result<(), String> {
        self.check_dest(root)?;
        let dir = root.join(&self.dir);
        match std::fs::remove_dir_all(&dir) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("cannot clear {}: {e}", dir.display())),
        }
        for (rel, bytes) in &self.files {
            let p = dir.join(rel);
            if let Some(d) = p.parent() {
                std::fs::create_dir_all(d)
                    .map_err(|e| format!("cannot create {}: {e}", d.display()))?;
            }
            std::fs::write(&p, bytes).map_err(|e| format!("cannot write {}: {e}", p.display()))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime_verify::Evidence;
    use crate::tokens::RuntimePin;

    fn scratch(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("wg-rt-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    fn files() -> RuntimeFiles {
        RuntimeFiles {
            dir: PathBuf::from(".haruspex/evidence/T-1/runtime"),
            files: vec![
                (PathBuf::from("verify/add.log"), b"drove add\n".to_vec()),
                (PathBuf::from("runtime.json"), b"{}\n".to_vec()),
            ],
        }
    }

    #[test]
    fn a_planted_symlink_is_refused_and_nothing_outside_the_repo_is_touched() {
        let root = scratch("link");
        let outside = scratch("outside");
        std::fs::create_dir_all(outside.join("runtime")).unwrap();
        std::fs::write(outside.join("runtime/keep"), "mine").unwrap();
        std::fs::create_dir_all(root.join(".haruspex/evidence")).unwrap();
        std::os::unix::fs::symlink(&outside, root.join(".haruspex/evidence/T-1")).unwrap();
        let e = files().write(&root).unwrap_err();
        assert!(
            e.starts_with("incident:") && e.contains("not a plain directory"),
            "{e}"
        );
        assert_eq!(
            std::fs::read_to_string(outside.join("runtime/keep")).unwrap(),
            "mine"
        );
        assert!(!outside.join("runtime/runtime.json").exists());
        for d in [root, outside] {
            std::fs::remove_dir_all(d).unwrap();
        }
    }

    #[test]
    fn staging_gets_past_a_planted_gitignore_and_unstaging_puts_the_index_back() {
        let root = scratch("stage");
        let g = |args: &[&str]| {
            let o = std::process::Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@t", "-C"])
                .arg(&root)
                .args(args)
                .output()
                .unwrap();
            assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
            String::from_utf8_lossy(&o.stdout).into_owned()
        };
        g(&["init", "-q"]);
        g(&["commit", "-q", "--allow-empty", "-m", "init"]);
        std::fs::create_dir_all(root.join(".haruspex")).unwrap();
        std::fs::write(
            root.join(".haruspex/.gitignore"),
            "evidence/*/runtime/\n*.log\n",
        )
        .unwrap();
        let rt = files();
        rt.stage(&root).unwrap();
        let staged = g(&["diff", "--cached", "--name-only"]);
        assert!(
            staged.contains(".haruspex/evidence/T-1/runtime/verify/add.log"),
            "{staged}"
        );
        assert!(
            staged.contains(".haruspex/evidence/T-1/runtime/runtime.json"),
            "{staged}"
        );
        rt.unstage(&root).unwrap();
        assert_eq!(g(&["diff", "--cached", "--name-only"]), "");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_harness_change_counts_only_with_the_owners_decision_and_is_recorded() {
        let run_dir = scratch("harness");
        let ev = Evidence {
            tree: "tree-1".into(),
            harness_exit: 0,
            passed: true,
            features: vec![],
        };
        let sha = "ab".repeat(32);
        let pin = RuntimePin {
            base: "base",
            left_out: vec![],
            removed: vec![],
            harness_change: Some(sha.clone()),
        };
        let token = RuntimeEvidence::new("verify", "check:regression", &ev, pin);
        let check = CheckResult::new("verify", "cmd", 0, "", "tree-1", "check:regression");
        let mut meta = RunMeta {
            task_id: "T-1".into(),
            evidence: vec!["verify".into()],
            ..RunMeta::default()
        };
        let run = |meta: &RunMeta| {
            collect(
                &run_dir,
                meta,
                std::slice::from_ref(&check),
                std::slice::from_ref(&token),
                "tree-1",
            )
        };
        let e = run(&meta).unwrap_err();
        assert!(
            e.contains("HARNESS-abababababab has no owner decision"),
            "{e}"
        );
        meta.decided = vec!["HARNESS-abababababab".into()];
        let rt = run(&meta).unwrap().unwrap();
        let summary: serde_json::Value = serde_json::from_slice(&rt.files[0].1).unwrap();
        assert_eq!(
            summary["checks"][0]["harness_decision"],
            "HARNESS-abababababab"
        );
        std::fs::remove_dir_all(run_dir).unwrap();
    }

    #[test]
    fn a_passing_token_does_not_count_once_a_later_run_of_its_check_failed() {
        let run_dir = scratch("stale");
        let ev = Evidence {
            tree: "tree-1".into(),
            harness_exit: 0,
            passed: true,
            features: vec![],
        };
        let pin = RuntimePin {
            base: "base",
            left_out: vec![],
            removed: vec![],
            harness_change: None,
        };
        let token = RuntimeEvidence::new("verify", "check:regression", &ev, pin);
        let meta = RunMeta {
            task_id: "T-1".into(),
            evidence: vec!["verify".into()],
            ..RunMeta::default()
        };
        // An invalid evidence run mints no token, only a failing CheckResult under its own label.
        let checks = [
            CheckResult::new("verify", "cmd", 0, "", "tree-1", "check:regression"),
            CheckResult::new("verify", "cmd", 1, "not valid", "tree-1", "check:qa"),
        ];
        let e = collect(
            &run_dir,
            &meta,
            &checks,
            std::slice::from_ref(&token),
            "tree-1",
        )
        .unwrap_err();
        assert!(
            e.contains("latest run at this tree left no passing runtime evidence"),
            "{e}"
        );
        let _ = std::fs::remove_dir_all(run_dir);
    }

    #[test]
    fn only_plain_relative_paths_are_joined() {
        assert!(plain("add.log").is_ok());
        assert!(plain("shots/add.png").is_ok());
        for bad in ["", "/etc/passwd", "../x", "a/../../x", "./a"] {
            assert!(plain(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn writing_replaces_whatever_the_worktree_held_in_the_runtime_dir() {
        let root = scratch("write");
        let rt = files();
        std::fs::create_dir_all(root.join(&rt.dir).join("verify")).unwrap();
        std::fs::write(root.join(&rt.dir).join("verify/planted.log"), "fake").unwrap();
        rt.write(&root).unwrap();
        assert!(!root.join(&rt.dir).join("verify/planted.log").exists());
        assert_eq!(
            std::fs::read(root.join(&rt.dir).join("verify/add.log")).unwrap(),
            b"drove add\n"
        );
        assert_eq!(
            std::fs::read(root.join(&rt.dir).join("runtime.json")).unwrap(),
            b"{}\n"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }
}
