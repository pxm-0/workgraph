//! The finalize chain: commit, record the build gate, verify, record the verification gate and
//! commit the evidence. Stops at the first failing step.

use crate::exec::run::tail;
use serde_json::{json, Map, Value};
use std::fs;
use std::process::Command;

/// Validated finalize inputs; `cli` is absolute and `staged` is non-empty.
pub struct Finalize {
    pub task: String,
    pub by: String,
    pub cli: String,
    pub message: String,
    pub evidence_message: String,
    pub staged: Vec<String>,
}

/// Run one finalize step and record its exit code and output tail.
fn step(steps: &mut Vec<Value>, name: &str, program: &str, args: &[&str]) -> bool {
    let (ok, code, text) = match Command::new(program).args(args).output() {
        Ok(o) => (
            o.status.success(),
            o.status.code().unwrap_or(-1),
            format!(
                "{}{}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            ),
        ),
        Err(e) => (false, 127, format!("failed to start {program}: {e}")),
    };
    steps.push(json!({ "step": name, "ok": ok, "exitCode": code, "outputTail": tail(&text) }));
    ok
}

fn set_task_status(steps: &mut Vec<Value>, task: &str, status: &str) -> bool {
    let path = format!(".haruspex/tasks/{task}.json");
    let result = fs::read_to_string(&path)
        .map_err(|e| format!("cannot read {path}: {e}"))
        .and_then(|text| {
            serde_json::from_str::<Value>(&text)
                .map_err(|e| format!("{path} is not valid JSON: {e}"))
        })
        .and_then(|mut v| {
            let obj: &mut Map<String, Value> = v
                .as_object_mut()
                .ok_or(format!("{path} is not an object"))?;
            obj.insert("status".into(), Value::String(status.into()));
            fs::write(
                &path,
                serde_json::to_string_pretty(&v).expect("Value serializes") + "\n",
            )
            .map_err(|e| format!("cannot write {path}: {e}"))
        });
    steps.push(json!({ "step": format!("status {status}"), "ok": result.is_ok(), "outputTail": result.err().unwrap_or_default() }));
    steps.last().is_some_and(|s| s["ok"] == true)
}

/// Runs every step in order and reports them as `{passed, blockedAt, staged, steps}`.
pub fn finalize_chain(f: &Finalize) -> Value {
    let (task, by, cli) = (f.task.as_str(), f.by.as_str(), f.cli.as_str());
    let mut s = Vec::new();
    let mut git_add = vec!["add", "--"];
    git_add.extend(f.staged.iter().map(String::as_str));
    let note = "Approved after the autonomous build under the auto-proceed policy";
    let passed = step(&mut s, "stage", "git", &git_add)
        && step(&mut s, "commit", "git", &["commit", "-m", &f.message])
        && step(
            &mut s,
            "approve ready-to-build",
            "python3",
            &[
                cli,
                "approve",
                "ready-to-build",
                ".",
                "--by",
                by,
                "--note",
                note,
            ],
        )
        && step(
            &mut s,
            "gate ready-to-build",
            "python3",
            &[cli, "gate", "ready-to-build", ".", "--record"],
        )
        && set_task_status(&mut s, task, "verifying")
        && step(&mut s, "verify", "python3", &[cli, "verify", "."])
        && step(
            &mut s,
            "gate verification",
            "python3",
            &[cli, "gate", "verification", ".", "--record"],
        )
        && step(&mut s, "stage evidence", "git", &["add", "--", ".haruspex"])
        && step(
            &mut s,
            "commit evidence",
            "git",
            &["commit", "-m", &f.evidence_message],
        );
    let blocked_at = s
        .iter()
        .find(|x| x["ok"] == false)
        .map(|x| x["step"].clone());
    json!({ "passed": passed, "blockedAt": blocked_at, "staged": f.staged, "steps": s })
}

/// What `finalize_run` needs beyond the approval: the commit messages, the pinned CLI, the
/// changed paths to stage (the user's own work already removed) and the check pins to re-read.
pub struct RunFinalize<'a> {
    pub cli: &'a str,
    pub message: &'a str,
    pub evidence_message: &'a str,
    pub staged: Vec<String>,
    pub pins: &'a std::collections::BTreeMap<String, String>,
    /// A tainted task's `project.json` for the verify step alone (its checks pointed at the
    /// sandbox); the original is put back right after, pass or fail, so nothing commits it.
    pub verify_project: Option<String>,
    /// The runtime evidence to commit with Haruspex's (design §9.6); `None` without evidence checks.
    pub runtime: Option<&'a super::runtime_evidence::RuntimeFiles>,
}

const PROJECT: &str = ".haruspex/project.json";
const STATE: &str = ".haruspex/state.json";

/// Writes `text` as `project.json`, recorded as step `name`.
fn write_project(steps: &mut Vec<Value>, name: &str, text: &str) -> bool {
    let result = fs::write(PROJECT, text).map_err(|e| format!("cannot write {PROJECT}: {e}"));
    steps.push(json!({ "step": name, "ok": result.is_ok(), "outputTail": result.err().unwrap_or_default() }));
    steps.last().is_some_and(|s| s["ok"] == true)
}

/// Writes and stages the runtime evidence for the evidence commit; nothing to do without it.
fn write_runtime(
    steps: &mut Vec<Value>,
    rt: Option<&super::runtime_evidence::RuntimeFiles>,
) -> bool {
    let Some(rt) = rt else { return true };
    let result = rt.stage(std::path::Path::new("."));
    steps.push(json!({ "step": "write runtime evidence", "ok": result.is_ok(), "outputTail": result.err().unwrap_or_default() }));
    steps.last().is_some_and(|s| s["ok"] == true)
}

/// `project.json` commands still equal the pins taken at Read (design §9.3).
fn pins_hold(steps: &mut Vec<Value>, pins: &std::collections::BTreeMap<String, String>) -> bool {
    let result = fs::read_to_string(".haruspex/project.json")
        .map_err(|e| format!("cannot read project.json: {e}"))
        .and_then(|t| serde_json::from_str::<Value>(&t).map_err(|e| e.to_string()))
        .and_then(|v| {
            match pins
                .iter()
                .find(|(name, cmd)| v["commands"][name.as_str()].as_str() != Some(cmd.as_str()))
            {
                Some((name, _)) => Err(format!("check {name} changed in project.json since Read")),
                None => Ok(()),
            }
        });
    steps.push(json!({ "step": "check pins", "ok": result.is_ok(), "outputTail": result.err().unwrap_or_default() }));
    steps.last().is_some_and(|s| s["ok"] == true)
}

/// The run's finalize chain (design §9.5), callable only with the owner's `HumanApproval`. Unlike
/// the legacy chain it tolerates a clean tree: it commits only when something is staged.
pub fn finalize_run(approval: &crate::tokens::HumanApproval, f: &RunFinalize) -> Value {
    let (task, by, cli) = (approval.task(), approval.by(), f.cli);
    let mut s = Vec::new();
    let note = format!(
        "approved by {by} via /workgraph:work approve after the build, under the auto-proceed policy; head {}",
        &approval.head()[..approval.head().len().min(12)]
    );
    let committed = if f.staged.is_empty() {
        true
    } else {
        let mut git_add = vec!["add", "--"];
        git_add.extend(f.staged.iter().map(String::as_str));
        step(&mut s, "stage", "git", &git_add)
            && step(&mut s, "commit", "git", &["commit", "-m", f.message])
    };
    // A finalize that stops leaves no approval or gate behind, so the owner can run it again
    // (the kernel would otherwise see an approval made outside finalize).
    let state_before = fs::read_to_string(STATE).ok();
    let ready = committed
        && step(
            &mut s,
            "approve ready-to-build",
            "python3",
            &[
                cli,
                "approve",
                "ready-to-build",
                ".",
                "--by",
                by,
                "--note",
                &note,
            ],
        )
        && step(
            &mut s,
            "gate ready-to-build",
            "python3",
            &[cli, "gate", "ready-to-build", ".", "--record"],
        )
        && set_task_status(&mut s, task, "verifying");
    let verified = match (&f.verify_project, ready) {
        (Some(sandbox), true) => match fs::read_to_string(PROJECT) {
            Ok(original) => {
                let ran = write_project(&mut s, "pin verify to the sandbox", sandbox)
                    && pins_hold(&mut s, f.pins)
                    && step(&mut s, "verify", "python3", &[cli, "verify", "."]);
                write_project(&mut s, "restore project.json", &original) && ran
            }
            Err(e) => {
                s.push(json!({ "step": "pin verify to the sandbox", "ok": false,
                               "outputTail": format!("cannot read {PROJECT}: {e}") }));
                false
            }
        },
        (_, ready) => {
            ready
                && pins_hold(&mut s, f.pins)
                && step(&mut s, "verify", "python3", &[cli, "verify", "."])
        }
    };
    let passed = verified
        && step(
            &mut s,
            "gate verification",
            "python3",
            &[cli, "gate", "verification", ".", "--record"],
        )
        && write_runtime(&mut s, f.runtime)
        && step(&mut s, "stage evidence", "git", &["add", "--", ".haruspex"])
        && step(
            &mut s,
            "commit evidence",
            "git",
            &["commit", "-m", f.evidence_message],
        );
    let blocked_at = s
        .iter()
        .find(|x| x["ok"] == false)
        .map(|x| x["step"].clone());
    if !passed {
        let undone = match &state_before {
            Some(text) => fs::write(STATE, text),
            None => fs::remove_file(STATE).or_else(|e| match e.kind() {
                std::io::ErrorKind::NotFound => Ok(()),
                _ => Err(e),
            }),
        };
        s.push(json!({ "step": "restore state.json", "ok": undone.is_ok(),
                       "outputTail": undone.err().map(|e| format!("cannot restore {STATE}: {e}")).unwrap_or_default() }));
        if let Some(rt) = f.runtime {
            let undone = rt.unstage(std::path::Path::new("."));
            s.push(
                json!({ "step": "unstage runtime evidence", "ok": undone.is_ok(),
                           "outputTail": undone.err().unwrap_or_default() }),
            );
        }
    }
    json!({ "passed": passed, "blockedAt": blocked_at, "staged": f.staged, "steps": s })
}
