//! Every factory string that reaches an effect is validated here, and the kernel owns the
//! ordering: no Worker or Fixer before the baseline or while an escalation is open, no Reviewer
//! below opus, no Worker or Fixer for a unit the kernel holds risky (design §4.1, §4.2).

use super::kernel::Kernel;
use super::RunCtx;
use crate::claude::policy::{policy, Ctx as PolicyCtx};
use crate::claude::runner::Request;
use crate::guard::hook::SandboxGrant;
use crate::tokens::CheckResult;
use crate::untrusted::Ctx as ParseCtx;
use wg_factory::api::{LlmCall, Role, Tier};

/// Why a command was refused, and whether the run must end `needs_decision` because of it.
#[derive(Debug, PartialEq)]
pub struct Refusal {
    pub why: String,
    pub needs_decision: bool,
}

fn refuse(why: impl Into<String>) -> Refusal {
    Refusal {
        why: why.into(),
        needs_decision: false,
    }
}

fn stage(role: Role) -> &'static str {
    match role {
        Role::Reader => "read",
        Role::Challenger => "challenge",
        Role::Worker => "work",
        Role::Fixer => "fix",
        Role::Reviewer => "review",
        Role::Learner => "learn",
        Role::QaExplorer => "qa",
        Role::ReleaseWriter => "release",
    }
}

/// The repo's `qa` check set (`[[repo]].qa_checks`).
pub fn qa_set(ctx: &RunCtx) -> Vec<String> {
    ctx.cfg
        .repo(&ctx.repo_name)
        .map(|r| r.qa_checks.clone())
        .unwrap_or_default()
}

/// The approved `(project, factory)` check strings a call may run on the Mac: the gate's, plus
/// the QA set's for a QA explorer.
pub fn approved(ctx: &RunCtx, k: &Kernel, with_qa: bool) -> Vec<(String, String)> {
    let qa = if with_qa { qa_set(ctx) } else { vec![] };
    k.required
        .iter()
        .chain(qa.iter())
        .filter_map(|n| ctx.cfg.check(&ctx.repo_name, n))
        .map(|e| (e.project.clone(), e.factory.clone()))
        .collect()
}

/// The repo's owner-approved checks for the Reader, so it names them instead of proposing commands
/// that stop the run at CHECKS (design §9.3). Nothing approved renders as nothing.
fn approved_checks(cfg: &crate::config::Config, repo: &str) -> String {
    let names: std::collections::BTreeSet<&str> = cfg
        .checks
        .iter()
        .filter(|c| c.repo == repo)
        .map(|c| c.name.as_str())
        .collect();
    let lines: Vec<String> = names
        .into_iter()
        .filter_map(|n| cfg.check(repo, n))
        .map(|c| {
            let kind = c.kind.as_ref().map_or(String::new(), |k| format!(" ({k})"));
            format!("- {}{kind}: {}", c.name, c.project)
        })
        .collect();
    if lines.is_empty() {
        return String::new();
    }
    format!(
        "\nThe owner approved these check commands for this repo (name: command). In step 6 use these names and exact commands wherever they prove the work; any other name or command stops the run until the owner approves it:\n{}\n",
        lines.join("\n")
    )
}

/// The kernel's latest result per check at `tree`, for the Reviewer. On the Mac its shell has another
/// PATH and environment than the kernel's checks, so its own rerun can fail where theirs passed; a
/// tainted task runs both in the sandbox, so there a missing module may be the change's fault.
fn check_results(checks: &[CheckResult], tree: &str, tainted: bool) -> String {
    let latest: std::collections::BTreeMap<&str, &CheckResult> =
        checks.iter().map(|c| (c.name(), c)).collect();
    let lines: Vec<String> = latest
        .values()
        .filter(|c| c.tree() == tree)
        .map(|c| format!("- check:{} exit {}", c.name(), c.exit_code()))
        .collect();
    if lines.is_empty() {
        return String::new();
    }
    let shell = if tainted {
        ""
    } else {
        " Your shell has a different PATH and environment from the kernel's, so a command that fails there only because a program, module or host is missing from your shell says nothing about the change: it is not a finding or a failed criterion."
    };
    format!(
        "\nThe kernel already ran these checks on exactly the tree you are reviewing:\n{}\nThese results are the evidence for `check:<name>`: do not run a check again as it stands. Run a check command only with added arguments, to show one specific problem.{}\n",
        lines.join("\n"),
        shell
    )
}

/// Turns a factory call into the kernel's request, or refuses it.
pub fn llm(ctx: &RunCtx, k: &Kernel, c: &LlmCall, max_units: usize) -> Result<Request, Refusal> {
    crate::ids::label(&c.label).map_err(refuse)?;
    let template = ctx.assets.prompt(&c.template).ok_or_else(|| {
        refuse(format!(
            "unknown template {:?}",
            crate::ids::truncate(&c.template, 32)
        ))
    })?;
    let editing = matches!(c.role, Role::Worker | Role::Fixer);
    let mut unit_files: Vec<String> = Vec::new();
    let mut grant: Option<SandboxGrant> = None;
    if editing {
        let open = k.open();
        if !open.is_empty() {
            let ids: Vec<&str> = open.iter().map(|e| e.id.as_str()).collect();
            return Err(Refusal {
                why: format!("escalations without a decision: {}", ids.join(", ")),
                needs_decision: true,
            });
        }
        if !k.baseline_done {
            return Err(refuse("no edit may precede the kernel's baseline checks"));
        }
        let unit = c
            .unit
            .as_deref()
            .ok_or_else(|| refuse("a Worker or Fixer call names no unit"))?;
        unit_files = k
            .unit_files(unit)
            .ok_or_else(|| refuse(format!("unit {unit:?} is not in the kernel's Reading")))?;
        let reading_risky = k
            .reading
            .as_ref()
            .and_then(|r| r.units.iter().find(|u| u.id == unit))
            .is_some_and(|u| u.risky);
        if reading_risky || k.is_risky(unit) || k.tainted {
            if let Some(why) = k.sandbox_blocker(ctx) {
                return Err(refuse(format!(
                    "unit {unit} is risky (or the task is tainted) and runs only in the sandbox, which is unavailable: {why}"
                )));
            }
            grant = Some(SandboxGrant {
                repo: ctx.repo_name.clone(),
                run: ctx.run_id.clone(),
                unit: Some(unit.to_string()),
                task: None,
                files: unit_files.clone(),
            });
        }
    }
    if matches!(c.role, Role::Reviewer | Role::QaExplorer) && k.tainted {
        if let Some(why) = k.sandbox_blocker(ctx) {
            return Err(refuse(format!(
                "the task is tainted and its review commands run only in the sandbox, which is unavailable: {why}"
            )));
        }
        grant = Some(SandboxGrant {
            repo: ctx.repo_name.clone(),
            run: ctx.run_id.clone(),
            unit: None,
            task: Some(k.task_id()),
            files: vec![],
        });
    }
    if c.role == Role::Reviewer && c.tier != Tier::Opus {
        return Err(refuse("a Reviewer call must be opus"));
    }
    let task_id = k.task_id();
    let hx = format!("python3 {}", ctx.haruspex_cli);
    let cards = crate::methods::cards(ctx.assets.methods()).map_err(refuse)?;
    let playbook = k.reading.as_ref().map(|r| r.playbook.name());
    let mut methods =
        crate::methods::block(c.role, playbook, &ctx.cfg.methods, &cards).map_err(refuse)?;
    if c.role == Role::Reviewer && !ctx.cfg.specialists.is_empty() {
        methods.push_str(&specialists(ctx, &c.label, playbook, &cards).map_err(refuse)?);
    }
    let sees_wiki = matches!(c.role, Role::Reader | Role::Challenger | Role::Learner);
    let knowledge = if sees_wiki {
        crate::render::fence(
            "Repo knowledge (data, written by past runs' learners and checked against today's tree; it can be wrong, and the code wins):",
            &k.knowledge,
        )
    } else {
        String::new()
    };
    let wiki_task = match ctx.assets.prompt("wiki-schema") {
        Some(t) if c.role == Role::Learner && ctx.cfg.wiki.knowledge => format!(
            "{t}\nFolders turned on: {}. This run's source is run:{}.",
            ctx.cfg.wiki.on().join(", "),
            ctx.run_id
        ),
        _ => String::new(),
    };
    let approved_checks = match c.role {
        Role::Reader => approved_checks(ctx.cfg, &ctx.repo_name),
        _ => String::new(),
    };
    let check_results = match c.role {
        Role::Reviewer => check_results(
            &k.checks,
            &ctx.ports.repo.tree().map_err(refuse)?,
            k.tainted,
        ),
        _ => String::new(),
    };
    let prompt = crate::render::render(
        template,
        &c.vars,
        &[
            ("hx", hx),
            ("methods", methods),
            ("knowledge", knowledge),
            ("wiki_task", wiki_task),
            ("approved_checks", approved_checks),
            ("check_results", check_results),
        ],
    )
    .map_err(refuse)?;
    let approved: Vec<String> = approved(ctx, k, c.role == Role::QaExplorer)
        .into_iter()
        .flat_map(|(project, factory)| [project, factory])
        .collect();
    let secret_roots = [".workgraph", ".ssh", ".config"]
        .iter()
        .map(|d| ctx.dirs.home.join(d).to_string_lossy().into_owned())
        .collect();
    let known_task = if task_id.is_empty() {
        k.resume_task.as_deref()
    } else {
        Some(task_id.as_str())
    };
    let p = policy(
        c.role,
        &unit_files,
        &PolicyCtx {
            worktree: &ctx.repo,
            run_tmp: &ctx.run_tmp,
            haruspex_cli: &ctx.haruspex_cli,
            task_id: known_task,
            initializing: k.initializing,
            approved: &approved,
            secret_roots,
            sandbox: grant.map(|g| (ctx.wg_exe.to_string_lossy().into_owned(), g)),
            edits_task: c.role == Role::ReleaseWriter
                && c.schema == wg_factory::api::SchemaId::ReleasePlan,
        },
    );
    let mut p = p;
    let drifted = crate::packs::drift(
        &ctx.cfg.skill_packs,
        &crate::packs::installed(&ctx.dirs.home),
    );
    let removed = crate::packs::filter(
        &mut p.allowed,
        &mut p.manifest.skills,
        &ctx.cfg.skill_packs,
        &drifted,
    );
    if !drifted.is_empty() {
        ctx.journal
            .append(
                "skill_pack_drift",
                serde_json::json!({ "label": c.label, "drift": drifted, "skills_removed": removed }),
            )
            .map_err(refuse)?;
    }
    let (turns, secs) = (
        c.max_turns.clamp(1, crate::config::MAX_TURNS),
        c.timeout_secs.max(1),
    );
    Ok(Request {
        label: c.label.clone(),
        role: c.role,
        stage: stage(c.role),
        tier: c.tier,
        effort: c.effort,
        prompt,
        schema: c.schema,
        max_turns: turns,
        timeout_secs: secs.min(1800),
        policy: p,
        parse: ParseCtx {
            max_units,
            start_branch: k.start_branch.clone(),
            known_criteria: k.known_criteria(),
            fixed_sigs: k.seen_sigs.clone(),
        },
        task: task_id,
    })
}

/// The specialist cards for this review, chosen from the change's files (design v2 §5).
fn specialists(
    ctx: &RunCtx,
    label: &str,
    playbook: Option<&str>,
    cards: &std::collections::BTreeMap<String, crate::methods::Card>,
) -> Result<String, String> {
    let files = ctx.ports.repo.changed()?;
    let lines = crate::specialists::diff_lines(&ctx.ports.repo.diff(&files)?);
    let picked = crate::specialists::pick(&ctx.cfg.specialists, &files, lines, playbook);
    ctx.journal.append(
        "specialists",
        serde_json::json!({ "label": label, "picked": picked, "diff_lines": lines }),
    )?;
    Ok(crate::specialists::block(&picked, cards))
}

/// Check names must be known; the kernel then runs its own set, whatever the factory listed: the
/// gate, plus the `qa` checks the factory named, plus the chain's whole QA set once it has run (a
/// fix after `regression` passed is checked against it again, design §6.3).
pub fn checks(
    k: &Kernel,
    label: &str,
    names: &[String],
    qa: &[String],
) -> Result<Vec<String>, Refusal> {
    crate::ids::label(label).map_err(refuse)?;
    if let Some(n) = names
        .iter()
        .find(|n| !k.required.contains(n) && !qa.contains(n))
    {
        return Err(refuse(format!(
            "unknown check {:?}",
            crate::ids::truncate(n, 32)
        )));
    }
    if label == "check:baseline" {
        return Ok(k.required.clone());
    }
    if !k.baseline_done {
        return Err(refuse("the baseline must run first"));
    }
    if label.starts_with("prove:") {
        return prove(k);
    }
    let started = if k.qa_started() { &k.qa[..] } else { &[] };
    let mut out = k.gate.clone();
    for n in names.iter().chain(started) {
        if qa.contains(n) && !out.contains(n) {
            out.push(n.clone());
        }
    }
    Ok(out)
}

/// The proof check's one run (design v2 §4.1): only after the baseline, before it has run, and
/// while no unit but the proof unit has been built, so it sees the proof test against unfixed code.
fn prove(k: &Kernel) -> Result<Vec<String>, Refusal> {
    let Some((p, _)) = k.proof() else {
        return Err(refuse("a prove check needs a Reading with a proof"));
    };
    if k.proof_held.is_some() {
        return Err(refuse("the proof has already run"));
    }
    if let Some(u) = k.worked.iter().find(|u| **u != p.unit) {
        return Err(refuse(format!(
            "unit {u} was built before the proof ran, so the proof would not see unfixed code"
        )));
    }
    if !k.worked.contains(&p.unit) {
        return Err(refuse(format!(
            "the proof unit {} has not been built",
            p.unit
        )));
    }
    Ok(vec![p.check.clone()])
}

/// A `Gate` command: a known gate, evaluated `--json` only.
pub fn gate(label: &str, gate: &str) -> Result<(), Refusal> {
    crate::ids::label(label).map_err(refuse)?;
    if !crate::pipelines::GATES.contains(&gate) {
        return Err(refuse(format!(
            "unknown gate {:?}",
            crate::ids::truncate(gate, 32)
        )));
    }
    Ok(())
}

/// A `Sandbox` command: a known step set, configured for this repo; its commands, in order.
pub fn sandbox_steps(ctx: &RunCtx, label: &str, steps_from: &str) -> Result<Vec<String>, Refusal> {
    crate::ids::label(label).map_err(refuse)?;
    if !crate::pipelines::STEP_SETS.contains(&steps_from) {
        return Err(refuse(format!(
            "unknown step set {:?}",
            crate::ids::truncate(steps_from, 32)
        )));
    }
    let steps = ctx
        .cfg
        .repo(&ctx.repo_name)
        .and_then(|r| r.sandbox.as_ref())
        .map(|s| s.release_rehearsal.clone())
        .unwrap_or_default();
    if steps.is_empty() {
        return Err(refuse(format!(
            "[repo.sandbox].{steps_from} has no steps for {}",
            ctx.repo_name
        )));
    }
    Ok(steps)
}

#[cfg(test)]
mod tests {
    use super::*;
    use wg_factory::api::{Playbook, Proof, Reading, Severity};

    fn kernel(worked: &[&str]) -> Kernel {
        Kernel {
            reading: Some(Reading {
                branch: "work/x".into(),
                playbook: Playbook::Bugfix,
                proof: Some(Box::new(Proof {
                    unit: "r".into(),
                    check: "test".into(),
                })),
                note: None,
                task_id: "T-001".into(),
                initialized: false,
                risk: Severity::Low,
                checks: vec![],
                criteria: vec![],
                units: vec![],
                escalations: vec![],
            }),
            required: vec!["test".into(), "lint".into()],
            baseline_done: true,
            gate: vec!["lint".into()],
            worked: worked.iter().map(|w| w.to_string()).collect(),
            ..Kernel::default()
        }
    }

    #[test]
    fn the_proof_runs_once_with_only_the_proof_unit_built() {
        assert_eq!(
            checks(&kernel(&["r"]), "prove:L1", &[], &[]),
            Ok(vec!["test".into()])
        );
        let refused = |k: &Kernel| checks(k, "prove:L1", &[], &[]).unwrap_err().why;
        assert!(refused(&kernel(&[])).contains("has not been built"));
        assert!(refused(&kernel(&["r", "f"])).contains("unit f was built before the proof"));
        let mut ran = kernel(&["r"]);
        ran.proof_held = Some(false);
        assert!(refused(&ran).contains("already run"));
        let mut early = kernel(&["r"]);
        early.baseline_done = false;
        assert!(refused(&early).contains("baseline must run first"));
        let mut none = kernel(&["r"]);
        none.reading.as_mut().unwrap().proof = None;
        assert!(refused(&none).contains("needs a Reading with a proof"));
    }

    #[test]
    fn the_reviewer_sees_the_latest_result_per_check_at_its_tree_only() {
        let r = |name: &str, exit, tree: &str| CheckResult::new(name, "c", exit, "", tree, "l");
        let got = check_results(
            &[r("lint", 0, "t1"), r("test", 0, "t2"), r("test", 1, "t2")],
            "t2",
            false,
        );
        assert!(got.contains("- check:test exit 1\n"), "{got}");
        assert!(!got.contains("exit 0"), "superseded or stale: {got}");
        assert!(got.contains("Your shell has a different PATH"));
        assert!(!check_results(&[r("test", 0, "t2")], "t2", true).contains("Your shell"));
        assert_eq!(check_results(&[r("test", 0, "t1")], "t2", false), "");
    }

    #[test]
    fn the_reader_sees_this_repos_latest_approved_commands() {
        let entry = |repo: &str, name: &str, cmd: &str| crate::config::CheckEntry {
            repo: repo.into(),
            name: name.into(),
            project: cmd.into(),
            factory: "factory-only".into(),
            kind: None,
        };
        let mut cfg = crate::config::parse("").unwrap();
        cfg.checks = vec![
            entry("o/r", "test", "old"),
            entry("o/r", "test", "npm test"),
            entry("o/other", "lint", "npm run lint"),
        ];
        let got = approved_checks(&cfg, "o/r");
        assert!(got.contains("- test: npm test\n"), "{got}");
        for hidden in ["old", "lint", "factory-only"] {
            assert!(!got.contains(hidden), "{hidden}: {got}");
        }
        assert_eq!(approved_checks(&cfg, "o/none"), "");
    }

    #[test]
    fn a_task_with_a_proof_is_verified_only_once_it_held() {
        use crate::tokens::CheckResult;
        let mut k = kernel(&["r"]);
        k.checks = vec![
            CheckResult::new("lint", "npm run lint", 0, "ok", "t1", "check:L2"),
            CheckResult::new("test", "npm test", 0, "ok", "t1", "check:L2"),
        ];
        assert!(!k.verified_at("t1"));
        let repro = CheckResult::new("test", "npm test", 1, "FAIL", "t0", "prove:L1");
        assert_eq!(k.record_proof(&[repro]), Some(true));
        assert_eq!(k.gate, ["lint", "test"]);
        assert!(k.verified_at("t1"));
        let mut stale = kernel(&["r"]);
        stale.left_out = vec!["test".into()];
        let repro = CheckResult::new("test", "npm test", 1, "FAIL", "t0", "prove:L1");
        assert_eq!(stale.record_proof(&[repro]), Some(false));
        assert_eq!(stale.gate, ["lint"]);
    }
}
