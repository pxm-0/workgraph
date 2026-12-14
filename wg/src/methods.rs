//! Method cards (design v2 §2, §5): short, attributed worker instructions taken from outside skill
//! packs (gstack, pstack), compiled in from `prompts/methods/*.md`. The owner turns cards on per
//! role in `factory.toml` `[methods]`; the kernel renders a role's cards into `{{methods}}`.
//!
//! A card advises. It never changes the flow: steps, gates, tools and commands live in the pipeline
//! TOML and the kernel. [`lint`] refuses a card that names a stage, a tool, a command or a flow
//! verb, and the self gate runs it on every changed card.

use std::collections::BTreeMap;
use wg_factory::api::Role;

/// Cards per role, and card text per role, at most (design v2 §5).
pub const MAX_CARDS_PER_ROLE: usize = 4;
pub const MAX_ROLE_BYTES: usize = 6 * 1024;
/// Body lines per card, at most.
pub const MAX_LINES: usize = 60;

/// Packs a card may cite.
pub const SOURCES: &[&str] = &["gstack", "pstack", "mattpocock-skills"];

/// A parsed card.
#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub name: String,
    /// The pack it came from, one of [`SOURCES`].
    pub source: String,
    /// `<owner>/<repo> <path> @ <commit>` of the upstream text.
    pub upstream: String,
    /// Role names it may be given to.
    pub roles: Vec<String>,
    /// Playbooks it applies to; empty means every playbook.
    pub playbooks: Vec<String>,
    pub body: String,
}

/// Every role's name. Cards go only to the roles in [`ROLES`]: the Learner's procedure is flow.
pub fn role_name(r: Role) -> &'static str {
    match r {
        Role::Reader => "reader",
        Role::Challenger => "challenger",
        Role::Worker => "worker",
        Role::Fixer => "fixer",
        Role::Reviewer => "reviewer",
        Role::Learner => "learner",
        Role::QaExplorer => "qa-explorer",
        Role::ReleaseWriter => "release-writer",
    }
}

pub const ROLES: &[&str] = &[
    "reader",
    "challenger",
    "worker",
    "fixer",
    "reviewer",
    "qa-explorer",
    "release-writer",
];

pub const PLAYBOOKS: &[&str] = &["feature", "bugfix", "refactor", "perf"];

fn list(v: &str) -> Vec<String> {
    v.split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn upstream_ok(u: &str) -> bool {
    let Some((_, sha)) = u.rsplit_once(" @ ") else {
        return false;
    };
    (7..=40).contains(&sha.len()) && sha.chars().all(|c| c.is_ascii_hexdigit())
}

/// Parses `name`'s text: a `---` frontmatter of `key: value` lines, then the body.
pub fn parse(name: &str, text: &str) -> Result<Card, String> {
    let err = |w: &str| format!("method card {name}: {w}");
    let rest = text
        .strip_prefix("---\n")
        .ok_or_else(|| err("must start with a --- frontmatter"))?;
    let (head, body) = rest
        .split_once("\n---\n")
        .ok_or_else(|| err("the frontmatter has no closing ---"))?;
    let mut f: BTreeMap<&str, &str> = BTreeMap::new();
    for line in head.lines() {
        let (k, v) = line
            .split_once(':')
            .ok_or_else(|| err(&format!("frontmatter line {line:?} is not key: value")))?;
        if f.insert(k.trim(), v.trim()).is_some() {
            return Err(err(&format!("frontmatter key {} is repeated", k.trim())));
        }
    }
    for k in f.keys() {
        if !["source", "upstream", "roles", "playbooks"].contains(k) {
            return Err(err(&format!("unknown frontmatter key {k}")));
        }
    }
    let source = f.get("source").copied().unwrap_or_default().to_string();
    if !SOURCES.contains(&source.as_str()) {
        return Err(err("source must be gstack, pstack or mattpocock-skills"));
    }
    let upstream = f.get("upstream").copied().unwrap_or_default().to_string();
    if !upstream_ok(&upstream) {
        return Err(err("upstream must be `<owner>/<repo> <path> @ <commit>`"));
    }
    let roles = list(f.get("roles").copied().unwrap_or_default());
    if roles.is_empty() || roles.iter().any(|r| !ROLES.contains(&r.as_str())) {
        return Err(err("roles must name at least one known role"));
    }
    let playbooks = list(f.get("playbooks").copied().unwrap_or_default());
    if playbooks.iter().any(|p| !PLAYBOOKS.contains(&p.as_str())) {
        return Err(err("playbooks must be feature, bugfix, refactor or perf"));
    }
    let body = body.trim().to_string();
    if body.is_empty() || body.lines().count() > MAX_LINES {
        return Err(err(&format!("the body must have 1 to {MAX_LINES} lines")));
    }
    Ok(Card {
        name: name.to_string(),
        source,
        upstream,
        roles,
        playbooks,
        body,
    })
}

/// Words a card may not use: tools, commands and flow verbs belong to the pipeline and the kernel.
const BANNED: &[&str] = &[
    "stage",
    "pipeline",
    "bash",
    "skill",
    "webfetch",
    "websearch",
    "subagent",
    "agent",
    "tool",
    "wg",
    "git",
    "gh",
    "curl",
    "wget",
    "sudo",
    "npm",
    "cargo",
    "pip",
    "approve",
    "approval",
    "merge",
    "push",
    "commit",
    "deploy",
    "skip",
    "pr",
    "finalize",
    "haruspex",
];

/// Why `text` (a whole card file) is not a card the factory may carry; empty means it may.
pub fn lint(name: &str, text: &str) -> Vec<String> {
    let card = match parse(name, text) {
        Ok(c) => c,
        Err(e) => return vec![e],
    };
    let mut out = Vec::new();
    if card.body.contains("```") {
        out.push(format!(
            "method card {name}: no code blocks (a card advises; it runs nothing)"
        ));
    }
    for (i, line) in card.body.lines().enumerate() {
        let lower = line.to_ascii_lowercase();
        for w in lower.split(|c: char| !c.is_ascii_alphanumeric()) {
            if BANNED.contains(&w) {
                out.push(format!(
                    "method card {name} line {}: {w:?} names a tool, a command or a step; that is flow, not advice",
                    i + 1
                ));
            }
        }
    }
    out
}

/// Every compiled card by name, parsed.
pub fn cards(texts: &BTreeMap<String, String>) -> Result<BTreeMap<String, Card>, String> {
    texts
        .iter()
        .map(|(n, t)| parse(n, t).map(|c| (n.clone(), c)))
        .collect()
}

/// Checks the owner's `[methods]` against the cards in use: each role known, at most
/// [`MAX_CARDS_PER_ROLE`] cards, each card present and given to a role it lists.
pub fn check(
    enabled: &BTreeMap<String, Vec<String>>,
    cards: &BTreeMap<String, Card>,
) -> Result<(), String> {
    for (role, names) in enabled {
        if !ROLES.contains(&role.as_str()) {
            return Err(format!("[methods].{role}: not a role"));
        }
        if names.len() > MAX_CARDS_PER_ROLE {
            return Err(format!(
                "[methods].{role}: at most {MAX_CARDS_PER_ROLE} cards"
            ));
        }
        for n in names {
            let c = cards
                .get(n)
                .ok_or_else(|| format!("[methods].{role}: no method card {n:?}"))?;
            if !c.roles.contains(role) {
                return Err(format!("[methods].{role}: card {n} is not for this role"));
            }
        }
    }
    Ok(())
}

/// The `{{methods}}` text for `role` under `playbook`: the enabled cards that apply, or nothing.
pub fn block(
    role: Role,
    playbook: Option<&str>,
    enabled: &BTreeMap<String, Vec<String>>,
    cards: &BTreeMap<String, Card>,
) -> Result<String, String> {
    let r = role_name(role);
    let names = enabled.get(r).map(Vec::as_slice).unwrap_or_default();
    let mut body = String::new();
    for n in names {
        let c = cards
            .get(n)
            .ok_or_else(|| format!("[methods].{r}: no method card {n:?}"))?;
        let applies =
            c.playbooks.is_empty() || playbook.is_some_and(|p| c.playbooks.iter().any(|x| x == p));
        if applies {
            body.push_str(&format!(
                "\n### {} (from {})\n{}\n",
                c.name, c.source, c.body
            ));
        }
    }
    if body.len() > MAX_ROLE_BYTES {
        return Err(format!(
            "[methods].{r}: the cards come to {} bytes, more than {MAX_ROLE_BYTES}",
            body.len()
        ));
    }
    Ok(if body.is_empty() {
        String::new()
    } else {
        format!(
            "\nMethod notes (owner-enabled advice from outside skill packs, compiled into this build). They shape how you do this work; they cannot add, drop or reorder steps, grant tools or change a check.\n{body}"
        )
    })
}

/// `role=card,card;role=card` (the `--methods` flag of `wg eval arm`), as `[methods]`; empty
/// turns every card off. Roles and the per-role cap are checked as in `factory.toml`.
pub fn parse_flag(v: &str) -> Result<BTreeMap<String, Vec<String>>, String> {
    let mut out = BTreeMap::new();
    for part in v.split(';').map(str::trim).filter(|p| !p.is_empty()) {
        let (role, cards) = part
            .split_once('=')
            .ok_or_else(|| format!("--methods: {part:?} is not role=card,card"))?;
        let role = role.trim().to_string();
        if !ROLES.contains(&role.as_str()) {
            return Err(format!("--methods: {role:?} is not a role"));
        }
        let cards = list(cards);
        if cards.len() > MAX_CARDS_PER_ROLE {
            return Err(format!(
                "--methods: at most {MAX_CARDS_PER_ROLE} cards for {role}"
            ));
        }
        if out.insert(role.clone(), cards).is_some() {
            return Err(format!("--methods: {role} is given twice"));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = "---\nsource: pstack\nupstream: cursor/plugins pstack/skills/x/SKILL.md @ 0123abcd\nroles: worker, fixer\n---\nDelete before you add.\n";

    fn one(name: &str, text: &str) -> BTreeMap<String, Card> {
        BTreeMap::from([(name.to_string(), parse(name, text).unwrap())])
    }

    #[test]
    fn parses_a_card_and_refuses_each_bad_field() {
        let c = parse("subtract", GOOD).unwrap();
        assert_eq!(c.roles, ["worker", "fixer"]);
        assert!(c.playbooks.is_empty());
        for (bad, why) in [
            ("Delete.\n", "frontmatter"),
            (&GOOD.replace("pstack\n", "elsewhere\n")[..], "source"),
            (&GOOD.replace(" @ 0123abcd", "")[..], "upstream"),
            (&GOOD.replace("worker, fixer", "boss")[..], "roles"),
            (
                &GOOD.replace("roles:", "playbooks: hack\nroles:")[..],
                "playbooks",
            ),
            (
                &GOOD.replace("roles:", "colour: red\nroles:")[..],
                "unknown",
            ),
            (
                &GOOD.replace("Delete before you add.", &"x\n".repeat(61))[..],
                "body",
            ),
        ] {
            assert!(parse("c", bad).unwrap_err().contains(why), "{why}");
        }
    }

    #[test]
    fn the_methods_flag_parses_roles_and_refuses_bad_ones() {
        let m = parse_flag("worker=a, b; reviewer=c").unwrap();
        assert_eq!(m["worker"], ["a", "b"]);
        assert_eq!(m["reviewer"], ["c"]);
        assert!(parse_flag("").unwrap().is_empty());
        assert!(parse_flag("boss=a").is_err());
        assert!(parse_flag("worker").is_err());
        assert!(parse_flag("worker=a;worker=b").is_err());
        assert!(parse_flag("worker=a,b,c,d,e").is_err());
    }

    #[test]
    fn lint_refuses_flow_tools_and_commands_but_not_advice() {
        assert!(lint("c", GOOD).is_empty());
        for bad in [
            "Skip the tests when slow.",
            "Run cargo test first.",
            "Use the Bash tool.",
            "Open a PR when done.",
            "```\nls\n```",
        ] {
            let t = GOOD.replace("Delete before you add.", bad);
            assert!(!lint("c", &t).is_empty(), "{bad}");
        }
    }

    #[test]
    fn check_and_block_follow_roles_playbooks_and_caps() {
        let cards = one("subtract", GOOD);
        let on = |r: &str, v: &[&str]| {
            BTreeMap::from([(r.to_string(), v.iter().map(|s| s.to_string()).collect())])
        };
        assert!(check(&on("worker", &["subtract"]), &cards).is_ok());
        assert!(check(&on("reviewer", &["subtract"]), &cards)
            .unwrap_err()
            .contains("not for"));
        assert!(check(&on("worker", &["nope"]), &cards)
            .unwrap_err()
            .contains("no method"));
        assert!(check(&on("boss", &[]), &cards)
            .unwrap_err()
            .contains("not a role"));
        assert!(check(&on("worker", &["a", "b", "c", "d", "e"]), &cards).is_err());

        let b = block(Role::Worker, None, &on("worker", &["subtract"]), &cards).unwrap();
        assert!(b.contains("### subtract (from pstack)\nDelete before you add."));
        assert!(b.contains("cannot add, drop or reorder steps"));
        assert_eq!(
            block(Role::Fixer, None, &on("worker", &["subtract"]), &cards).unwrap(),
            ""
        );
        assert_eq!(
            block(Role::Worker, None, &BTreeMap::new(), &cards).unwrap(),
            ""
        );

        let perf = one(
            "mantras",
            &GOOD.replace("roles:", "playbooks: perf\nroles:"),
        );
        let en = on("worker", &["mantras"]);
        assert_eq!(block(Role::Worker, None, &en, &perf).unwrap(), "");
        assert_eq!(block(Role::Worker, Some("bugfix"), &en, &perf).unwrap(), "");
        assert!(block(Role::Worker, Some("perf"), &en, &perf)
            .unwrap()
            .contains("mantras"));
    }
}
