//! The kernel's own view of a run: its copy of the Reading, the escalations it records itself, the
//! gate it derives from its own baseline, its tokens, and the integrity snapshots (design §4.1,
//! §9.2-§9.4). The factory cannot change any of it.

use super::RunCtx;
use crate::haruspex::contract::{self, Contract};
use crate::haruspex::tamper;
use crate::tokens::{CheckResult, ReviewPass, SandboxRun};
use serde_json::Value;
use wg_factory::api::{Escalation, Reading, Severity};
use wg_factory::engine::read::dirty_escalation;
use wg_factory::model::Unit;
use wg_factory::plan::scope::dirty_overlap;

/// The one blocker an honest Reading leaves (haruspex.py:867), pinned by a golden test.
pub const PENDING_APPROVAL: &str = "Human approval for ready_to_build is pending.";

#[derive(Default, Clone)]
pub struct Kernel {
    pub reading: Option<Reading>,
    pub challenge_escalations: Vec<Escalation>,
    pub challenge_added: Vec<wg_factory::api::Added>,
    pub read_escalations: Vec<Escalation>,
    pub decided: Vec<String>,
    pub resume_task: Option<String>,
    pub user_changes: Vec<String>,
    pub initializing: bool,
    pub start_branch: String,
    pub risky: Vec<(String, String)>,
    pub required: Vec<String>,
    pub baseline_done: bool,
    pub gate: Vec<String>,
    pub left_out: Vec<String>,
    /// Required checks whose attempts disagreed at the baseline: they stay in the gate, and a
    /// later flaky result of theirs counts as passed (`checks::run_with`).
    pub flaky: Vec<String>,
    pub checks: Vec<CheckResult>,
    pub review_pass: Option<ReviewPass>,
    /// The latest review reply, for the PR body.
    pub review: Option<wg_factory::api::Review>,
    pub approvals: Value,
    pub managed: String,
    pub contract: Option<Contract>,
    pub seen_sigs: Vec<String>,
    pub pins: std::collections::BTreeMap<String, String>,
    /// See `driver::Start::baseline_floor`.
    pub baseline_floor: Option<Vec<String>>,
    /// A risky unit was built, or the repo is always tainted: every later check, review command
    /// and verify goes to the sandbox (design §8.1).
    pub tainted: bool,
    /// Risky units whose Worker or Fixer ran, sandboxed.
    pub built_risky: Vec<String>,
    pub sandbox_runs: Vec<SandboxRun>,
    /// The chain's QA check set (its `checks` stages' names): once it has run, every later check
    /// run includes it, and publish needs it passing at the tree (design §6.3).
    pub qa: Vec<String>,
    /// The release plan writer's `ready`, as the kernel parsed it.
    pub release_plan_ready: Option<bool>,
    /// Whether the Reading's proof held, by the kernel's own run of its check (design v2 §4.1).
    pub proof_held: Option<bool>,
    /// Units a Worker or Fixer has run for, in order: the proof runs only while this is at most
    /// the proof unit.
    pub worked: Vec<String>,
    /// Review findings' repros the kernel reran, proven or refuted (design v2 §4.2).
    pub review_repros: Vec<super::qa_proof::ReviewRepro>,
    /// The knowledge pages still true of the tree, for Read, Challenge and Learn (v2 §7.4).
    pub knowledge: String,
    /// Learn's knowledge edits the kernel admitted; written with the memory save (v2 §7.5).
    pub wiki_edits: Vec<wg_factory::api::KnowledgeEdit>,
    /// Sigs memory already held a rule for when the run started.
    pub memory_sigs: Vec<String>,
    /// Failures that came back under a written rule and got no fix above `doc` (design v2 §4.3).
    pub ladder: Vec<(String, String)>,
    /// A perf task's bench measurements (design v2 §4).
    pub bench: Option<super::bench::Bench>,
}

fn esc(id: &str, question: String, recommendation: &str) -> Escalation {
    Escalation {
        id: id.into(),
        severity: Severity::High,
        question,
        recommendation: recommendation.into(),
        options: vec![],
    }
}

impl Kernel {
    /// The Reading's task, or (the release line, with no Reading) the task it works on.
    pub fn task_id(&self) -> String {
        self.reading
            .as_ref()
            .map(|r| r.task_id.clone())
            .or_else(|| self.resume_task.clone())
            .unwrap_or_default()
    }

    pub fn unit_files(&self, id: &str) -> Option<Vec<String>> {
        self.reading
            .as_ref()?
            .units
            .iter()
            .find(|u| u.id == id)
            .map(|u| u.files.clone())
    }

    /// Criteria ids the validators accept from the challenge and the review.
    pub fn known_criteria(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        if let Some(r) = &self.reading {
            out.extend(r.criteria.iter().map(|c| c.id.clone()));
            out.extend(r.units.iter().flat_map(|u| u.criteria.clone()));
        }
        out.extend(self.challenge_added.iter().map(|a| a.id.clone()));
        out
    }

    /// The Reading's proof and whether its check must fail (a repro) or pass (a pin).
    pub fn proof(&self) -> Option<(&wg_factory::api::Proof, bool)> {
        let r = self.reading.as_ref()?;
        Some((r.proof.as_ref()?, r.playbook.proof_must_fail()?))
    }

    /// Records the proof check's run: it held when a repro failed (having passed at the
    /// baseline) or a pin passed. A proof that held joins the gate.
    pub fn record_proof(&mut self, results: &[CheckResult]) -> Option<bool> {
        let (p, must_fail) = self.proof().map(|(p, m)| (p.check.clone(), m))?;
        let held = results.iter().find(|r| r.name() == p).is_some_and(|r| {
            if must_fail {
                !r.passed() && !self.left_out.contains(&p)
            } else {
                r.passed()
            }
        });
        self.proof_held = Some(held);
        if held && !self.gate.contains(&p) {
            self.gate.push(p);
        }
        Some(held)
    }

    /// `/correct`'s ladder: a failure that came back although memory held a rule for it shows
    /// prose did not hold, so Learn must propose a fix above `doc` for its sig. Each sig without
    /// one is recorded for the report; nothing is refused on the Learner's word alone.
    pub fn record_ladder(&mut self, l: &wg_factory::api::Learn) -> &[(String, String)] {
        use wg_factory::api::FixLevel;
        self.ladder = self
            .seen_sigs
            .iter()
            .filter(|sig| self.memory_sigs.contains(sig))
            .filter(|sig| {
                !l.proposals
                    .iter()
                    .any(|p| p.sig.as_ref() == Some(*sig) && p.level != FixLevel::Doc)
            })
            .map(|sig| {
                (
                    sig.clone(),
                    "a rule for this failure was already in memory and it came back; prose did not hold, so it needs a check (lint, test or type) or an architecture change".to_string(),
                )
            })
            .collect();
        &self.ladder
    }

    /// Records the Reading: risk view, CHECKS pin, accepted-risk escalations, contract snapshot.
    pub fn after_read(&mut self, ctx: &RunCtx, r: &Reading) -> Result<(), String> {
        self.reading = Some(r.clone());
        self.risky = r
            .units
            .iter()
            .filter_map(|u| {
                let flagged = u.risky.then(|| {
                    format!(
                        "flagged: {}",
                        u.risk_reason
                            .as_deref()
                            .unwrap_or("the Reading marked it risky")
                    )
                });
                crate::risk::paths(&u.files)
                    .or(flagged)
                    .map(|why| (u.id.clone(), why))
            })
            .collect();
        let mut escalations = r.escalations.clone();
        let task = ctx.ports.hx.task(&r.task_id)?;
        self.required = task["required_checks"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| c.as_str().map(str::to_string))
            .collect();
        if let Some(e) = self.checks_escalation(ctx, r)? {
            escalations.push(e);
        }
        if let Some(e) = super::bench::after_read(ctx, self, r) {
            escalations.push(e);
        }
        if let Some(p) = &r.proof {
            if !self.required.contains(&p.check) {
                escalations.push(esc(
                    "PROOF",
                    format!(
                        "The Reading proves this {} with check {}, which is not one of the task's required_checks, so the kernel cannot run it. Add it to required_checks, or name a required check?",
                        r.playbook.name(),
                        p.check
                    ),
                    "Name the required check that runs the repo's tests",
                ));
            }
        }
        let snap = contract::snapshot(&task);
        for id in contract::unanswered_acceptances(&snap, &self.decided) {
            escalations.push(esc(
                &id,
                format!("The Reading marked {id} accepted_risk. Only you can accept a high or critical risk: accept it, or say how to mitigate it?"),
                "Mitigate it with a criterion and a test",
            ));
        }
        self.contract = Some(snap);
        if self.managed == "absent" {
            self.managed = ctx.ports.hx.managed_hash()?;
        }
        self.read_escalations = escalations;
        Ok(())
    }

    /// CHECKS (design §9.3): every required check is pinned to the owner-approved command.
    fn checks_escalation(
        &mut self,
        ctx: &RunCtx,
        r: &Reading,
    ) -> Result<Option<Escalation>, String> {
        let project = ctx.ports.hx.project_commands()?;
        let mut asks = Vec::new();
        for name in &self.required {
            let reading_cmd = r
                .checks
                .iter()
                .find(|c| &c.name == name)
                .map(|c| &c.command);
            let project_cmd = project.get(name);
            let approved = ctx.cfg.check(&ctx.repo_name, name);
            let pinned = matches!((reading_cmd, project_cmd, approved),
                (Some(rc), Some(pc), Some(a)) if rc == pc && *pc == a.project);
            if pinned {
                self.pins
                    .insert(name.clone(), project_cmd.cloned().unwrap_or_default());
                continue;
            }
            let cmd = project_cmd.or(reading_cmd).cloned().unwrap_or_default();
            let flag = if cmd.starts_with("docker compose") {
                ""
            } else {
                " (not a docker compose command: it would run on the host)"
            };
            asks.push(format!("`{name}` = `{cmd}`{flag}"));
        }
        if self.required.is_empty() {
            asks.push("the task declares no required_checks".into());
        }
        if asks.is_empty() {
            return Ok(None);
        }
        Ok(Some(esc(
            "CHECKS",
            format!(
                "Allow these check commands for {}? {}. On yes: wg config allow-check --repo {} --name <name> --cmd <command> --factory-cmd <command>.",
                ctx.repo_name,
                asks.join("; "),
                ctx.repo_name
            ),
            "Allow them if each is the repo's own check, run in its dev stack",
        )))
    }

    /// Risky by the Reading, the classifier on planned files, or a diff after the fact.
    pub fn is_risky(&self, unit: &str) -> bool {
        self.risky.iter().any(|(id, _)| id == unit)
    }

    /// Why risky work cannot run in the sandbox now; `None` when it can (design §8.1).
    pub fn sandbox_blocker(&self, ctx: &RunCtx) -> Option<String> {
        if let Some(why) = ctx.ports.sandbox.unavailable() {
            return Some(why);
        }
        let Some(sb) = ctx
            .cfg
            .repo(&ctx.repo_name)
            .and_then(|r| r.sandbox.as_ref())
        else {
            return Some("this repo has no [repo.sandbox]".into());
        };
        // The QA check set runs there too once the task is tainted.
        self.required
            .iter()
            .chain(&super::command_check::qa_set(ctx))
            .find(|n| !sb.checks.contains_key(*n))
            .map(|n| format!("[repo.sandbox] has no command for check {n}"))
    }

    /// What the factory may know: which units are risky, the taint, and whether a sandbox is ready.
    /// The sandbox is only asked when something needs it.
    pub fn risk_view(&self, ctx: &RunCtx) -> wg_factory::api::RiskView {
        let needs = !self.risky.is_empty() || self.tainted;
        wg_factory::api::RiskView {
            risky_units: self.risky.clone(),
            tainted: self.tainted,
            sandbox_ready: needs && self.sandbox_blocker(ctx).is_none(),
        }
    }

    /// The Reading's units, in the factory's model (for the scope helpers).
    pub fn units(&self) -> Vec<Unit> {
        self.reading
            .iter()
            .flat_map(|r| r.units.iter())
            .map(|u| Unit {
                id: u.id.clone(),
                goal: u.goal.clone(),
                files: u.files.clone(),
                depends_on: vec![],
                criteria: vec![],
                size: u.size,
                risky: u.risky,
                risk_reason: None,
                tier: wg_factory::api::Tier::Sonnet,
                counts_for_tier: false,
            })
            .collect()
    }

    /// Every escalation the kernel knows, in run.js's order: Reading, Challenge, DIRTY, then its own.
    pub fn all_escalations(&self) -> Vec<Escalation> {
        let Some(r) = &self.reading else {
            return vec![];
        };
        let mut out: Vec<Escalation> = self
            .read_escalations
            .iter()
            .filter(|e| r.escalations.iter().any(|x| x.id == e.id))
            .cloned()
            .collect();
        out.extend(self.challenge_escalations.iter().cloned());
        let overlap = dirty_overlap(&self.units(), &self.user_changes);
        if !overlap.is_empty() && !self.decided.iter().any(|d| d == "DIRTY") {
            out.push(dirty_escalation(&overlap));
        }
        out.extend(self.kernel_only());
        let mut seen = Vec::new();
        out.retain(|e| {
            let fresh = !seen.contains(&e.id);
            seen.push(e.id.clone());
            fresh
        });
        out
    }

    /// CHECKS and contract escalations: the ones the factory learns only from the kernel.
    pub fn kernel_only(&self) -> Vec<Escalation> {
        let reading_ids: Vec<&str> = self
            .reading
            .iter()
            .flat_map(|r| r.escalations.iter().map(|e| e.id.as_str()))
            .collect();
        self.read_escalations
            .iter()
            .filter(|e| !reading_ids.contains(&e.id.as_str()))
            .cloned()
            .collect()
    }

    /// Escalations no owner decision answers. While any is open, no Worker or Fixer runs.
    pub fn open(&self) -> Vec<Escalation> {
        self.all_escalations()
            .into_iter()
            .filter(|e| !self.decided.contains(&e.id))
            .collect()
    }

    /// After every LLM call: approvals, managed Haruspex files and the contract (design §9.4).
    pub fn integrity(&mut self, ctx: &RunCtx, after: &str) -> Result<(), String> {
        let approvals = ctx.ports.hx.approvals()?;
        if let Some(v) = tamper::violation(&self.approvals, &approvals) {
            return Err(format!("incident after {after}: {v}"));
        }
        let managed = ctx.ports.hx.managed_hash()?;
        if self.managed != "absent" && managed != self.managed {
            return Err(format!(
                "incident after {after}: .haruspex/bin, templates or managed changed"
            ));
        }
        let Some(before) = self.contract.clone() else {
            return Ok(());
        };
        let now = contract::snapshot(&ctx.ports.hx.task(&self.task_id())?);
        if let Some(w) = contract::weakened(&before, &now, &self.decided) {
            return Err(format!("incident after {after}: {w}"));
        }
        if after == "challenge" || after == "challenge!retry" {
            self.contract = Some(contract::union(&before, &now));
        }
        Ok(())
    }

    /// The gate check set: required checks minus those the kernel saw fail at baseline, and on a
    /// rerun only those that also failed at the task's first clean baseline.
    pub fn record_baseline(&mut self, results: &[CheckResult]) {
        let floor = self.baseline_floor.clone();
        self.flaky = results
            .iter()
            .filter(|r| r.flaky())
            .map(|r| r.name().to_string())
            .collect();
        self.left_out = results
            .iter()
            .filter(|r| !r.passed())
            .map(|r| r.name().to_string())
            .filter(|n| floor.as_ref().is_none_or(|f| f.contains(n)))
            .collect();
        // The proof check joins the gate only once it held (`record_proof`).
        let proof = self.proof().map(|(p, _)| p.check.clone());
        self.gate = self
            .required
            .iter()
            .filter(|n| !self.left_out.contains(n) && Some(*n) != proof.as_ref())
            .cloned()
            .collect();
        self.baseline_done = true;
    }

    /// No required check passed at the baseline, so nothing could verify the work.
    pub fn nothing_verifies(&self) -> bool {
        self.required.iter().all(|n| self.left_out.contains(n))
    }

    /// The latest results pass for every gate check at `tree`.
    /// A task with a proof is verified only once the proof held, and a perf task only once its
    /// bench, measured at `tree`, beat the base.
    pub fn verified_at(&self, tree: &str) -> bool {
        let proved = self.proof().is_none() || self.proof_held == Some(true);
        let perf = self
            .reading
            .as_ref()
            .is_some_and(|r| r.playbook == wg_factory::api::Playbook::Perf);
        let faster = !perf || self.bench.as_ref().is_some_and(|b| b.held_at(tree));
        proved && faster && !self.gate.is_empty() && self.passed_at(&self.gate, tree)
    }

    /// The latest results pass for every QA check at `tree` (none when the chain has no QA set).
    pub fn qa_verified_at(&self, tree: &str) -> bool {
        self.passed_at(&self.qa, tree)
    }

    /// A QA check that is not a required check has run in this task.
    pub fn qa_started(&self) -> bool {
        self.checks.iter().any(|c| {
            self.qa
                .iter()
                .any(|n| n == c.name() && !self.required.contains(n))
        })
    }

    fn passed_at(&self, names: &[String], tree: &str) -> bool {
        names.iter().all(|n| {
            self.checks
                .iter()
                .rev()
                .find(|c| c.name() == n)
                .is_some_and(|c| c.passed() && c.tree() == tree)
        })
    }

    pub fn baseline_escalation(&self) -> Escalation {
        esc(
            "BASELINE",
            format!(
                "Every required check already fails before any change ({}), so nothing could verify the work. Fix them first, or remove them from required_checks with a note?",
                self.left_out.join(", ")
            ),
            "Fix the failing checks first, then rerun",
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pending_approval_blocker_is_pinned() {
        assert_eq!(
            PENDING_APPROVAL,
            "Human approval for ready_to_build is pending."
        );
    }
}
