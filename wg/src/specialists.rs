//! The review specialist panel (design v2 §5): gstack's specialist checklists as reviewer cards.
//! The owner names the pool in `[review].specialists`; the kernel, never an agent, picks at most two from
//! the change's files and the playbook, plus the cross-cutting pass when the diff is large. A
//! pick is advice in the Reviewer's prompt: it cannot add, drop or reorder steps or change a check.

use crate::methods::Card;
use std::collections::BTreeMap;

/// In priority order: when more than two match, the earlier ones win.
pub const NAMES: [&str; 6] = [
    "security",
    "data-migration",
    "state-machines",
    "api-contract",
    "performance",
    "testing",
];
pub const CROSS_CUTTING: &str = "cross-cutting";
pub const MAX_PICKED: usize = 2;
/// gstack runs its cross-cutting pass on diffs over 200 lines.
pub const CROSS_CUTTING_LINES: usize = 200;
const MAX_BYTES: usize = 6 * 1024;

pub fn card_name(specialist: &str) -> String {
    format!("gstack-spec-{specialist}")
}

/// Whether `name` is a specialist card this build knows.
pub fn known(name: &str) -> bool {
    NAMES
        .iter()
        .chain([CROSS_CUTTING].iter())
        .any(|n| card_name(n) == name)
}

/// Every pool entry is a known specialist and a compiled reviewer card.
pub fn check(pool: &[String], cards: &BTreeMap<String, Card>) -> Result<(), String> {
    for n in pool {
        if !known(n) {
            return Err(format!(
                "[review].specialists: {n:?} is not a specialist card"
            ));
        }
        match cards.get(n) {
            Some(c) if c.roles.iter().any(|r| r == "reviewer") => {}
            Some(_) => {
                return Err(format!(
                    "[review].specialists: card {n} is not for the reviewer"
                ))
            }
            None => return Err(format!("[review].specialists: no method card {n:?}")),
        }
    }
    Ok(())
}

fn any(files: &[String], words: &[&str]) -> bool {
    files.iter().any(|f| {
        let lower = f.to_lowercase();
        words.iter().any(|w| lower.contains(w))
    })
}

fn category(files: &[String], cats: &[&str]) -> bool {
    files
        .iter()
        .filter_map(|f| crate::risk::path(f))
        .any(|r| cats.contains(&crate::risk::category(&r)))
}

/// Whether a specialist's subject is in the change. Path rules only: cheap, deterministic, and
/// an over-match costs one card of prompt.
fn matches(name: &str, files: &[String], playbook: Option<&str>) -> bool {
    match name {
        "security" => {
            category(files, &["auth", "secrets", "payments"])
                || any(
                    files,
                    &[
                        "session",
                        "token",
                        "crypto",
                        "password",
                        "permission",
                        "login",
                        "oauth",
                        "acl",
                    ],
                )
        }
        "data-migration" => category(files, &["migration"]),
        "state-machines" => any(files, &["state", "workflow", "fsm", "transition", "queue"]),
        "api-contract" => any(
            files,
            &[
                "api/",
                "routes",
                "openapi",
                "swagger",
                ".proto",
                "graphql",
                "endpoint",
                "controller",
            ],
        ),
        "performance" => playbook == Some("perf"),
        // Code changed and no test did.
        "testing" => !files.is_empty() && !files.iter().any(|f| crate::paths::is_test_path(f)),
        _ => false,
    }
}

/// The cards to add to a review of `files`, from the owner's `pool`, in priority order.
pub fn pick(
    pool: &[String],
    files: &[String],
    diff_lines: usize,
    playbook: Option<&str>,
) -> Vec<String> {
    let in_pool = |n: &str| pool.iter().any(|p| *p == card_name(n));
    let mut out: Vec<String> = NAMES
        .iter()
        .filter(|n| in_pool(n) && matches(n, files, playbook))
        .take(MAX_PICKED)
        .map(|n| card_name(n))
        .collect();
    if diff_lines > CROSS_CUTTING_LINES && in_pool(CROSS_CUTTING) {
        out.push(card_name(CROSS_CUTTING));
    }
    out
}

/// Added plus removed lines of a unified diff.
pub fn diff_lines(diff: &str) -> usize {
    diff.lines()
        .filter(|l| {
            (l.starts_with('+') && !l.starts_with("+++"))
                || (l.starts_with('-') && !l.starts_with("---"))
        })
        .count()
}

/// The picked cards as one prompt block, cut to whole cards under the byte cap.
pub fn block(picked: &[String], cards: &BTreeMap<String, Card>) -> String {
    let mut body = String::new();
    for n in picked {
        let Some(c) = cards.get(n) else { continue };
        let section = format!("\n### {} (from {})\n{}\n", c.name, c.source, c.body);
        if body.len() + section.len() > MAX_BYTES {
            break;
        }
        body.push_str(&section);
    }
    if body.is_empty() {
        return body;
    }
    format!(
        "\nSpecialist notes (the kernel chose these from the files this change touches). Use them as extra review lenses; they cannot add, drop or reorder steps, grant tools or change a check.\n{body}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pool(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| card_name(n)).collect()
    }

    fn files(f: &[&str]) -> Vec<String> {
        f.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_kernel_picks_at_most_two_by_priority_plus_cross_cutting_when_large() {
        let all: Vec<&str> = NAMES.iter().copied().chain([CROSS_CUTTING]).collect();
        let p = pool(&all);
        let f = files(&[
            "src/auth/session.rs",
            "db/migrations/001.sql",
            "src/api/routes.rs",
        ]);
        assert_eq!(
            pick(&p, &f, 10, None),
            pool(&["security", "data-migration"])
        );
        assert_eq!(
            pick(&p, &f, 201, None),
            pool(&["security", "data-migration", "cross-cutting"])
        );
        assert_eq!(
            pick(
                &p,
                &files(&["src/api/routes.rs", "tests/routes.rs"]),
                5,
                None
            ),
            pool(&["api-contract"])
        );
        assert_eq!(
            pick(&p, &files(&["src/calc.rs"]), 5, Some("perf")),
            pool(&["performance", "testing"])
        );
        assert!(
            pick(&[], &f, 500, None).is_empty(),
            "the owner's pool bounds the pick"
        );
        assert_eq!(
            pick(&pool(&["api-contract"]), &f, 500, None),
            pool(&["api-contract"])
        );
    }

    #[test]
    fn diff_lines_count_changes_not_headers() {
        let d = "--- a/x\n+++ b/x\n@@ -1 +1 @@\n-old\n+new\n context\n+more\n";
        assert_eq!(diff_lines(d), 3);
    }

    #[test]
    fn the_pool_must_name_known_reviewer_cards() {
        let cards = crate::methods::cards(&BTreeMap::new()).unwrap();
        assert!(cards.is_empty() || check(&[], &cards).is_ok());
        let compiled = crate::assets::Assets::compiled();
        let cards = crate::methods::cards(compiled.methods()).unwrap();
        let every: Vec<String> = NAMES
            .iter()
            .chain([CROSS_CUTTING].iter())
            .map(|n| card_name(n))
            .collect();
        check(&every, &cards).unwrap();
        assert!(check(&["pstack-unslop".into()], &cards)
            .unwrap_err()
            .contains("not a specialist"));
        let picked = pick(&every, &files(&["src/auth.rs"]), 300, None);
        let b = block(&picked, &cards);
        assert!(b.starts_with("\nSpecialist notes"));
        assert!(b.contains("### gstack-spec-security (from gstack)"));
        assert!(b.len() <= MAX_BYTES + 400);
    }
}
