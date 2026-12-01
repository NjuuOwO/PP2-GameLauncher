//! Files the game update must never check or replace (e.g. a patched `GamePC.cpr` or a custom
//! `d3d9.dll`). Stored per game folder in `Documents/Project-Paradise 2/update_exclusions.json`
//! – deliberately not in `dbData.db`, which the C# launcher rewrites without unknown keys.

use crate::constants::DOCUMENTS_FOLDER;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

type Store = BTreeMap<String, Vec<String>>;

fn file() -> PathBuf {
    DOCUMENTS_FOLDER.join("update_exclusions.json")
}

fn load() -> Store {
    let Ok(bytes) = std::fs::read(file()) else { return Store::default() };
    serde_json::from_slice(&bytes).unwrap_or_else(|e| {
        crate::error!("update_exclusions.json is not valid JSON ({e}), ignoring it");
        Store::default()
    })
}

fn save(s: &Store) {
    let _ = std::fs::create_dir_all(&*DOCUMENTS_FOLDER);
    if let Err(e) = std::fs::write(file(), crate::jsonx::to_pretty(s)) {
        crate::error!("Failed to save update exclusions: {e}");
    }
}

fn key(gamedir: &str) -> String {
    gamedir.trim_end_matches(['/', '\\']).replace('/', "\\").to_lowercase()
}

/// `Euro\Bnk\x.bnk` / `/Euro/Bnk/x.bnk` → `Euro/Bnk/x.bnk`
pub fn normalize(pattern: &str) -> String {
    pattern.trim().replace('\\', "/").trim_start_matches('/').to_string()
}

pub fn list(gamedir: &str) -> Vec<String> {
    load().remove(&key(gamedir)).unwrap_or_default()
}

pub fn add(gamedir: &str, pattern: &str) -> bool {
    let p = normalize(pattern);
    if p.is_empty() || gamedir.is_empty() {
        return false;
    }
    let mut s = load();
    let v = s.entry(key(gamedir)).or_default();
    if v.iter().any(|x| x.eq_ignore_ascii_case(&p)) {
        return false;
    }
    v.push(p);
    save(&s);
    true
}

pub fn remove(gamedir: &str, pattern: &str) {
    let mut s = load();
    if let Some(v) = s.get_mut(&key(gamedir)) {
        v.retain(|x| x != pattern);
        if v.is_empty() {
            s.remove(&key(gamedir));
        }
    }
    save(&s);
}

/// Relative path of `file` inside `gamedir`, if it is inside.
pub fn relative_to(gamedir: &str, file: &Path) -> Option<String> {
    let rel = file.strip_prefix(gamedir).ok()?;
    Some(normalize(&rel.to_string_lossy()))
}

/// Case-insensitive glob: `*` = any characters, `?` = one character.
pub fn glob(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let t: Vec<char> = text.to_lowercase().chars().collect();
    let (mut pi, mut ti, mut star, mut mark) = (0, 0, None, 0);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// Does `rel` (path relative to the game folder) match one of the patterns?
/// A pattern without '/' is matched against the file name in every folder.
pub fn is_excluded(patterns: &[String], rel: &str) -> bool {
    let rel = normalize(rel);
    let name = rel.rsplit('/').next().unwrap_or(&rel);
    patterns.iter().any(|p| if p.contains('/') { glob(p, &rel) } else { glob(p, name) })
}
