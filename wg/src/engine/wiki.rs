//! The run's side of knowledge pages (design v2 §7.4, §7.5): the block Read, Challenge and Learn
//! see, Learn's edits checked against the repo, and the commit the written pages are stamped with.

use super::kernel::Kernel;
use super::RunCtx;
use crate::memory_store::Saved;
use serde_json::json;
use std::path::Path;
use wg_factory::api::Learn;

/// At run start: the pages still true of the tree, and a journal entry for each one hidden.
pub fn start(ctx: &RunCtx, k: &mut Kernel, memory_path: &Path) -> Result<(), String> {
    if !ctx.cfg.wiki.knowledge {
        return Ok(());
    }
    let dir = crate::wiki::dir_for(memory_path);
    let (block, hidden) = crate::wiki::knowledge::block(&dir, &ctx.repo, ctx.cfg.wiki.on());
    for (page, why) in hidden {
        ctx.journal
            .append("wiki_hidden", json!({ "page": page, "why": why }))?;
    }
    k.knowledge = block;
    Ok(())
}

fn refuse(ctx: &RunCtx, page: &str, why: &str) -> Result<(), String> {
    ctx.journal
        .append("wiki_edit_refused", json!({ "page": page, "why": why }))
        .map(|_| ())
}

/// After Learn: keeps each edit that checks out against the repo; journals the rest.
pub fn admit(ctx: &RunCtx, k: &mut Kernel, l: &Learn) -> Result<(), String> {
    for e in &l.wiki {
        let admitted = if ctx.cfg.wiki.knowledge {
            crate::wiki::knowledge::admit(&ctx.repo, &ctx.run_id, ctx.cfg.wiki.on(), e)
        } else {
            Err("knowledge pages are off ([wiki].knowledge)".into())
        };
        match admitted {
            Ok(()) => k.wiki_edits.push(e.clone()),
            Err(why) => refuse(ctx, &e.page, &why)?,
        }
    }
    Ok(())
}

/// The commit the pages are checked against. With no commit there is nothing to stamp them with,
/// so the edits are dropped.
pub fn head(ctx: &RunCtx, k: &mut Kernel) -> Result<String, String> {
    if k.wiki_edits.is_empty() {
        return Ok(String::new());
    }
    match crate::git::git(&ctx.repo, &["rev-parse", "HEAD"], &[]) {
        Ok(h) => Ok(h.trim().to_string()),
        Err(e) => {
            for ed in std::mem::take(&mut k.wiki_edits) {
                refuse(ctx, &ed.page, &format!("no HEAD commit: {e}"))?;
            }
            Ok(String::new())
        }
    }
}

/// After the save: what the wiki refused, and what it wrote.
pub fn saved(ctx: &RunCtx, k: &Kernel, saved: &Saved) -> Result<(), String> {
    for (page, why) in &saved.refused {
        refuse(ctx, page, why)?;
    }
    let written: Vec<&str> = k
        .wiki_edits
        .iter()
        .map(|e| e.page.as_str())
        .filter(|p| !saved.refused.iter().any(|(r, _)| r == p))
        .collect();
    if !written.is_empty() {
        ctx.journal
            .append("wiki_written", json!({ "pages": written }))?;
    }
    Ok(())
}
