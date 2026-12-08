//! Runs one evidence check (design §9.6): an empty dir the kernel made, the owner-approved command
//! with `WG_EVIDENCE_DIR`, its process group killed and the `verify` container removed, the
//! harness pinned against the base, then the untrusted manifest validated against the map at the
//! tree under test; the raw dir is removed after. The `CheckResult` it mints
//! passes only when the evidence is valid and every feature passed but those left out at baseline;
//! its tail is what the kernel writes, never the harness's own stdout.

use super::kernel::Kernel;
use super::RunCtx;
use crate::runtime_verify::{self, Evidence, Harness};
use crate::tokens::{CheckResult, RuntimeEvidence, RuntimePin};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use wg_factory::api::{Decision, Escalation};

/// The kernel's fixed cleanup, run through the repo's `factory_compose` like the check itself.
pub const REMOVE_VERIFY: &str = "rm -fsv verify";

/// What one evidence run left. Made once per run and matched at once, so not boxed.
#[allow(clippy::large_enum_variant)]
pub enum Outcome {
    /// The harness ran and the kernel judged it. `evidence` is `None` when it was not valid;
    /// `failed` lists the features that failed (empty when the evidence was not valid).
    Ran {
        result: CheckResult,
        evidence: Option<RuntimeEvidence>,
        failed: Vec<String>,
    },
    /// Exit 75, the runner refused, or the kernel could not clean up: no unit is blamed, the
    /// owner decides.
    Unavailable(String),
    /// The task changed the harness and the owner has not approved this exact diff: whatever
    /// the run says, it waits for them, and no unit is blamed.
    HarnessChanged(Escalation),
}

/// The chain's evidence checks, the owner's "drop runtime evidence" answer, and the base pin
/// (design §9.6). The pin is taken before any agent runs.
pub fn setup(ctx: &RunCtx, decisions: &[Decision], k: &mut Kernel) -> Result<(), String> {
    let evidence: Vec<String> =
        k.qa.iter()
            .filter(|n| ctx.cfg.check(&ctx.repo_name, n).is_some_and(|c| c.evidence))
            .cloned()
            .collect();
    if evidence.is_empty() {
        return Ok(());
    }
    let dropped = decisions.iter().any(|d| {
        d.id.starts_with("RUNTIME-") && d.answer.trim().to_lowercase().starts_with("drop")
    });
    if dropped {
        k.qa.retain(|n| !evidence.contains(n));
        ctx.journal.append(
            "runtime_dropped",
            json!({ "checks": evidence, "why": "the owner dropped runtime evidence for this task" }),
        )?;
        k.evidence_dropped = evidence;
        return Ok(());
    }
    let upstream = ctx.shift.as_ref().map(|s| format!("origin/{}", s.base));
    let base = ctx.ports.repo.base(upstream.as_deref())?;
    ctx.journal
        .append("runtime_base", json!({ "base": base, "checks": evidence }))?;
    k.runtime_base = Some(base);
    k.evidence = evidence;
    Ok(())
}

/// `check:qa#1` as one path component.
pub(crate) fn component(label: &str) -> String {
    label
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "-_.".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// A fresh, empty, private dir under the work tree, outside the agent-denied state dir.
fn fresh_dir(ctx: &RunCtx, label: &str, check: &str) -> Result<PathBuf, String> {
    let parent = ctx
        .dirs
        .work()
        .join("evidence")
        .join(&ctx.run_id)
        .join(component(label));
    crate::state_dirs::private_dir(&parent)?;
    let dir = parent.join(check);
    std::fs::create_dir(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    Ok(dir)
}

pub fn run(ctx: &RunCtx, k: &Kernel, label: &str, check: &str) -> Result<Outcome, String> {
    let entry = ctx
        .cfg
        .check(&ctx.repo_name, check)
        .filter(|e| e.evidence)
        .ok_or_else(|| format!("{check} is not an approved evidence check"))?;
    let compose = ctx
        .cfg
        .repo(&ctx.repo_name)
        .and_then(|r| r.factory_compose.as_deref());
    if compose.is_none() {
        return Ok(Outcome::Unavailable(
            "evidence checks run only through the repo's factory_compose".into(),
        ));
    }
    let dir = fresh_dir(ctx, label, check)?;
    let ran = ctx.ports.checks.run_evidence(
        label,
        &entry.factory,
        REMOVE_VERIFY,
        crate::checks::CHECK_TIMEOUT,
        &dir,
    );
    let out = match ran {
        Ok(ran) => judge(ctx, k, label, check, &entry.factory, &dir, ran),
        Err(why) => Ok(Outcome::Unavailable(format!(
            "the check runner could not run it: {why}"
        ))),
    };
    // The validated bytes are kept by `store`; the raw dir goes on every path.
    if let Err(e) = std::fs::remove_dir_all(&dir) {
        ctx.journal.append(
            "error",
            json!({ "label": label, "error": format!("cannot remove {}: {e}", dir.display()) }),
        )?;
    }
    out
}

/// The harness pin first, so a task that changed the harness never gets blamed or parked on
/// what that harness said; then the cleanup, the doctor's exit 75, and the evidence itself.
fn judge(
    ctx: &RunCtx,
    k: &Kernel,
    label: &str,
    check: &str,
    command: &str,
    dir: &Path,
    ran: crate::ports::EvidenceRun,
) -> Result<Outcome, String> {
    let (code, harness_tail) = ran.harness;
    let base = k
        .runtime_base
        .as_deref()
        .ok_or("no base pin was taken for runtime evidence")?;
    let map = runtime_verify::harness(&ctx.repo);
    let mapped = match &map {
        Ok(Harness::Present { features }) => features.clone(),
        _ => BTreeSet::new(),
    };
    let diff = ctx.ports.repo.harness_diff(base)?;
    let change = (!diff.is_empty()).then(|| format!("{:x}", Sha256::digest(diff.as_bytes())));
    let removed: Vec<String> = ctx
        .ports
        .repo
        .base_features(base)?
        .into_iter()
        .filter(|id| !mapped.contains(id))
        .collect();
    if let Some(sha) = &change {
        if !k
            .decided
            .contains(&super::kernel::harness_escalation_id(sha))
        {
            return Ok(Outcome::HarnessChanged(harness_escalation(sha, &removed)));
        }
    }
    let (rm, rm_tail) = ran.cleanup;
    if rm != 0 {
        return Ok(Outcome::Unavailable(format!(
            "the kernel could not remove the verify container (exit {rm}): {}",
            rm_tail.lines().last().unwrap_or("")
        )));
    }
    if code == runtime_verify::UNAVAILABLE_EXIT {
        return Ok(Outcome::Unavailable(format!(
            "the harness's doctor found the environment unusable: {}",
            harness_tail.lines().last().unwrap_or("")
        )));
    }
    let tree = ctx.ports.repo.tree()?;
    let validated = match map {
        Ok(Harness::Present { features }) => runtime_verify::validate(&features, dir, code, &tree),
        Ok(Harness::NotConfigured) => Err(format!(
            "the tree has no harness at {}",
            runtime_verify::HARNESS_DIR
        )),
        Err(e) => Err(e),
    };
    let ev = match validated {
        Ok(ev) => ev,
        Err(why) => {
            journal(
                ctx,
                label,
                check,
                &tree,
                json!({ "valid": false, "error": why }),
            )?;
            let tail = format!(
                "runtime evidence for {check} is not valid: {why}\n--- harness output ---\n{}",
                last_lines(&harness_tail, 30)
            );
            let exit = if code == 0 { 1 } else { code };
            return Ok(Outcome::Ran {
                result: CheckResult::new(check, command, exit, &tail, &tree, label),
                evidence: None,
                failed: vec![],
            });
        }
    };
    store(ctx, label, check, &ev)?;
    let pin = RuntimePin {
        base,
        left_out: k.runtime_left_out.get(check).cloned().unwrap_or_default(),
        removed,
        harness_change: change,
    };
    let token = RuntimeEvidence::new(check, label, &ev, pin);
    journal(
        ctx,
        label,
        check,
        &tree,
        json!({ "valid": true, "passed": token.passed(), "features": token.features(),
                "left_out": token.left_out(), "removed": token.removed(),
                "harness_change": token.harness_change() }),
    )?;
    let failed: Vec<String> = ev
        .features
        .iter()
        .filter(|f| !f.passed)
        .map(|f| f.id.clone())
        .collect();
    let exit = match (token.passed(), code) {
        (true, _) => 0,
        (false, 0) => 1,
        (false, c) => c,
    };
    let tail = tail(&ev, token.left_out());
    Ok(Outcome::Ran {
        result: CheckResult::new(check, command, exit, &tail, &tree, label),
        evidence: Some(token),
        failed,
    })
}

fn last_lines(text: &str, n: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

/// The fixer's tail: each failed feature with the last lines of its first artifact, 40 lines in all.
fn tail(ev: &Evidence, left_out: &[String]) -> String {
    let mut out = Vec::new();
    for f in ev.features.iter().filter(|f| !f.passed) {
        let note = if left_out.contains(&f.id) {
            " (already failing at baseline, not blamed)"
        } else {
            ""
        };
        out.push(format!("feature {} failed{note}", f.id));
        if let Some(a) = f.artifacts.first().filter(|_| note.is_empty()) {
            out.push(format!("--- {} ---", crate::ids::one_line(&a.path, 64)));
            out.push(last_lines(&String::from_utf8_lossy(&a.data), 8));
        }
    }
    if out.is_empty() {
        out.push(format!(
            "runtime evidence: all {} features passed",
            ev.features.len()
        ));
    }
    crate::exec::run::tail(&out.join("\n"))
}

/// The validated bytes, kept under the run's trusted state dir for finalize (§9.6 step 6).
fn store(ctx: &RunCtx, label: &str, check: &str, ev: &Evidence) -> Result<(), String> {
    let dir = ctx
        .run_dir
        .join("evidence")
        .join(component(label))
        .join(check);
    crate::state_dirs::private_dir(&dir)?;
    let write = |p: &Path, bytes: &[u8]| {
        if let Some(d) = p.parent() {
            crate::state_dirs::private_dir(d)?;
        }
        std::fs::write(p, bytes).map_err(|e| format!("cannot write {}: {e}", p.display()))
    };
    write(
        &dir.join("runtime.json"),
        serde_json::to_string_pretty(ev)
            .map_err(|e| e.to_string())?
            .as_bytes(),
    )?;
    for a in ev.features.iter().flat_map(|f| &f.artifacts) {
        // validate() accepted only plain relative paths, so this stays under `dir`.
        write(&dir.join("artifacts").join(&a.path), &a.data)?;
    }
    Ok(())
}

fn journal(
    ctx: &RunCtx,
    label: &str,
    check: &str,
    tree: &str,
    detail: serde_json::Value,
) -> Result<(), String> {
    ctx.journal.append(
        "runtime_evidence",
        json!({ "label": label, "check": check, "tree": tree, "detail": detail }),
    )?;
    Ok(())
}

/// The owner's question when a task changed the harness: its evidence counts only on a decision
/// that names this exact diff.
fn harness_escalation(sha: &str, removed: &[String]) -> Escalation {
    let removed = if removed.is_empty() {
        String::new()
    } else {
        format!(" It removes mapped features: {}.", removed.join(", "))
    };
    Escalation {
        id: super::kernel::harness_escalation_id(sha),
        severity: wg_factory::api::Severity::High,
        question: format!(
            "This task changed the runtime-verification harness ({}; diff sha256 {sha}).{removed} Its runtime evidence counts only if you approve this exact change. Approve it, or say what to change?",
            runtime_verify::HARNESS_DIR
        ),
        recommendation: "Read the harness diff on the task branch before approving".into(),
        options: vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_become_one_safe_component() {
        assert_eq!(component("check:qa#1"), "check_qa_1");
        assert_eq!(component("../x"), ".._x");
    }

    #[test]
    fn the_tail_names_failed_features_and_spares_those_left_out() {
        let art = |d: &str| runtime_verify::Artifact {
            path: "add.log".into(),
            sha256: String::new(),
            bytes: d.len() as u64,
            data: d.as_bytes().to_vec(),
        };
        let ev = Evidence {
            tree: "t".into(),
            harness_exit: 1,
            passed: false,
            features: vec![
                runtime_verify::FeatureEvidence {
                    id: "add".into(),
                    passed: false,
                    artifacts: vec![art("step 1\nexpected 5, got 6")],
                },
                runtime_verify::FeatureEvidence {
                    id: "list".into(),
                    passed: false,
                    artifacts: vec![art("broken on main")],
                },
            ],
        };
        let t = tail(&ev, &["list".into()]);
        assert!(t.contains("feature add failed\n--- add.log ---\nstep 1\nexpected 5, got 6"));
        assert!(t.contains("feature list failed (already failing at baseline, not blamed)"));
        assert!(!t.contains("broken on main"));
    }
}
