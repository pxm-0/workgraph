//! Runs checks by name with the owner-approved `factory` string, never an LLM's, and mints a
//! `CheckResult` token per check at the tree they ran against (design §4.1, §9.3). A tainted task's
//! checks run in the sim sandbox with the `[repo.sandbox].checks` strings instead, and never fall
//! back to the Mac (design §8.1).

use crate::engine::RunCtx;
use crate::sandbox::job::Step;
use crate::tokens::{CheckResult, SandboxRun};
use serde_json::json;
use std::time::Duration;
use wg_factory::api::CheckOutcome;

pub const CHECK_TIMEOUT: Duration = Duration::from_secs(600);

/// The results, the changed files and, in the sandbox, the job's evidence.
pub type Ran = (Vec<CheckResult>, Vec<String>, Option<SandboxRun>);

/// How the kernel treats a check that fails: `reruns` more attempts at the same tree, and the
/// names already known to be flaky in this run (flaky at its baseline).
#[derive(Clone, Debug, Default)]
pub struct Flake {
    pub reruns: u32,
    pub known: Vec<String>,
}

/// The results and the changed files, or why no check could run (the run then stops, or parks
/// when the sandbox is what failed: such errors start with `sandbox unavailable`). No reruns.
pub fn run(ctx: &RunCtx, label: &str, names: &[String], tainted: bool) -> Result<Ran, String> {
    run_with(ctx, label, names, tainted, &Flake::default())
}

/// As `run`, rerunning a failed check up to `flake.reruns` times at the same tree. Attempts that
/// disagree make the check flaky. A flaky check counts as passed only at the baseline (so it stays
/// in the gate) or when it was already flaky there; otherwise it counts as failed, because the
/// change may have brought in the race. A proof check is never rerun (its one result is the
/// proof), and neither is a sandboxed one yet: each sandbox job is one piece of evidence.
pub fn run_with(
    ctx: &RunCtx,
    label: &str,
    names: &[String],
    tainted: bool,
    flake: &Flake,
) -> Result<Ran, String> {
    if tainted {
        return in_sandbox(ctx, label, names);
    }
    let reruns = if label.starts_with("prove:") {
        0
    } else {
        flake.reruns
    };
    let mut commands = Vec::new();
    for n in names {
        let entry = ctx
            .cfg
            .check(&ctx.repo_name, n)
            .ok_or_else(|| format!("check {n} has no approved command for {}", ctx.repo_name))?;
        commands.push((n.clone(), entry.factory.clone()));
    }
    let mut raw = Vec::new();
    for (name, cmd) in &commands {
        let mut tries = vec![ctx.ports.checks.run(label, cmd, CHECK_TIMEOUT)?];
        while tries.last().is_some_and(|t| t.0 != 0) && tries.len() <= reruns as usize {
            tries.push(ctx.ports.checks.run(label, cmd, CHECK_TIMEOUT)?);
        }
        let counts = label == "check:baseline" || flake.known.contains(name);
        let (code, tail) = counted(&tries, counts);
        let attempts = tries.iter().map(|t| t.0).collect::<Vec<_>>();
        raw.push((name.clone(), cmd.clone(), code, tail, attempts));
    }
    let tree = ctx.ports.repo.tree()?;
    let changed = ctx.ports.repo.changed()?;
    let results: Vec<CheckResult> = raw
        .into_iter()
        .map(|(n, c, code, tail, attempts)| {
            CheckResult::new(&n, &c, code, &tail, &tree, label).with_attempts(attempts)
        })
        .collect();
    journal(ctx, label, &tree, &results)?;
    Ok((results, changed, None))
}

/// The exit code and output a check's attempts count as. Agreeing attempts count as the first. A
/// flaky check counts as its pass when `flaky_passes`, else as its first failure, with a note the
/// Fixer and blame both see.
fn counted(tries: &[(i64, String)], flaky_passes: bool) -> (i64, String) {
    let failed = tries.iter().filter(|t| t.0 != 0).count();
    let pass = tries.iter().find(|t| t.0 == 0);
    let fail = tries.iter().find(|t| t.0 != 0);
    let n = tries.len();
    match (pass, fail) {
        (Some(p), Some(_)) if flaky_passes => (
            0,
            format!(
                "flaky: failed {failed} of {n} attempts at this tree; counted as passed because it was already flaky at the baseline\n{}",
                p.1
            ),
        ),
        (Some(_), Some(f)) => (
            f.0,
            format!(
                "intermittent: failed {failed} of {n} attempts at this tree and was not flaky at the baseline, so the change may have brought in a race or an order dependency\n{}",
                f.1
            ),
        ),
        _ => tries[0].clone(),
    }
}

fn journal(ctx: &RunCtx, label: &str, tree: &str, results: &[CheckResult]) -> Result<(), String> {
    ctx.journal.append(
        "checks_run",
        json!({ "label": label, "tree": tree,
                "target": results.first().map_or("host", |r| r.target().name()),
                "results": results.iter().map(|r| json!({ "name": r.name(), "exit": r.exit_code(), "attempts": r.attempts() })).collect::<Vec<_>>() }),
    )?;
    Ok(())
}

/// One job with a step per check; the tree is taken before the work is bundled, so the tokens name
/// exactly what the sandbox ran.
fn in_sandbox(ctx: &RunCtx, label: &str, names: &[String]) -> Result<Ran, String> {
    let sb = ctx
        .cfg
        .repo(&ctx.repo_name)
        .and_then(|r| r.sandbox.as_ref())
        .ok_or("sandbox unavailable: this repo has no [repo.sandbox]")?;
    let mut steps = Vec::new();
    for n in names {
        let cmd = sb.checks.get(n).ok_or_else(|| {
            format!("sandbox unavailable: [repo.sandbox] has no command for check {n}")
        })?;
        steps.push(Step {
            name: n.clone(),
            cmd: cmd.clone(),
            timeout_secs: CHECK_TIMEOUT.as_secs() as u32,
        });
    }
    let tree = ctx.ports.repo.tree()?;
    let changed = ctx.ports.repo.changed()?;
    let r = ctx
        .ports
        .sandbox
        .run(&format!("{}:{label}", ctx.run_id), steps)?;
    let results: Vec<CheckResult> = r
        .steps
        .iter()
        .map(|s| {
            let cmd = sb.checks.get(&s.name).cloned().unwrap_or_default();
            CheckResult::in_sandbox(&s.name, &cmd, s.exit, &s.tail, &tree, label)
        })
        .collect();
    let evidence = SandboxRun::new(&r, label, &tree, &sb.image);
    ctx.journal.append(
        "sandbox_run",
        json!({ "label": label, "job": r.job, "nonce": r.nonce, "tree": tree,
                "steps": r.steps.iter().map(|s| json!({ "name": s.name, "exit": s.exit, "timed_out": s.timed_out, "oom": s.oom })).collect::<Vec<_>>(),
                "cleanup": r.cleanup }),
    )?;
    journal(ctx, label, &tree, &results)?;
    Ok((results, changed, Some(evidence)))
}

/// The factory's plain-data copy; it gains nothing by inventing one.
pub fn outcomes(results: &[CheckResult]) -> Vec<CheckOutcome> {
    results
        .iter()
        .map(|r| CheckOutcome {
            name: r.name().into(),
            cmd: r.command().into(),
            exit_code: r.exit_code(),
            output_tail: r.output_tail().into(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::counted;

    fn t(code: i64, out: &str) -> (i64, String) {
        (code, out.to_string())
    }

    #[test]
    fn agreeing_attempts_count_as_the_first() {
        assert_eq!(counted(&[t(0, "ok")], false), t(0, "ok"));
        assert_eq!(counted(&[t(1, "a"), t(2, "b")], true), t(1, "a"));
    }

    #[test]
    fn a_flaky_check_passes_only_when_allowed_and_always_says_so() {
        let tries = [t(1, "FAIL x"), t(0, "ok")];
        let (code, out) = counted(&tries, true);
        assert_eq!(code, 0);
        assert!(out.starts_with("flaky: failed 1 of 2 attempts"), "{out}");
        assert!(out.ends_with("ok"));
        let (code, out) = counted(&tries, false);
        assert_eq!(code, 1);
        assert!(
            out.starts_with("intermittent: failed 1 of 2 attempts"),
            "{out}"
        );
        assert!(out.ends_with("FAIL x"));
    }
}
