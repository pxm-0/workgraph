//! The perf playbook's gate (design v2 §4): an owner-approved `kind = "bench"` check prints a
//! number; the kernel runs it `[perf].runs` times at the base tree, after the baseline, and again
//! at the final tree, and the task is verified only when the final median beats the base median
//! by `[perf].min_gain`. A bench that fails or prints no number is recorded, never guessed at.

use super::kernel::Kernel;
use super::RunCtx;
use serde::{Deserialize, Serialize};
use serde_json::json;
use wg_factory::api::{Escalation, Playbook, Reading, Severity};

/// What the kernel measured, kept for the report, the PR body and `wg finalize`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Bench {
    pub check: String,
    pub runs: u32,
    pub better: String,
    pub min_gain: f64,
    pub base: Option<f64>,
    /// The final tree and its median.
    pub last: Option<(String, f64)>,
    /// Why a measurement has no number.
    pub error: Option<String>,
}

impl Bench {
    /// The fraction the final median improved on the base one, in the `better` direction.
    pub fn gain(&self) -> Option<f64> {
        let (base, (_, last)) = (self.base?, self.last.as_ref()?);
        if base <= 0.0 {
            return None;
        }
        Some(if self.better == "higher" {
            (last - base) / base
        } else {
            (base - last) / base
        })
    }

    /// Measured at `tree` and better than the base by at least `min_gain`.
    pub fn held_at(&self, tree: &str) -> bool {
        self.last.as_ref().is_some_and(|(t, _)| t == tree)
            && self.gain().is_some_and(|g| g >= self.min_gain)
    }
}

/// The repo's bench check: its last `kind = "bench"` entry.
pub fn check_name(ctx: &RunCtx) -> Option<String> {
    ctx.cfg
        .checks
        .iter()
        .rev()
        .find(|c| c.repo == ctx.repo_name && c.kind.as_deref() == Some("bench"))
        .map(|c| c.name.clone())
}

/// A perf Reading needs a bench to prove anything; without one the owner is asked for it.
pub fn after_read(ctx: &RunCtx, k: &mut Kernel, r: &Reading) -> Option<Escalation> {
    if r.playbook != Playbook::Perf {
        return None;
    }
    let Some(check) = check_name(ctx) else {
        return Some(Escalation {
            id: "BENCH".into(),
            severity: Severity::High,
            question: format!(
                "This is a perf task, and {} has no bench check, so nothing can show it got faster. Approve one that prints a number: wg config allow-check --repo {} --name <name> --cmd <command> --factory-cmd <command> --kind bench?",
                ctx.repo_name, ctx.repo_name
            ),
            recommendation: "Approve the repo's own benchmark command as a bench check".into(),
            options: vec![],
        });
    };
    let p = &ctx.cfg.perf;
    k.bench = Some(Bench {
        check,
        runs: p.runs,
        better: p.better.clone(),
        min_gain: p.min_gain,
        ..Bench::default()
    });
    None
}

/// The last number a bench printed: the last token that parses once a unit suffix is cut.
pub fn number(tail: &str) -> Option<f64> {
    tail.split_whitespace().rev().find_map(|t| {
        let t = t.trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%' || c == '/');
        t.parse::<f64>().ok().filter(|n| n.is_finite())
    })
}

fn median(mut xs: Vec<f64>) -> f64 {
    xs.sort_by(f64::total_cmp);
    let n = xs.len();
    if n % 2 == 1 {
        xs[n / 2]
    } else {
        (xs[n / 2 - 1] + xs[n / 2]) / 2.0
    }
}

/// `runs` bench runs through the kernel's own check runner; the median, or why there is none.
fn measure(
    ctx: &RunCtx,
    k: &Kernel,
    b: &Bench,
    label: &str,
) -> Result<Result<f64, String>, String> {
    let names = vec![b.check.clone(); b.runs as usize];
    let (results, _, _) = match crate::checks::run(ctx, label, &names, k.tainted) {
        Ok(r) => r,
        Err(why) => return Ok(Err(format!("the bench could not run: {why}"))),
    };
    let mut values = Vec::new();
    for r in &results {
        if !r.passed() {
            return Ok(Err(format!("{} exited {}", b.check, r.exit_code())));
        }
        match number(r.output_tail()) {
            Some(n) => values.push(n),
            None => return Ok(Err(format!("{} printed no number", b.check))),
        }
    }
    let m = median(values.clone());
    ctx.journal.append(
        "bench",
        json!({ "label": label, "check": b.check, "values": values, "median": m }),
    )?;
    Ok(Ok(m))
}

/// After the baseline: the base median.
pub fn base(ctx: &RunCtx, k: &mut Kernel) -> Result<(), String> {
    let Some(b) = k.bench.clone() else {
        return Ok(());
    };
    let m = measure(ctx, k, &b, "bench:base")?;
    let b = k.bench.as_mut().expect("cloned above");
    match m {
        Ok(m) => b.base = Some(m),
        Err(why) => b.error = Some(why),
    }
    Ok(())
}

/// Before publish and at the end: the final median at today's tree, measured once per tree.
pub fn at_final(ctx: &RunCtx, k: &mut Kernel) -> Result<(), String> {
    let Some(b) = k.bench.clone() else {
        return Ok(());
    };
    let tree = ctx.ports.repo.tree()?;
    if b.base.is_none() || b.last.as_ref().is_some_and(|(t, _)| *t == tree) {
        return Ok(());
    }
    let m = measure(ctx, k, &b, "bench:final")?;
    let b = k.bench.as_mut().expect("cloned above");
    match m {
        Ok(m) => b.last = Some((tree, m)),
        Err(why) => b.error = Some(why),
    }
    ctx.journal.append(
        "bench_verdict",
        json!({ "gain": b.gain(), "min_gain": b.min_gain, "held": b.last.as_ref().is_some_and(|(t, _)| b.held_at(t)) }),
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bench_number_is_the_last_one_printed_with_its_unit_cut() {
        assert_eq!(number("warmup 3\nmean: 12.5ms\n"), Some(12.5));
        assert_eq!(number("throughput 830 ops/s"), Some(830.0));
        assert_eq!(number("done"), None);
        assert_eq!(number("NaN"), None);
        assert_eq!(median(vec![3.0, 1.0, 2.0]), 2.0);
        assert_eq!(median(vec![4.0, 1.0, 3.0, 2.0]), 2.5);
    }

    #[test]
    fn the_gain_counts_in_the_better_direction_and_only_at_the_tree_measured() {
        let mut b = Bench {
            check: "bench".into(),
            runs: 3,
            better: "lower".into(),
            min_gain: 0.1,
            base: Some(100.0),
            last: Some(("t1".into(), 85.0)),
            error: None,
        };
        assert!((b.gain().unwrap() - 0.15).abs() < 1e-9);
        assert!(b.held_at("t1"));
        assert!(!b.held_at("t2"), "a later edit needs a new measurement");
        b.last = Some(("t1".into(), 95.0));
        assert!(!b.held_at("t1"), "5% is under the 10% asked for");
        b.better = "higher".into();
        b.last = Some(("t1".into(), 120.0));
        assert!(b.held_at("t1"));
        b.base = Some(0.0);
        assert_eq!(b.gain(), None);
    }
}
