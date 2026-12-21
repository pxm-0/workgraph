//! `wg doctor [--live]`: whether this Mac can run the factory.

use super::args::parse;
use crate::claude::providers::Kind;
use crate::state_dirs::Dirs;
use serde_json::{json, Value};
use std::path::Path;

pub fn doctor(args: &[String]) -> Result<Value, String> {
    let a = parse(args, &["live"])?;
    a.only(&["live"])?;
    let dirs = Dirs::from_env()?;
    let mut checks: Vec<Value> = Vec::new();
    let mut add = |name: &str, ok: bool, level: &str, detail: String| {
        checks.push(json!({ "check": name, "ok": ok, "level": level, "detail": detail }));
    };
    let cfg = match super::run::load_config(&dirs) {
        Ok(c) => {
            add(
                "factory.toml",
                true,
                "error",
                dirs.config().display().to_string(),
            );
            Some(c)
        }
        Err(e) => {
            add("factory.toml", false, "error", e);
            None
        }
    };
    let api_key_set = std::env::var_os("ANTHROPIC_API_KEY").is_some();
    add(
        "ANTHROPIC_API_KEY",
        !api_key_set,
        "warning",
        if api_key_set {
            "set in wg's environment; it is ignored and never reaches a child".into()
        } else {
            "not set".into()
        },
    );
    if let Some(cfg) = &cfg {
        add(
            "claude",
            Path::new(&cfg.claude_bin).exists(),
            "error",
            cfg.claude_bin.clone(),
        );
        let pinned = match &cfg.haruspex {
            None => Err("no [haruspex] pin: wg config pin-haruspex --cli <abs>".to_string()),
            Some(p) => crate::haruspex::cli::sha256_file(Path::new(&p.cli)).and_then(|h| {
                if h == p.sha256 {
                    Ok(p.cli.clone())
                } else {
                    Err(format!("{} no longer matches its pin", p.cli))
                }
            }),
        };
        match pinned {
            Ok(d) => add("haruspex pin", true, "error", d),
            Err(e) => add("haruspex pin", false, "error", e),
        }
        match crate::pipelines::load(crate::assets::DEV_PIPELINE, cfg.max_calls_per_task) {
            Ok(_) => add(
                "dev pipeline",
                true,
                "error",
                format!("fits {} calls", cfg.max_calls_per_task),
            ),
            Err(e) => add("dev pipeline", false, "error", e),
        }
        // The load check per repo (design §5.2): each chain's worst case must fit the call cap.
        let assets = crate::assets::Assets::compiled();
        for r in &cfg.repos {
            let release = vec!["release".to_string()];
            let lines = std::iter::once(&r.pipelines).chain(r.release.then_some(&release));
            for names in lines {
                let view = crate::pipelines::RepoView::of(r);
                match crate::pipelines::chain(&assets, names, &view, cfg.max_calls_per_task) {
                    Ok(c) => add(
                        &format!("chain {} {}", r.name, names.join("+")),
                        true,
                        "error",
                        format!(
                            "worst case {} of {} calls",
                            crate::pipelines::worst_case(&c),
                            cfg.max_calls_per_task
                        ),
                    ),
                    Err(e) => add(
                        &format!("chain {} {}", r.name, names.join("+")),
                        false,
                        "error",
                        e,
                    ),
                }
            }
        }
        for (name, ok, level, detail) in packs_and_methods(cfg, &dirs.home, &assets) {
            add(&name, ok, level, detail);
        }
        for p in &cfg.auth.providers {
            let note = match (&p.kind, &p.keychain_service) {
                (Kind::Gateway { .. }, _) => {
                    Some("gateway profiles are unconfirmed (ADR-001 §9); expect Invalid calls")
                }
                (_, Some(_)) => Some("key-bearing profiles wait on child isolation (issue #9)"),
                _ => None,
            };
            if let Some(n) = note {
                add(&format!("provider {}", p.id), false, "warning", n.into());
            }
        }
        if a.on("live") {
            match super::live::probe(cfg, &dirs) {
                Ok(d) => add("live call", true, "error", d),
                Err(e) => add("live call", false, "error", e),
            }
        }
    }
    let ok = checks
        .iter()
        .all(|c| c["ok"] == true || c["level"] == "warning");
    Ok(json!({ "ok": ok, "checks": checks }))
}

/// One line per skill pack (pinned against installed, and the cards that cite it) and one for the
/// owner's `[methods]` (design v2 §6, §8). A drifted pack is a warning (its stages run without it);
/// a bad `[methods]` is an error (every stage with a card would be refused).
fn packs_and_methods(
    cfg: &crate::config::Config,
    home: &Path,
    assets: &crate::assets::Assets,
) -> Vec<(String, bool, &'static str, String)> {
    let installed = crate::packs::installed(home);
    let cards = crate::methods::cards(assets.methods());
    let mut out = Vec::new();
    for p in &cfg.skill_packs {
        let have = installed.get(&p.plugin);
        let cited: Vec<&str> = cards
            .iter()
            .flat_map(|c| c.values())
            .filter(|c| c.source == p.plugin)
            .map(|c| c.name.as_str())
            .collect();
        let mode = if p.invoke.is_empty() {
            "vendored only, off in stages".to_string()
        } else {
            format!("invokes {}", p.invoke.join(", "))
        };
        let ok = p.invoke.is_empty() || have == Some(&p.version);
        out.push((
            format!("skill pack {}", p.plugin),
            ok,
            "warning",
            format!(
                "pinned {}, installed {}; {mode}; cards: {}",
                p.version,
                have.map(String::as_str).unwrap_or("none"),
                if cited.is_empty() {
                    "none".into()
                } else {
                    cited.join(", ")
                }
            ),
        ));
    }
    let methods = cards.and_then(|c| {
        crate::methods::check(&cfg.methods, &c)?;
        crate::specialists::check(&cfg.specialists, &c)
    });
    out.push(match methods {
        Ok(()) => (
            "methods".into(),
            true,
            "error",
            format!(
                "{} roles with cards on, {} review specialists in the pool",
                cfg.methods.len(),
                cfg.specialists.len()
            ),
        ),
        Err(e) => ("methods".into(), false, "error", e),
    });
    out
}
