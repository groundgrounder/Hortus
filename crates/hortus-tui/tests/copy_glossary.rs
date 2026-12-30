// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn parse_key_variants(i18n_src: &str) -> Vec<String> {
    let start = i18n_src
        .find("pub enum Key {")
        .expect("pub enum Key declaration");
    let body_start = start + "pub enum Key {".len();
    let body_end = i18n_src[body_start..].find('}').expect("closing brace") + body_start;
    i18n_src[body_start..body_end]
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("//"))
        .map(|l| l.trim_end_matches(',').trim().to_owned())
        .collect()
}

fn parse_quoted_str(s: &str) -> Option<String> {
    let mut s = s.trim_start();
    if let Some(after_brace) = s.strip_prefix('{') {
        s = after_brace.trim_start();
    }
    let rest = s.strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = rest.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'r' => out.push('\r'),
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                other => {
                    out.push('\\');
                    out.push(other);
                }
            },
            c => out.push(c),
        }
    }
    None
}

fn parse_tr_entries(i18n_src: &str) -> (BTreeMap<String, String>, BTreeMap<String, String>) {
    let fn_start = i18n_src
        .find("pub fn tr(lang: Lang, key: Key)")
        .expect("pub fn tr");
    let match_start = i18n_src[fn_start..].find("match (lang, key)").unwrap() + fn_start;
    let fn_end = i18n_src[match_start..]
        .find("\npub fn ")
        .map_or(i18n_src.len(), |off| match_start + off);
    let body = &i18n_src[match_start..fn_end];

    let mut en = BTreeMap::new();
    let mut zh = BTreeMap::new();
    let mut pos = 0;
    while let Some(rel) = body[pos..].find("(Lang::") {
        let arm_start = pos + rel;
        let Some(arrow_rel) = body[arm_start..].find("=>") else {
            break;
        };
        let header = &body[arm_start..arm_start + arrow_rel];
        let val_start = arm_start + arrow_rel + 2;
        let val = parse_quoted_str(&body[val_start..])
            .unwrap_or_else(|| panic!("failed to parse string literal for {header}"));

        let is_en = header.contains("Lang::En");
        let is_zh = header.contains("Lang::Zh");
        let key_part = header
            .split("Key::")
            .nth(1)
            .unwrap_or_else(|| panic!("missing Key:: in {header}"));
        let key_name: String = key_part
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        if is_en {
            assert!(
                en.insert(key_name.clone(), val.clone()).is_none(),
                "duplicate En key {key_name}"
            );
        } else if is_zh {
            assert!(
                zh.insert(key_name.clone(), val.clone()).is_none(),
                "duplicate Zh key {key_name}"
            );
        }
        pos = val_start + 1;
    }
    (en, zh)
}

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect_rs_files(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}

fn contains_term(haystack: &str, term: &str) -> bool {
    if term.is_empty() {
        return false;
    }
    if term.is_ascii()
        && term
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == ' ' || c == '_')
    {
        let h_lower = haystack.to_ascii_lowercase();
        let t_lower = term.to_ascii_lowercase();
        let mut from = 0;
        while let Some(rel) = h_lower[from..].find(&t_lower) {
            let start = from + rel;
            let end = start + t_lower.len();
            let left_ok = start == 0 || !h_lower.as_bytes()[start - 1].is_ascii_alphanumeric();
            let right_ok = end == h_lower.len() || !h_lower.as_bytes()[end].is_ascii_alphanumeric();
            if left_ok && right_ok {
                return true;
            }
            from = start + 1;
        }
        false
    } else {
        haystack.contains(term)
    }
}

fn str_list(v: &Value, field: &str) -> Vec<String> {
    v.get(field)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

fn map_values_list(v: &Value, field: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if let Some(obj) = v.get(field).and_then(Value::as_object) {
        for (preferred, banned) in obj {
            for item in banned.as_array().into_iter().flatten() {
                if let Some(b) = item.as_str() {
                    out.push((preferred.clone(), b.to_owned()));
                }
            }
        }
    }
    out
}

#[test]
fn tui_i18n_conforms_to_copy_glossary_and_has_no_dead_keys() {
    let root = repo_root();
    let glossary_text = fs::read_to_string(root.join("tools/copy-glossary.json")).unwrap();
    let glossary: Value = serde_json::from_str(&glossary_text).unwrap();
    let i18n_path = root.join("crates/hortus-tui/src/i18n.rs");
    let i18n_src = fs::read_to_string(&i18n_path).unwrap();

    let variants = parse_key_variants(&i18n_src);
    let (en_map, zh_map) = parse_tr_entries(&i18n_src);
    assert!(
        !variants.is_empty(),
        "must parse at least one Key variant from i18n.rs"
    );
    assert_eq!(en_map.len(), variants.len(), "every Key must have En copy");
    assert_eq!(zh_map.len(), variants.len(), "every Key must have Zh copy");

    let key_allowlists: BTreeSet<String> = glossary
        .get("key_allowlists")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .map(|(k, _)| k.clone())
        .collect();
    let single_point_allowlist: BTreeSet<String> = glossary
        .get("single_point_allowlist")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .map(|(k, _)| k.clone())
        .collect();

    let forbidden = str_list(&glossary, "forbidden");
    let ui_forbidden_zh = str_list(&glossary, "ui_forbidden_zh");
    let ui_forbidden_en = str_list(&glossary, "ui_forbidden_en");
    let forbidden_directions = str_list(&glossary, "forbidden_directions");
    let single_point_patterns = str_list(&glossary, "single_point_label_patterns");
    let single_point_suffixes = str_list(&glossary, "single_point_key_suffixes");
    let preferred_banned = map_values_list(&glossary, "preferred");
    let ui_preferred_zh_banned = map_values_list(&glossary, "ui_preferred_zh");

    let mut violations = Vec::new();
    for key in &variants {
        let en = &en_map[key];
        let zh = &zh_map[key];
        let allowlisted = key_allowlists.contains(key);

        if !allowlisted {
            for term in &forbidden {
                if contains_term(zh, term) {
                    violations.push(format!(
                        "Key::{key} (zh) contains forbidden term {term:?}: {zh:?}"
                    ));
                }
                if contains_term(en, term) {
                    violations.push(format!(
                        "Key::{key} (en) contains forbidden term {term:?}: {en:?}"
                    ));
                }
            }
            for term in &ui_forbidden_zh {
                if contains_term(zh, term) {
                    violations.push(format!(
                        "Key::{key} (zh) contains ui_forbidden_zh {term:?}: {zh:?}"
                    ));
                }
            }
            for term in &ui_forbidden_en {
                if contains_term(en, term) {
                    violations.push(format!(
                        "Key::{key} (en) contains ui_forbidden_en {term:?}: {en:?}"
                    ));
                }
            }
            for (pref, banned) in preferred_banned.iter().chain(&ui_preferred_zh_banned) {
                if contains_term(zh, banned) {
                    violations.push(format!(
                        "Key::{key} (zh) uses banned term {banned:?} (prefer {pref:?}): {zh:?}"
                    ));
                }
            }
            for dir in &forbidden_directions {
                if zh.contains(dir) {
                    violations.push(format!(
                        "Key::{key} (zh) contains forbidden direction {dir:?}: {zh:?}"
                    ));
                }
            }
        }

        if !allowlisted
            && !single_point_allowlist.contains(key)
            && single_point_suffixes.iter().any(|s| key.ends_with(s))
        {
            for pat in &single_point_patterns {
                if zh.contains(pat) {
                    violations.push(format!(
                        "Key::{key} (zh) violates single-point label rule {pat:?}: {zh:?}"
                    ));
                }
                if en.contains(pat) {
                    violations.push(format!(
                        "Key::{key} (en) violates single-point label rule {pat:?}: {en:?}"
                    ));
                }
            }
        }

        for (lang_name, val) in [("en", en), ("zh", zh)] {
            if val.contains("...") {
                violations.push(format!(
                    "Key::{key} ({lang_name}) uses ASCII '...' instead of '…': {val:?}"
                ));
            }
            if val.contains("……") {
                violations.push(format!(
                    "Key::{key} ({lang_name}) uses doubled '……' instead of '…': {val:?}"
                ));
            }
            if val.contains("KiB") || val.contains("MiB") || val.contains('磅') {
                violations.push(format!(
                    "Key::{key} ({lang_name}) uses non-standard unit: {val:?}"
                ));
            }
        }

        if zh.contains('"') {
            violations.push(format!(
                "Key::{key} (zh) uses straight double quotes instead of curly quotes: {zh:?}"
            ));
        }

        if key == "DiagramViewerHint" && (en.contains(" / ") || zh.contains(" / ")) {
            violations.push(format!("Key::{key} must not contain ' / '"));
        }

        if (key.starts_with("Status")
            || key.starts_with("AgentErr")
            || matches!(
                key.as_str(),
                "AgentReadyNote"
                    | "AgentMissingApiKey"
                    | "AgentSnapshotRequired"
                    | "AgentTurnCancelled"
            ))
            && (en.ends_with('.') || zh.ends_with('。'))
        {
            violations.push(format!(
                "Key::{key} short status hint must not end with trailing period: en={en:?} zh={zh:?}"
            ));
        }
    }

    // Ensure zero dead Key::* variants anywhere in crates/hortus-tui/src/.
    let mut rs_files = Vec::new();
    collect_rs_files(&root.join("crates/hortus-tui/src"), &mut rs_files);
    let mut other_sources = String::new();
    for path in rs_files {
        if path == i18n_path {
            continue;
        }
        other_sources.push_str(&fs::read_to_string(&path).unwrap());
        other_sources.push('\n');
    }
    let i18n_tail_start = i18n_src
        .find("pub fn format_agent_role")
        .expect("format helpers after tr");
    other_sources.push_str(&i18n_src[i18n_tail_start..]);

    for key in &variants {
        let needle = format!("Key::{key}");
        let used = other_sources.match_indices(&needle).any(|(idx, _)| {
            let after = other_sources[idx + needle.len()..].chars().next();
            !after.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
        });
        if !used {
            violations.push(format!("dead Key variant unused in src/: Key::{key}"));
        }
    }

    assert!(
        violations.is_empty(),
        "copy-glossary / i18n violations:\n{}",
        violations.join("\n")
    );
}
