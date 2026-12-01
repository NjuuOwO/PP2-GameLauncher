//! Translations (port of `Lang/Lang.cs`). The string tables were converted 1:1 to `assets/lang.json`.

use serde::Deserialize;
use std::sync::LazyLock;

#[derive(Deserialize)]
struct Language {
    name: String,
    text: Vec<String>,
    tooltip: Vec<String>,
    about: String,
}

#[derive(Deserialize)]
struct LangFile {
    languages: Vec<Language>,
}

static LANG: LazyLock<LangFile> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../assets/lang.json")).expect("embedded lang.json is valid")
});

pub const DEBUG_LANG: usize = 16;

/// Display names for the language selector, index == `LangId`.
pub const DISPLAY_NAMES: &[&str] = &[
    "Deutsch",
    "English",
    "Čeština",
    "Español",
    "Français",
    "Bahasa Indonesia",
    "Italiano",
    "Lietuvių",
    "Polski",
    "Русский",
    "Português (Brasil)",
    "English (UK)",
    "Nederlands",
    "Română",
    "Türkçe",
    "中文",
    "Debug",
];

fn lang_id() -> usize {
    crate::db::get(|d| d.Usersettings.LangId).max(0) as usize
}

fn lookup(id: usize, tooltip: bool) -> String {
    let lid = lang_id();
    if lid == DEBUG_LANG {
        return format!("{id} | {lid}");
    }
    let langs = &LANG.languages;
    fn pick(l: &Language, tooltip: bool) -> &Vec<String> {
        if tooltip {
            &l.tooltip
        } else {
            &l.text
        }
    }
    let table = |l: &'static Language| pick(l, tooltip);
    let found = langs
        .get(lid)
        .and_then(|l| table(l).get(id))
        .or_else(|| table(&langs[1]).get(id)) // English fallback
        .cloned();
    match found {
        Some(s) if !s.is_empty() => {
            // U+25C4 is not in the bundled fonts; U+25C0 is.
            let s = s.replace('◄', "◀");
            if crate::args::get().debug_ui {
                format!("{s} [ {id} | {lid} ]")
            } else {
                s
            }
        }
        _ => {
            crate::error!("Missing Translation Text: {id} Lang: {lid}");
            format!("Missing Translation, {id}:{lid}")
        }
    }
}

/// `Lang.GetText(id)`
pub fn t(id: usize) -> String {
    lookup(id, false)
}

/// `Lang.GetTooltipText(id)`
pub fn tip(id: usize) -> String {
    lookup(id, true)
}

pub fn about() -> String {
    let lid = lang_id();
    LANG.languages
        .get(lid)
        .map(|l| l.about.clone())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| LANG.languages[1].about.clone())
}

#[allow(dead_code)]
pub fn name(lid: usize) -> &'static str {
    LANG.languages.get(lid).map(|l| l.name.as_str()).unwrap_or("Debug")
}

/// "5 minut temu" / "5 minutes ago" / "vor 5 Minuten" (other languages use English).
pub fn ago(secs: u64) -> String {
    ago_in(secs, lang_id())
}

pub fn ago_in(secs: u64, lid: usize) -> String {
    if secs < 5 {
        return t(155);
    }
    let (n, unit) = if secs < 60 {
        (secs, 0)
    } else if secs < 3600 {
        (secs / 60, 1)
    } else {
        (secs / 3600, 2)
    };
    match lid {
        8 => {
            // Polish: 1 → "sekundę", 2-4 (not 12-14) → "sekundy", else "sekund"
            let forms = [["sekundę", "sekundy", "sekund"], ["minutę", "minuty", "minut"], ["godzinę", "godziny", "godzin"]][unit];
            let f = if n == 1 {
                forms[0]
            } else if (2..=4).contains(&(n % 10)) && !(12..=14).contains(&(n % 100)) {
                forms[1]
            } else {
                forms[2]
            };
            format!("{n} {f} temu")
        }
        0 => {
            let forms = [["Sekunde", "Sekunden"], ["Minute", "Minuten"], ["Stunde", "Stunden"]][unit];
            format!("vor {n} {}", if n == 1 { forms[0] } else { forms[1] })
        }
        _ => {
            let forms = [["second", "seconds"], ["minute", "minutes"], ["hour", "hours"]][unit];
            format!("{n} {} ago", if n == 1 { forms[0] } else { forms[1] })
        }
    }
}

/// Minimal .NET-style `string.Format` for `{0}`, `{1}`, ... placeholders.
pub fn fmt(template: &str, args: &[&dyn std::fmt::Display]) -> String {
    let mut out = template.to_string();
    for (i, a) in args.iter().enumerate() {
        out = out.replace(&format!("{{{i}}}"), &a.to_string());
    }
    out
}
