//! Skill packs (design v2 §6): outside plugins pinned to an exact version in `factory.toml`
//! `[[skill_pack]]`. A pack's `invoke` list names the skills a stage may call; a pack with none is
//! vendored only (its methods come in as cards) and stays turned off in every stage. A kept pack
//! whose installed version is not its pin runs no skill: the kernel removes its `Skill(..)` entries
//! before the call, so the prompt's fallback applies, and journals the drift. It never fails the run
//! and never silently uses the new version.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;

/// One `[[skill_pack]]`.
#[derive(Deserialize, Serialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SkillPack {
    /// The plugin name before the `@`, as Claude Code installs it.
    pub plugin: String,
    /// The exact installed version this factory was reviewed against.
    pub version: String,
    /// Skills (the part after `plugin:`) a stage may call; empty means vendored only.
    #[serde(default)]
    pub invoke: Vec<String>,
}

/// The plugins left on in children by default: Haruspex, Matt Pocock's skills and GateGuard.
pub const DEFAULT_KEEP: &[&str] = &["haruspex", "mattpocock-skills", "ecc"];

fn word(s: &str, max: usize) -> bool {
    (1..=max).contains(&s.len())
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
}

/// Validates the packs: names and versions are plain words, no plugin twice.
pub fn validate(packs: &[SkillPack]) -> Result<(), String> {
    for (i, p) in packs.iter().enumerate() {
        if !word(&p.plugin, 64) {
            return Err(format!("[[skill_pack]] {:?}: not a plugin name", p.plugin));
        }
        if !word(&p.version, 32) {
            return Err(format!(
                "[[skill_pack]] {}: version must be one word",
                p.plugin
            ));
        }
        if let Some(s) = p.invoke.iter().find(|s| !word(s, 64)) {
            return Err(format!(
                "[[skill_pack]] {}: {s:?} is not a skill name",
                p.plugin
            ));
        }
        if packs[..i].iter().any(|q| q.plugin == p.plugin) {
            return Err(format!("[[skill_pack]] {} is listed twice", p.plugin));
        }
    }
    Ok(())
}

/// The plugins kept on in children: the owner's explicit list, else the defaults with every pack
/// that invokes skills added and every vendored-only pack removed.
pub fn keep(explicit: Option<Vec<String>>, packs: &[SkillPack]) -> Vec<String> {
    if let Some(k) = explicit {
        return k;
    }
    let mut k: Vec<String> = DEFAULT_KEEP.iter().map(|s| s.to_string()).collect();
    for p in packs {
        if p.invoke.is_empty() {
            k.retain(|n| *n != p.plugin);
        } else if !k.contains(&p.plugin) {
            k.push(p.plugin.clone());
        }
    }
    k
}

/// Installed plugin versions by name before the `@`, from Claude Code's `installed_plugins.json`:
/// each entry's `version`, else the last part of its `installPath`.
pub fn installed(home: &Path) -> BTreeMap<String, String> {
    let path = home.join(".claude/plugins/installed_plugins.json");
    let Some(v) = std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
    else {
        return BTreeMap::new();
    };
    let map = v.get("plugins").unwrap_or(&v);
    let mut out = BTreeMap::new();
    for (full, entries) in map.as_object().into_iter().flatten() {
        let name = full.split('@').next().unwrap_or("").to_string();
        let e = entries
            .as_array()
            .and_then(|a| a.first())
            .unwrap_or(entries);
        let version = e["version"].as_str().map(str::to_string).or_else(|| {
            e["installPath"]
                .as_str()
                .and_then(|p| p.trim_end_matches('/').rsplit('/').next())
                .map(str::to_string)
        });
        if let Some(v) = version {
            out.insert(name, v);
        }
    }
    out
}

/// A kept pack whose installed version is not its pin.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Drift {
    pub plugin: String,
    pub pinned: String,
    /// `None` when the plugin is not installed at all.
    pub installed: Option<String>,
}

/// Every pack that invokes skills and is not installed at its pin.
pub fn drift(packs: &[SkillPack], installed: &BTreeMap<String, String>) -> Vec<Drift> {
    packs
        .iter()
        .filter(|p| !p.invoke.is_empty())
        .filter(|p| installed.get(&p.plugin) != Some(&p.version))
        .map(|p| Drift {
            plugin: p.plugin.clone(),
            pinned: p.version.clone(),
            installed: installed.get(&p.plugin).cloned(),
        })
        .collect()
}

/// Whether a stage may call `skill` (`plugin:name`): a plugin with no pack is unaffected; a pinned
/// one only for a skill it invokes and only while it has not drifted.
pub fn allowed(skill: &str, packs: &[SkillPack], drifted: &[Drift]) -> bool {
    let (plugin, name) = skill.split_once(':').unwrap_or((skill, ""));
    match packs.iter().find(|p| p.plugin == plugin) {
        None => true,
        Some(p) => {
            !drifted.iter().any(|d| d.plugin == plugin) && p.invoke.iter().any(|s| s == name)
        }
    }
}

/// Removes from `allowed` (permission entries) and `skills` (guard manifest) every skill the packs
/// do not allow; returns the removed skill names.
pub fn filter(
    allowed_entries: &mut Vec<String>,
    skills: &mut Vec<String>,
    packs: &[SkillPack],
    drifted: &[Drift],
) -> Vec<String> {
    let mut removed: Vec<String> = skills
        .iter()
        .filter(|s| !allowed(s, packs, drifted))
        .cloned()
        .collect();
    skills.retain(|s| allowed(s, packs, drifted));
    allowed_entries.retain(
        |e| match e.strip_prefix("Skill(").and_then(|r| r.strip_suffix(')')) {
            Some(s) if !allowed(s, packs, drifted) => {
                if !removed.iter().any(|x| x == s) {
                    removed.push(s.to_string());
                }
                false
            }
            _ => true,
        },
    );
    removed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pack(plugin: &str, version: &str, invoke: &[&str]) -> SkillPack {
        SkillPack {
            plugin: plugin.into(),
            version: version.into(),
            invoke: invoke.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn validate_refuses_bad_names_versions_and_repeats() {
        assert!(validate(&[pack("mattpocock-skills", "1.3.1", &["tdd"])]).is_ok());
        assert!(validate(&[pack("a b", "1", &[])]).is_err());
        assert!(validate(&[pack("a", "1 2", &[])]).is_err());
        assert!(validate(&[pack("a", "1", &["x;y"])]).is_err());
        assert!(validate(&[pack("a", "1", &[]), pack("a", "2", &[])])
            .unwrap_err()
            .contains("twice"));
    }

    #[test]
    fn keep_adds_invoking_packs_and_drops_vendored_ones_unless_the_owner_chose() {
        let packs = [
            pack("research-pack", "1", &["dig"]),
            pack("mattpocock-skills", "1.3.1", &[]),
        ];
        assert_eq!(keep(None, &packs), ["haruspex", "ecc", "research-pack"]);
        assert_eq!(keep(None, &[]), DEFAULT_KEEP);
        assert_eq!(keep(Some(vec!["x".into()]), &packs), ["x"]);
    }

    #[test]
    fn installed_reads_versions_or_install_paths() {
        let home = std::env::temp_dir().join(format!("wg-packs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        assert!(installed(&home).is_empty(), "no file, no versions");
        std::fs::create_dir_all(home.join(".claude/plugins")).unwrap();
        std::fs::write(
            home.join(".claude/plugins/installed_plugins.json"),
            r#"{"version":2,"plugins":{
                "mattpocock-skills@claude-plugins-official":[{"version":"1.3.1"}],
                "pstack@cursor-plugins":[{"installPath":"/h/.claude/plugins/cache/cursor-plugins/pstack/0.15.51/"}],
                "odd@x":[{}]}}"#,
        )
        .unwrap();
        let v = installed(&home);
        assert_eq!(v["mattpocock-skills"], "1.3.1");
        assert_eq!(v["pstack"], "0.15.51");
        assert!(!v.contains_key("odd"));
    }

    #[test]
    fn drift_removes_a_packs_skills_and_unlisted_skills_are_never_allowed() {
        let packs = [pack(
            "mattpocock-skills",
            "1.3.1",
            &["tdd", "diagnosing-bugs"],
        )];
        let at = BTreeMap::from([("mattpocock-skills".to_string(), "1.3.1".to_string())]);
        assert!(drift(&packs, &at).is_empty());
        assert!(allowed("mattpocock-skills:tdd", &packs, &[]));
        assert!(
            !allowed("mattpocock-skills:code-review", &packs, &[]),
            "not invoked"
        );
        assert!(
            allowed("haruspex:haruspex", &packs, &[]),
            "no pack, unaffected"
        );

        let newer = BTreeMap::from([("mattpocock-skills".to_string(), "1.4.0".to_string())]);
        let d = drift(&packs, &newer);
        assert_eq!(d[0].installed.as_deref(), Some("1.4.0"));
        assert_eq!(drift(&packs, &BTreeMap::new())[0].installed, None);

        let mut entries = vec![
            "Read".to_string(),
            "Skill(mattpocock-skills:tdd)".to_string(),
            "Skill(haruspex:haruspex)".to_string(),
        ];
        let mut skills = vec![
            "mattpocock-skills:tdd".to_string(),
            "haruspex:haruspex".to_string(),
        ];
        let removed = filter(&mut entries, &mut skills, &packs, &d);
        assert_eq!(removed, ["mattpocock-skills:tdd"]);
        assert_eq!(entries, ["Read", "Skill(haruspex:haruspex)"]);
        assert_eq!(skills, ["haruspex:haruspex"]);
    }
}
