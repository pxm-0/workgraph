//! The kernel's ports to the outside: processes, checks, the repo and Haruspex. The engine driver
//! takes them as trait objects, so the flow tests can answer by label with fakes.

use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub use crate::exec::proc::{Proc, RawOutput, RealProc, Spawn};

/// Runs one approved check command.
pub trait CheckExec: Sync {
    /// `(exit code, 40-line tail)`; `Err` only when the runner itself cannot start.
    fn run(&self, label: &str, cmd: &str, timeout: Duration) -> Result<(i64, String), String>;
    /// An evidence check (design §9.6): `run` with `WG_EVIDENCE_DIR` added to the environment,
    /// nothing it started still running once it returns, then `cleanup` with the same
    /// environment. A runner that cannot do all three refuses.
    fn run_evidence(
        &self,
        _label: &str,
        _cmd: &str,
        _cleanup: &str,
        _timeout: Duration,
        _evidence_dir: &Path,
    ) -> Result<EvidenceRun, String> {
        Err("this check runner cannot run an evidence check".into())
    }
}

/// What one evidence check left: the harness's `(exit, tail)` and the cleanup's.
pub struct EvidenceRun {
    pub harness: (i64, String),
    pub cleanup: (i64, String),
}

const CLEANUP_TIMEOUT: Duration = Duration::from_secs(120);

/// What the kernel asks of the repo.
pub trait Repo: Sync {
    fn changed(&self) -> Result<Vec<String>, String>;
    fn tree(&self) -> Result<String, String>;
    /// The unified diff of `files` against HEAD, untracked files included as additions.
    fn diff(&self, files: &[String]) -> Result<String, String>;
    /// The run's base pin (design §9.6): the fork point from `upstream`, or HEAD in place.
    fn base(&self, upstream: Option<&str>) -> Result<String, String>;
    /// The runtime-verification harness's change from `base` to the worktree, binary-exact and
    /// untracked files included (`git::pin_diff`); empty when the task left it alone.
    fn harness_diff(&self, base: &str) -> Result<String, String>;
    /// The feature ids mapped at `base`.
    fn base_features(&self, base: &str) -> Result<Vec<String>, String>;
}

/// What the kernel asks of Haruspex: deterministic reads and the ready-to-build gate.
pub trait Haruspex: Sync {
    /// The blockers of `gate <gate> . --json` (`ready-to-build`, or a stage's `ready-to-release`).
    fn gate(&self, gate: &str) -> Result<Vec<String>, String>;
    fn gate_ready_to_build(&self) -> Result<Vec<String>, String> {
        self.gate("ready-to-build")
    }
    fn task(&self, id: &str) -> Result<Value, String>;
    fn approvals(&self) -> Result<Value, String>;
    fn project_commands(&self) -> Result<BTreeMap<String, String>, String>;
    /// A hash of `.haruspex/{bin,templates,managed}`; "absent" when none exists.
    fn managed_hash(&self) -> Result<String, String>;
}

/// Where risky units and a tainted task's checks run (design §8): the sim, or nowhere.
pub trait Sandbox: Sync {
    /// `None` when risky work may run; otherwise why it parks.
    fn unavailable(&self) -> Option<String>;
    /// Runs `steps` on the worktree's tracked files; `Err` when the sandbox itself failed.
    fn run(
        &self,
        nonce: &str,
        steps: Vec<crate::sandbox::job::Step>,
    ) -> Result<crate::sandbox::job::JobResult, String>;
    /// A job run outside the port (a Worker's `wg sandbox exec`) found the sandbox unusable: risky
    /// work parks from now on. Ports that do not track health ignore it.
    fn mark_broken(&self, _why: &str) {}
}

pub struct Ports<'a> {
    pub proc: &'a dyn Proc,
    pub checks: &'a dyn CheckExec,
    pub repo: &'a dyn Repo,
    pub hx: &'a dyn Haruspex,
    pub sandbox: &'a dyn Sandbox,
}

/// Checks through `sh -c` in the repo root with the scrubbed environment. In a shift, `prefix` is
/// the repo's `factory_compose`, so the approved `factory` string runs in the factory's own compose
/// project (design §7.1, §9.3).
pub struct ShellChecks {
    pub root: PathBuf,
    pub prefix: Option<String>,
}

impl ShellChecks {
    pub fn command(&self, cmd: &str) -> String {
        match &self.prefix {
            Some(p) => format!("{p} {cmd}"),
            None => cmd.to_string(),
        }
    }
}

impl CheckExec for ShellChecks {
    fn run(&self, _label: &str, cmd: &str, timeout: Duration) -> Result<(i64, String), String> {
        if !Path::new("/bin/sh").exists() {
            return Err("/bin/sh is missing, so no check can run".into());
        }
        Ok(crate::exec::run::run_shell_in(
            &self.command(cmd),
            &self.root,
            &crate::exec::env::scrubbed(),
            timeout,
        ))
    }

    fn run_evidence(
        &self,
        _label: &str,
        cmd: &str,
        cleanup: &str,
        timeout: Duration,
        evidence_dir: &Path,
    ) -> Result<EvidenceRun, String> {
        if self.prefix.is_none() {
            return Err("an evidence check runs only through the repo's factory_compose".into());
        }
        let mut env = crate::exec::env::scrubbed();
        env.push((
            "WG_EVIDENCE_DIR".into(),
            evidence_dir.to_string_lossy().into_owned(),
        ));
        let harness =
            crate::exec::run::run_shell_reaped(&self.command(cmd), &self.root, &env, timeout);
        // The cleanup sees the same WG_EVIDENCE_DIR: compose interpolates it into the verify
        // service's mount, so `rm` without it fails before removing anything.
        let cleanup = crate::exec::run::run_shell_reaped(
            &self.command(cleanup),
            &self.root,
            &env,
            CLEANUP_TIMEOUT,
        );
        Ok(EvidenceRun { harness, cleanup })
    }
}

pub struct GitRepo {
    pub root: PathBuf,
}

impl Repo for GitRepo {
    fn changed(&self) -> Result<Vec<String>, String> {
        crate::git::dirty_in(&self.root)
    }

    fn tree(&self) -> Result<String, String> {
        crate::git::tree_fingerprint(&self.root)
    }

    fn diff(&self, files: &[String]) -> Result<String, String> {
        crate::git::diff_with_new(&self.root, files)
    }

    fn base(&self, upstream: Option<&str>) -> Result<String, String> {
        match upstream {
            Some(u) => crate::git::git(&self.root, &["merge-base", u, "HEAD"], &[]),
            None => crate::git::head(&self.root),
        }
    }

    fn harness_diff(&self, base: &str) -> Result<String, String> {
        crate::git::pin_diff(&self.root, base, crate::runtime_verify::HARNESS_DIR)
    }

    fn base_features(&self, base: &str) -> Result<Vec<String>, String> {
        let dir = format!("{}/features/", crate::runtime_verify::HARNESS_DIR);
        let names = crate::git::git(&self.root, &["ls-tree", "--name-only", base, &dir], &[])?;
        Ok(names
            .lines()
            .filter_map(|p| p.strip_prefix(&dir)?.strip_suffix(".md"))
            .filter(|id| *id != "README")
            .map(str::to_string)
            .collect())
    }
}
