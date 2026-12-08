//! Kernel capability tokens (design §4.1): private fields, no `Deserialize`, constructors visible
//! only inside the kernel crate. A factory or an LLM that invents a check result gains nothing:
//! finalize looks only at these.
//!
//! None can be built outside the kernel:
//!
//! ```compile_fail
//! let _ = wg::tokens::CheckResult { name: String::new(), command: String::new(), exit_code: 0,
//!     output_tail: String::new(), tree: String::new(), nonce: String::new() };
//! ```
//!
//! ```compile_fail
//! let _ = wg::tokens::ReviewPass { task: String::new(), tree: String::new(), label: String::new() };
//! ```
//!
//! ```compile_fail
//! let _ = wg::tokens::HumanApproval { task: String::new(), head: String::new(), by: String::new() };
//! ```
//!
//! And none can be deserialized:
//!
//! ```compile_fail
//! let _: wg::tokens::CheckResult = serde_json::from_str("{}").unwrap();
//! ```
//!
//! ```compile_fail
//! let _: wg::tokens::ReviewPass = serde_json::from_str("{}").unwrap();
//! ```
//!
//! ```compile_fail
//! let _ = wg::tokens::SandboxRun { job: String::new(), nonce: String::new(), label: String::new(),
//!     tree: String::new(), image: String::new(), steps: vec![], clean: true };
//! ```
//!
//! ```compile_fail
//! let _: wg::tokens::SandboxRun = serde_json::from_str("{}").unwrap();
//! ```
//!
//! ```compile_fail
//! let _ = wg::tokens::SelfMergeDecision { pr: 1, head: String::new(), base: String::new(),
//!     ledger_entry: 1 };
//! ```
//!
//! ```compile_fail
//! let _: wg::tokens::SelfMergeDecision = serde_json::from_str("{}").unwrap();
//! ```
//!
//! ```compile_fail
//! let _: wg::tokens::RuntimeEvidence = serde_json::from_str("{}").unwrap();
//! ```

/// What the kernel validated from one evidence check's run (design §9.6): the tree and base it ran
/// against, the harness exit, each mapped feature's result and artifact hashes, the features left
/// out at baseline, ids the task removed from the map, and the sha256 of the task's harness diff.
#[derive(Clone, Debug, PartialEq)]
pub struct RuntimeEvidence(RuntimeBody);

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct RuntimeBody {
    check: String,
    label: String,
    tree: String,
    base: String,
    harness_exit: i64,
    passed: bool,
    features: Vec<RuntimeFeature>,
    left_out: Vec<String>,
    removed: Vec<String>,
    harness_change: Option<String>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct RuntimeFeature {
    id: String,
    passed: bool,
    artifacts: Vec<(String, String)>,
}

/// Where an evidence run stands against the base pin (design §9.6).
pub struct RuntimePin<'a> {
    pub base: &'a str,
    pub left_out: Vec<String>,
    pub removed: Vec<String>,
    pub harness_change: Option<String>,
}

impl RuntimeEvidence {
    pub(crate) fn new(
        check: &str,
        label: &str,
        ev: &crate::runtime_verify::Evidence,
        pin: RuntimePin,
    ) -> RuntimeEvidence {
        let passed = ev
            .features
            .iter()
            .all(|f| f.passed || pin.left_out.contains(&f.id));
        RuntimeEvidence(RuntimeBody {
            check: check.into(),
            label: label.into(),
            tree: ev.tree.clone(),
            base: pin.base.into(),
            harness_exit: ev.harness_exit,
            passed,
            features: ev
                .features
                .iter()
                .map(|f| RuntimeFeature {
                    id: f.id.clone(),
                    passed: f.passed,
                    artifacts: f
                        .artifacts
                        .iter()
                        .map(|a| (a.path.clone(), a.sha256.clone()))
                        .collect(),
                })
                .collect(),
            left_out: pin.left_out,
            removed: pin.removed,
            harness_change: pin.harness_change,
        })
    }

    pub(crate) fn to_json(&self) -> serde_json::Value {
        serde_json::to_value(&self.0).expect("serializes")
    }

    pub(crate) fn restore(v: &serde_json::Value) -> Result<RuntimeEvidence, String> {
        serde_json::from_value(v.clone())
            .map(RuntimeEvidence)
            .map_err(|e| format!("bad runtime evidence token: {e}"))
    }

    pub fn check(&self) -> &str {
        &self.0.check
    }
    pub fn label(&self) -> &str {
        &self.0.label
    }
    pub fn tree(&self) -> &str {
        &self.0.tree
    }
    pub fn base(&self) -> &str {
        &self.0.base
    }
    /// Every mapped feature passed, except those left out at baseline.
    pub fn passed(&self) -> bool {
        self.0.passed
    }
    pub fn harness_change(&self) -> Option<&str> {
        self.0.harness_change.as_deref()
    }
    pub fn removed(&self) -> &[String] {
        &self.0.removed
    }
    pub fn left_out(&self) -> &[String] {
        &self.0.left_out
    }
    /// `(id, passed)` per mapped feature.
    pub fn features(&self) -> Vec<(&str, bool)> {
        self.0
            .features
            .iter()
            .map(|f| (f.id.as_str(), f.passed))
            .collect()
    }
    /// `(path, sha256)` of every artifact the kernel validated, all features together.
    pub fn artifacts(&self) -> Vec<(&str, &str)> {
        self.0
            .features
            .iter()
            .flat_map(|f| &f.artifacts)
            .map(|(p, h)| (p.as_str(), h.as_str()))
            .collect()
    }
}

/// Where a check ran: the repo's dev stack on the Mac, or the sim sandbox (design §8.5 step 7).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Host,
    SimSandbox,
}

impl Target {
    pub fn name(self) -> &'static str {
        match self {
            Target::Host => "host",
            Target::SimSandbox => "sim_sandbox",
        }
    }
}

/// One approved check the kernel itself ran, at a tree.
#[derive(Clone, Debug, PartialEq)]
pub struct CheckResult {
    name: String,
    command: String,
    exit_code: i64,
    output_tail: String,
    tree: String,
    nonce: String,
    target: Target,
}

impl CheckResult {
    pub(crate) fn new(
        name: &str,
        command: &str,
        exit_code: i64,
        output_tail: &str,
        tree: &str,
        nonce: &str,
    ) -> CheckResult {
        CheckResult {
            name: name.into(),
            command: command.into(),
            exit_code,
            output_tail: output_tail.into(),
            tree: tree.into(),
            nonce: nonce.into(),
            target: Target::Host,
        }
    }

    /// The same check, run in the sim sandbox and checked against the job sent.
    pub(crate) fn in_sandbox(
        name: &str,
        command: &str,
        exit_code: i64,
        output_tail: &str,
        tree: &str,
        nonce: &str,
    ) -> CheckResult {
        CheckResult {
            target: Target::SimSandbox,
            ..CheckResult::new(name, command, exit_code, output_tail, tree, nonce)
        }
    }

    pub fn target(&self) -> Target {
        self.target
    }

    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn command(&self) -> &str {
        &self.command
    }
    pub fn exit_code(&self) -> i64 {
        self.exit_code
    }
    pub fn output_tail(&self) -> &str {
        &self.output_tail
    }
    pub fn tree(&self) -> &str {
        &self.tree
    }
    pub fn nonce(&self) -> &str {
        &self.nonce
    }
    pub fn passed(&self) -> bool {
        self.exit_code == 0
    }
}

/// An opus reviewer that passed the change, at a tree.
#[derive(Clone, Debug, PartialEq)]
pub struct ReviewPass {
    task: String,
    tree: String,
    label: String,
}

impl ReviewPass {
    pub(crate) fn new(task: &str, tree: &str, label: &str) -> ReviewPass {
        ReviewPass {
            task: task.into(),
            tree: tree.into(),
            label: label.into(),
        }
    }
    pub fn task(&self) -> &str {
        &self.task
    }
    pub fn tree(&self) -> &str {
        &self.tree
    }
    pub fn label(&self) -> &str {
        &self.label
    }
}

/// The owner's yes, made only from the command line of `wg finalize`.
#[derive(Clone, Debug, PartialEq)]
pub struct HumanApproval {
    task: String,
    head: String,
    by: String,
}

impl HumanApproval {
    pub(crate) fn new(task: &str, head: &str, by: &str) -> HumanApproval {
        HumanApproval {
            task: task.into(),
            head: head.into(),
            by: by.into(),
        }
    }
    pub fn task(&self) -> &str {
        &self.task
    }
    pub fn head(&self) -> &str {
        &self.head
    }
    pub fn by(&self) -> &str {
        &self.by
    }
}

/// A sandbox job the kernel sent and whose answer matched it (job id, nonce, steps, sizes): the
/// evidence a risky unit's PR carries (design §8.1, §8.5 step 7).
#[derive(Clone, Debug, PartialEq)]
pub struct SandboxRun {
    job: String,
    nonce: String,
    label: String,
    tree: String,
    image: String,
    steps: Vec<(String, i64)>,
    clean: bool,
}

impl SandboxRun {
    pub(crate) fn new(
        r: &crate::sandbox::job::JobResult,
        label: &str,
        tree: &str,
        image: &str,
    ) -> SandboxRun {
        SandboxRun {
            job: r.job.clone(),
            nonce: r.nonce.clone(),
            label: label.into(),
            tree: tree.into(),
            image: image.into(),
            steps: r.steps.iter().map(|s| (s.name.clone(), s.exit)).collect(),
            clean: r.cleanup.containers_left == 0 && r.cleanup.volumes_left == 0,
        }
    }

    pub(crate) fn restore(
        job: &str,
        nonce: &str,
        label: &str,
        tree: &str,
        image: &str,
        steps: Vec<(String, i64)>,
        clean: bool,
    ) -> SandboxRun {
        SandboxRun {
            job: job.into(),
            nonce: nonce.into(),
            label: label.into(),
            tree: tree.into(),
            image: image.into(),
            steps,
            clean,
        }
    }

    pub fn job(&self) -> &str {
        &self.job
    }
    pub fn nonce(&self) -> &str {
        &self.nonce
    }
    pub fn label(&self) -> &str {
        &self.label
    }
    pub fn tree(&self) -> &str {
        &self.tree
    }
    pub fn image(&self) -> &str {
        &self.image
    }
    pub fn steps(&self) -> &[(String, i64)] {
        &self.steps
    }
    pub fn clean(&self) -> bool {
        self.clean
    }
}

/// The self-merge gate passed every step for PR `pr` at head `head` (design §12.3): the only
/// way to reach `gh pr merge`. Minted by `selfimprove::gate` alone, after the head re-read.
#[derive(Clone, Debug, PartialEq)]
pub struct SelfMergeDecision {
    pr: u64,
    head: String,
    base: String,
    ledger_entry: u64,
}

impl SelfMergeDecision {
    pub(crate) fn new(pr: u64, head: &str, base: &str, ledger_entry: u64) -> SelfMergeDecision {
        SelfMergeDecision {
            pr,
            head: head.into(),
            base: base.into(),
            ledger_entry,
        }
    }
    pub fn pr(&self) -> u64 {
        self.pr
    }
    pub fn head(&self) -> &str {
        &self.head
    }
    pub fn base(&self) -> &str {
        &self.base
    }
    pub fn ledger_entry(&self) -> u64 {
        self.ledger_entry
    }
}
