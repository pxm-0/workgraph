//! The runtime-verification fakes (design §9.6): a harness that writes into the kernel's evidence
//! dir, and the harness files the repo maps.

use serde_json::json;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use wg::ports::{CheckExec, EvidenceRun};

/// `[[repo]] o/r` with the factory compose an evidence check runs through.
pub const REPO: &str = "[[repo]]\nname = \"o/r\"\npath = \"/x\"\nfactory_compose = \"docker compose -p r-wg -f compose.dev.yml\"\n";

/// An approved evidence check named `n`, shaped as config load requires.
pub fn check(n: &str) -> String {
    format!("[[check]]\nrepo = \"o/r\"\nname = \"{n}\"\nproject = \"docker compose run --rm -T workspace .workgraph/verify/run\"\nfactory = \"run --rm -T verify .workgraph/verify/run\"\nevidence = true\n")
}

/// `FakeChecks::run_evidence`: the fake harness's exit, counted per label and command, then the
/// cleanup answered by the checker like any command.
pub fn run(
    c: &super::FakeChecks,
    label: &str,
    cmd: &str,
    cleanup: &str,
    t: Duration,
    dir: &Path,
) -> Result<EvidenceRun, String> {
    *c.last.lock().unwrap() = label.to_string();
    let harness = c.harness.as_ref().ok_or("no fake harness")?;
    let n = {
        let mut seen = c.seen.lock().unwrap();
        let n = seen.entry((label.into(), cmd.into())).or_insert(0);
        *n += 1;
        *n
    };
    let code = harness(label, dir, n);
    Ok(EvidenceRun {
        harness: (code, "harness stdout".into()),
        cleanup: c.run(label, cleanup, t)?,
    })
}

/// A `qa_checks` command that config_qa turns into an approved evidence check.
pub const EVIDENCE: &str = "EVIDENCE";

/// The fake harness: `run(label, evidence_dir, attempt)` writes what it likes there and returns
/// the exit code; the repo maps `features`.
#[derive(Clone)]
pub struct EvidenceSpec {
    pub features: Vec<&'static str>,
    pub run: Harness,
    /// What the repo reports as the task's harness diff from the base.
    pub harness_diff: &'static str,
    /// The feature ids mapped at the base.
    pub base_features: Vec<&'static str>,
}

pub type Harness = Arc<dyn Fn(&str, &Path, u32) -> i64 + Send + Sync>;

/// A harness's honest output: one log artifact per feature and the manifest; exit 0 iff all pass.
pub fn write_evidence(dir: &Path, features: &[(&str, bool)]) -> i64 {
    use sha2::{Digest, Sha256};
    let mut listed = Vec::new();
    for (id, passed) in features {
        let body = format!(
            "drove {id}\n{}\n",
            if *passed { "ok" } else { "expected 5, got 6" }
        );
        std::fs::write(dir.join(format!("{id}.log")), &body).unwrap();
        listed.push(json!({ "id": id, "passed": passed,
            "artifacts": [{ "path": format!("{id}.log"), "sha256": format!("{:x}", Sha256::digest(body.as_bytes())) }] }));
    }
    std::fs::write(
        dir.join("manifest.json"),
        json!({ "v": 1, "features": listed }).to_string(),
    )
    .unwrap();
    i64::from(!features.iter().all(|(_, p)| *p))
}

/// The ids mapped at the base.
pub fn base_ids(ev: Option<&EvidenceSpec>) -> Vec<String> {
    ev.map(|e| e.base_features.iter().map(|s| s.to_string()).collect())
        .unwrap_or_default()
}

/// The QA set plus `verify` when the scenario has a harness, which it plants in the repo.
pub fn plant(
    repo: &Path,
    ev: Option<&EvidenceSpec>,
    qa: &[(&'static str, &'static str)],
) -> Vec<(&'static str, &'static str)> {
    let mut qa = qa.to_vec();
    if let Some(ev) = ev {
        qa.push(("verify", EVIDENCE));
        plant_harness(repo, ev);
    }
    qa
}

/// `.workgraph/verify/run` and one `features/<id>.md` per mapped feature.
fn plant_harness(repo: &Path, ev: &EvidenceSpec) {
    use std::os::unix::fs::PermissionsExt;
    let dir = repo.join(".workgraph/verify");
    std::fs::create_dir_all(dir.join("features")).unwrap();
    std::fs::write(dir.join("run"), "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(dir.join("run"), std::fs::Permissions::from_mode(0o755)).unwrap();
    for f in &ev.features {
        std::fs::write(dir.join("features").join(format!("{f}.md")), "# f\n").unwrap();
    }
}
