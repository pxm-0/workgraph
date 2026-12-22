//! `~/.workgraph/factory.toml`: owner-local, validated at load, clamped to compiled limits. The
//! file can only lower a limit, never raise one (design §5.2, §7.1).

use crate::claude::providers::{self, Auth, AuthCfg, ProviderCfg};
use crate::ids;
pub use crate::shift::config::repo_slug;
use crate::shift::config::{IntakeFile, RepoCfg, Shift, ShiftFile};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

/// Compiled ceilings.
pub const MAX_CALLS_PER_TASK: u32 = 60;
/// Reruns of a failed check at the same tree, to tell a flaky check from a broken one. Off (0)
/// unless `[limits].flake_reruns` turns it on; never more than this.
pub const MAX_FLAKE_RERUNS: u32 = 2;
pub const RUNAWAY_PER_CALL_USD: u32 = 25;
pub const MAX_TURNS: u32 = 100;

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default)]
    haruspex: Option<Pin>,
    #[serde(default)]
    tools: Tools,
    #[serde(default)]
    limits: Limits,
    #[serde(default)]
    auth: AuthCfg,
    #[serde(default)]
    providers: BTreeMap<String, ProviderCfg>,
    #[serde(default)]
    claude: ClaudeCfg,
    #[serde(default)]
    check: Vec<CheckEntry>,
    #[serde(default)]
    shift: ShiftFile,
    #[serde(default)]
    intake: IntakeFile,
    #[serde(default)]
    repo: Vec<RepoCfg>,
    #[serde(default)]
    sandbox: crate::sandbox::config::SandboxFile,
    #[serde(default)]
    self_improve: crate::selfimprove::config::SelfFile,
    #[serde(default)]
    skill_pack: Vec<crate::packs::SkillPack>,
    /// Role name → method cards turned on for it (design v2 §8).
    #[serde(default)]
    methods: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    review: ReviewFile,
    #[serde(default)]
    perf: Perf,
    #[serde(default)]
    wiki: Wiki,
}

/// `[review]`: the specialist cards the kernel may add to a review (design v2 §5).
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct ReviewFile {
    #[serde(default)]
    specialists: Vec<String>,
}

/// The pinned Haruspex CLI: absolute path and sha256 (design §9.1).
#[derive(Deserialize, Serialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Pin {
    pub cli: String,
    pub sha256: String,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Tools {
    claude: Option<String>,
    security: Option<String>,
    gh: Option<String>,
    orb: Option<String>,
    orbctl: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Limits {
    max_calls_per_task: Option<u32>,
    runaway_per_call_usd: Option<u32>,
    max_eval_runs_per_pr: Option<u32>,
    max_self_prs_per_day: Option<u32>,
    max_self_prs_per_week: Option<u32>,
    flake_reruns: Option<u32>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct ClaudeCfg {
    keep_plugins: Option<Vec<String>>,
}

/// An owner-approved check: what `project.json` holds, and what the kernel runs.
#[derive(Deserialize, Serialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CheckEntry {
    pub repo: String,
    pub name: String,
    pub project: String,
    pub factory: String,
    /// `bench`: the check prints a number the perf playbook compares (design v2 §4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
}

/// `[wiki]`: knowledge pages (design v2 §7.4, §7.5). Off until the context pack's Step 0 says the
/// Read share is worth it; below 30%, turn on only `decision` and `concept` (§7.8).
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Wiki {
    #[serde(default)]
    pub knowledge: bool,
    #[serde(default = "Wiki::default_folders")]
    pub folders: Vec<String>,
}

impl Wiki {
    fn default_folders() -> Vec<String> {
        crate::wiki::knowledge::FOLDERS
            .iter()
            .map(|f| f.to_string())
            .collect()
    }

    /// The folders a run reads and writes: none while knowledge is off.
    pub fn on(&self) -> &[String] {
        if self.knowledge {
            &self.folders
        } else {
            &[]
        }
    }
}

impl Default for Wiki {
    fn default() -> Wiki {
        Wiki {
            knowledge: false,
            folders: Wiki::default_folders(),
        }
    }
}

/// `[perf]`: how the kernel judges a perf task's bench (design v2 §4).
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Perf {
    /// The fraction the final median must beat the base median by (0.05 is 5%).
    #[serde(default = "Perf::default_min_gain")]
    pub min_gain: f64,
    /// Bench runs per tree; the median is compared.
    #[serde(default = "Perf::default_runs")]
    pub runs: u32,
    /// `lower` (a time or a size) or `higher` (a throughput) is better.
    #[serde(default = "Perf::default_better")]
    pub better: String,
}

impl Perf {
    fn default_min_gain() -> f64 {
        0.05
    }
    fn default_runs() -> u32 {
        5
    }
    fn default_better() -> String {
        "lower".into()
    }
}

impl Default for Perf {
    fn default() -> Perf {
        Perf {
            min_gain: Perf::default_min_gain(),
            runs: Perf::default_runs(),
            better: Perf::default_better(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Config {
    pub haruspex: Option<Pin>,
    pub claude_bin: String,
    pub security_bin: String,
    pub gh_bin: String,
    pub orb_bin: String,
    pub orbctl_bin: String,
    /// The sandbox machine and user (Phase 3).
    pub sandbox: crate::sandbox::config::Machine,
    pub max_calls_per_task: u32,
    pub runaway_per_call_usd: u32,
    /// See `MAX_FLAKE_RERUNS`.
    pub flake_reruns: u32,
    pub auth: Auth,
    /// Plugin names (before the `@`) left enabled in children; every other one is turned off.
    pub keep_plugins: Vec<String>,
    pub checks: Vec<CheckEntry>,
    pub shift: Shift,
    pub repos: Vec<RepoCfg>,
    /// The self lane (Phase 5).
    pub self_improve: crate::selfimprove::config::SelfCfg,
    /// Outside plugins pinned to a version (design v2 §6).
    pub skill_packs: Vec<crate::packs::SkillPack>,
    /// Role name → the method cards the owner turned on for it (design v2 §8).
    pub methods: BTreeMap<String, Vec<String>>,
    /// The owner's pool of review specialist cards; the kernel picks from it per review.
    pub specialists: Vec<String>,
    pub perf: Perf,
    pub wiki: Wiki,
}

fn abs_tool(name: &str, v: Option<String>, default: &str) -> Result<String, String> {
    let v = v.unwrap_or_else(|| default.to_string());
    if v.starts_with('/') && !v.chars().any(char::is_control) {
        Ok(v)
    } else {
        Err(format!("[tools].{name} must be an absolute path"))
    }
}

fn one_line_cmd(s: &str, what: &str) -> Result<(), String> {
    if s.trim().is_empty() || s.len() > 512 || s.contains('\n') || s.contains('\r') {
        Err(format!("{what} must be a one-line command"))
    } else {
        Ok(())
    }
}

pub fn parse(text: &str) -> Result<Config, String> {
    let f: File = toml::from_str(text).map_err(|e| format!("factory.toml: {e}"))?;
    if let Some(p) = &f.haruspex {
        if !p.cli.starts_with('/') {
            return Err("[haruspex].cli must be an absolute path".into());
        }
        if p.sha256.len() != 64 || !p.sha256.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err("[haruspex].sha256 must be 64 hex digits".into());
        }
    }
    let auth = providers::load(&f.providers, &f.auth)?;
    crate::packs::validate(&f.skill_pack)?;
    if !(0.0..1.0).contains(&f.perf.min_gain) || !(3..=15).contains(&f.perf.runs) {
        return Err("[perf]: min_gain must be in [0, 1) and runs in 3..=15".into());
    }
    if f.perf.better != "lower" && f.perf.better != "higher" {
        return Err("[perf].better must be \"lower\" or \"higher\"".into());
    }
    if let Some(x) = f
        .wiki
        .folders
        .iter()
        .find(|x| !crate::wiki::knowledge::FOLDERS.contains(&x.as_str()))
    {
        return Err(format!("[wiki].folders: {x:?} is not a knowledge folder"));
    }
    if let Some(c) = f
        .check
        .iter()
        .find(|c| c.kind.as_ref().is_some_and(|k| k != "bench"))
    {
        return Err(format!("[[check]] {}: kind must be \"bench\"", c.name));
    }
    if let Some(n) = f
        .review
        .specialists
        .iter()
        .find(|n| !crate::specialists::known(n))
    {
        return Err(format!(
            "[review].specialists: {n:?} is not a specialist card"
        ));
    }
    for (role, cards) in &f.methods {
        if !crate::methods::ROLES.contains(&role.as_str()) {
            return Err(format!("[methods].{role}: not a role"));
        }
        if cards.len() > crate::methods::MAX_CARDS_PER_ROLE {
            return Err(format!(
                "[methods].{role}: at most {} cards",
                crate::methods::MAX_CARDS_PER_ROLE
            ));
        }
    }
    for c in &f.check {
        ids::check_name(&c.name)?;
        if c.repo.is_empty() || c.repo.len() > 128 || c.repo.contains(char::is_whitespace) {
            return Err(format!("check {}: repo must be a slug", c.name));
        }
        one_line_cmd(&c.project, &format!("check {} project", c.name))?;
        one_line_cmd(&c.factory, &format!("check {} factory", c.name))?;
    }
    for r in &f.repo {
        crate::shift::config::repo(r)?;
    }
    if let Some(dup) = f
        .repo
        .iter()
        .enumerate()
        .find(|(i, r)| f.repo[..*i].iter().any(|x| x.name == r.name))
    {
        return Err(format!("[[repo]] {} is listed twice", dup.1.name));
    }
    let self_improve = crate::selfimprove::config::load(
        f.self_improve,
        crate::selfimprove::config::LaneLimits {
            eval_runs: f.limits.max_eval_runs_per_pr,
            per_day: f.limits.max_self_prs_per_day,
            per_week: f.limits.max_self_prs_per_week,
        },
    )?;
    if let Some(r) = f
        .repo
        .iter()
        .find(|r| r.is_self() && r.name != self_improve.repo)
    {
        return Err(format!(
            "[[repo]] {}: only [self_improve].repo may run the self pipeline",
            r.name
        ));
    }
    let lower = |v: Option<u32>, max: u32, what: &str| match v {
        Some(0) => Err(format!("[limits].{what} must be positive")),
        Some(n) => Ok(n.min(max)),
        None => Ok(max),
    };
    Ok(Config {
        haruspex: f.haruspex,
        claude_bin: abs_tool("claude", f.tools.claude, "/opt/homebrew/bin/claude")?,
        security_bin: abs_tool("security", f.tools.security, "/usr/bin/security")?,
        gh_bin: abs_tool("gh", f.tools.gh, "/opt/homebrew/bin/gh")?,
        orb_bin: abs_tool("orb", f.tools.orb, "/usr/local/bin/orb")?,
        orbctl_bin: abs_tool("orbctl", f.tools.orbctl, "/usr/local/bin/orbctl")?,
        sandbox: crate::sandbox::config::machine(f.sandbox)?,
        max_calls_per_task: lower(
            f.limits.max_calls_per_task,
            MAX_CALLS_PER_TASK,
            "max_calls_per_task",
        )?,
        runaway_per_call_usd: lower(
            f.limits.runaway_per_call_usd,
            RUNAWAY_PER_CALL_USD,
            "runaway_per_call_usd",
        )?,
        flake_reruns: f.limits.flake_reruns.unwrap_or(0).min(MAX_FLAKE_RERUNS),
        auth,
        keep_plugins: crate::packs::keep(f.claude.keep_plugins, &f.skill_pack),
        skill_packs: f.skill_pack,
        methods: f.methods,
        specialists: f.review.specialists,
        perf: f.perf,
        wiki: f.wiki,
        checks: f.check,
        shift: crate::shift::config::shift(f.shift, f.intake)?,
        repos: f.repo,
        self_improve,
    })
}

/// Loads the file; a missing file means every default.
pub fn load(path: &Path) -> Result<Config, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => parse(&text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => parse(""),
        Err(e) => Err(format!("cannot read {}: {e}", path.display())),
    }
}

impl Config {
    pub fn repo(&self, name: &str) -> Option<&RepoCfg> {
        self.repos.iter().find(|r| r.name == name)
    }

    /// The `[[repo]]` a checkout or one of its worktrees belongs to, by its git common dir.
    pub fn repo_at(&self, dir: &Path) -> Option<&RepoCfg> {
        let common = crate::git::git(
            dir,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
            &[],
        )
        .ok()?;
        let root = Path::new(&common).parent()?.canonicalize().ok()?;
        self.repos
            .iter()
            .find(|r| Path::new(&r.path).canonicalize().is_ok_and(|p| p == root))
    }

    /// The approved entry for a check of `repo`; later entries override earlier ones.
    pub fn check(&self, repo: &str, name: &str) -> Option<&CheckEntry> {
        self.checks
            .iter()
            .rev()
            .find(|c| c.repo == repo && c.name == name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_clamping() {
        let c = parse("").unwrap();
        assert_eq!(c.max_calls_per_task, MAX_CALLS_PER_TASK);
        assert_eq!(c.runaway_per_call_usd, 25);
        assert!(c.haruspex.is_none());
        let c = parse("[limits]\nmax_calls_per_task = 400\nrunaway_per_call_usd = 5\n").unwrap();
        assert_eq!((c.max_calls_per_task, c.runaway_per_call_usd), (60, 5));
        assert_eq!(
            c.flake_reruns, 0,
            "reruns are off unless the owner turns them on"
        );
        let c = parse("[limits]\nflake_reruns = 1\n").unwrap();
        assert_eq!(c.flake_reruns, 1);
        let c = parse("[limits]\nflake_reruns = 9\n").unwrap();
        assert_eq!(c.flake_reruns, MAX_FLAKE_RERUNS);
    }

    #[test]
    fn skill_packs_shape_the_kept_plugins_and_methods_are_checked_at_load() {
        let c = parse("").unwrap();
        assert_eq!(c.keep_plugins, crate::packs::DEFAULT_KEEP);
        assert!(c.skill_packs.is_empty() && c.methods.is_empty());
        let c = parse(
            "[[skill_pack]]\nplugin = \"pstack\"\nversion = \"0.15.51\"\n\
             [[skill_pack]]\nplugin = \"mattpocock-skills\"\nversion = \"1.3.1\"\ninvoke = [\"tdd\"]\n\
             [methods]\nworker = [\"a\"]\n",
        )
        .unwrap();
        assert_eq!(c.keep_plugins, crate::packs::DEFAULT_KEEP);
        assert_eq!(c.skill_packs[1].invoke, ["tdd"]);
        assert_eq!(c.methods["worker"], ["a"]);
        for (text, why) in [
            ("[methods]\nboss = []\n", "not a role"),
            (
                "[methods]\nworker = [\"a\",\"b\",\"c\",\"d\",\"e\"]\n",
                "at most 4",
            ),
            (
                "[[skill_pack]]\nplugin = \"a b\"\nversion = \"1\"\n",
                "plugin name",
            ),
            ("[[skill_pack]]\nplugin = \"a\"\n", "version"),
        ] {
            assert!(parse(text).unwrap_err().contains(why), "{why}");
        }
    }

    #[test]
    fn skill_packs_and_methods_parse_and_shape_the_kept_plugins() {
        let c = parse(
            "[[skill_pack]]\nplugin = \"mattpocock-skills\"\nversion = \"1.3.1\"\ninvoke = [\"tdd\"]\n\
             [[skill_pack]]\nplugin = \"pstack\"\nversion = \"0.15.51\"\n\
             [methods]\nworker = [\"a\", \"b\"]\n",
        )
        .unwrap();
        assert_eq!(c.skill_packs.len(), 2);
        assert_eq!(c.methods["worker"], ["a", "b"]);
        assert_eq!(c.keep_plugins, ["haruspex", "mattpocock-skills", "ecc"]);
        assert!(parse("[methods]\nboss = []\n")
            .unwrap_err()
            .contains("not a role"));
        assert!(
            parse("[methods]\nworker = [\"a\",\"b\",\"c\",\"d\",\"e\"]\n")
                .unwrap_err()
                .contains("at most 4")
        );
        assert!(parse("[[skill_pack]]\nplugin = \"a b\"\nversion = \"1\"\n").is_err());
    }

    #[test]
    fn wiki_knowledge_is_off_by_default_and_names_known_folders() {
        let off = parse("").unwrap().wiki;
        assert!(!off.knowledge);
        assert!(off.on().is_empty());
        let on = parse("[wiki]\nknowledge = true\nfolders = [\"decision\", \"concept\"]\n")
            .unwrap()
            .wiki;
        assert_eq!(on.on(), ["decision", "concept"]);
        assert_eq!(
            parse("[wiki]\nknowledge = true\n").unwrap().wiki.on().len(),
            4
        );
        assert!(parse("[wiki]\nfolders = [\"rules\"]\n")
            .unwrap_err()
            .contains("not a knowledge folder"));
    }

    #[test]
    fn later_checks_override_earlier_ones() {
        let text = "[[check]]\nrepo = \"o/r\"\nname = \"test\"\nproject = \"a\"\nfactory = \"a\"\n\
                    [[check]]\nrepo = \"o/r\"\nname = \"test\"\nproject = \"b\"\nfactory = \"b\"\n";
        assert_eq!(
            parse(text).unwrap().check("o/r", "test").unwrap().project,
            "b"
        );
    }

    #[test]
    fn each_rule_rejects_one_bad_file() {
        let sha = "a".repeat(64);
        let cases = [
            ("[nope]\n".to_string(), "unknown field"),
            (
                format!("[haruspex]\ncli = \"rel.py\"\nsha256 = \"{sha}\"\n"),
                "absolute",
            ),
            (
                "[haruspex]\ncli = \"/h.py\"\nsha256 = \"xyz\"\n".into(),
                "64 hex",
            ),
            ("[tools]\nclaude = \"claude\"\n".into(), "absolute path"),
            ("[limits]\nmax_calls_per_task = 0\n".into(), "positive"),
            ("[[repo]]\nname = \"o/r\"\npath = \"/a\"\n[[repo]]\nname = \"o/r\"\npath = \"/b\"\n".into(), "twice"),
            ("[[repo]]\nname = \"o\"\npath = \"/a\"\n".into(), "owner/name"),
            ("[[repo]]\nname = \"o/r\"\npath = \"/a\"\npipelines = [\"self\"]\nalways_tainted = true\n[repo.sandbox]\nimage = \"docker.io/library/rust@sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"\n".into(), "only [self_improve].repo"),
            (
                "[[check]]\nrepo = \"o/r\"\nname = \"Bad\"\nproject = \"a\"\nfactory = \"a\"\n"
                    .into(),
                "check name",
            ),
            (
                "[[check]]\nrepo = \"o/r\"\nname = \"t\"\nproject = \"a\\nb\"\nfactory = \"a\"\n"
                    .into(),
                "one-line",
            ),
        ];
        for (text, want) in cases {
            let err = parse(&text).unwrap_err();
            assert!(err.contains(want), "{text} => {err}");
        }
    }
}
