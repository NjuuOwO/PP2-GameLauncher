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
    // singular / plural
    let sp = |one: [&'static str; 3], many: [&'static str; 3]| if n == 1 { one[unit] } else { many[unit] };
    // Polish-style three forms: 1 / 2-4 (not 12-14) / other
    let pl3 = |f: [[&'static str; 3]; 3]| {
        let f = f[unit];
        if n == 1 {
            f[0]
        } else if (2..=4).contains(&(n % 10)) && !(12..=14).contains(&(n % 100)) {
            f[1]
        } else {
            f[2]
        }
    };
    match lid {
        // German
        0 => format!("vor {n} {}", sp(["Sekunde", "Minute", "Stunde"], ["Sekunden", "Minuten", "Stunden"])),
        // Czech (instrumental after "před")
        2 => format!("před {n} {}", sp(["sekundou", "minutou", "hodinou"], ["sekundami", "minutami", "hodinami"])),
        // Spanish
        3 => format!("hace {n} {}", sp(["segundo", "minuto", "hora"], ["segundos", "minutos", "horas"])),
        // French
        4 => format!("il y a {n} {}", sp(["seconde", "minute", "heure"], ["secondes", "minutes", "heures"])),
        // Indonesian (no plural)
        5 => format!("{n} {} yang lalu", ["detik", "menit", "jam"][unit]),
        // Italian
        6 => format!("{n} {} fa", sp(["secondo", "minuto", "ora"], ["secondi", "minuti", "ore"])),
        // Lithuanian (standard abbreviations avoid its three plural cases)
        7 => format!("prieš {n} {}", ["sek.", "min.", "val."][unit]),
        // Polish
        8 => format!("{n} {} temu", pl3([["sekundę", "sekundy", "sekund"], ["minutę", "minuty", "minut"], ["godzinę", "godziny", "godzin"]])),
        // Russian: 1, 21, 31… / 2-4, 22-24… / other
        9 => {
            let f = [["секунду", "секунды", "секунд"], ["минуту", "минуты", "минут"], ["час", "часа", "часов"]][unit];
            let w = if n % 10 == 1 && n % 100 != 11 {
                f[0]
            } else if (2..=4).contains(&(n % 10)) && !(12..=14).contains(&(n % 100)) {
                f[1]
            } else {
                f[2]
            };
            format!("{n} {w} назад")
        }
        // Portuguese (Brazil)
        10 => format!("há {n} {}", sp(["segundo", "minuto", "hora"], ["segundos", "minutos", "horas"])),
        // Dutch
        12 => format!("{n} {} geleden", sp(["seconde", "minuut", "uur"], ["seconden", "minuten", "uur"])),
        // Romanian: 1 / 2-19 / 20+ uses "de"
        13 => {
            let f = [["secundă", "secunde", "de secunde"], ["minut", "minute", "de minute"], ["oră", "ore", "de ore"]][unit];
            let w = if n == 1 {
                f[0]
            } else if (1..=19).contains(&(n % 100)) {
                f[1]
            } else {
                f[2]
            };
            format!("acum {n} {w}")
        }
        // Turkish (no plural after numbers)
        14 => format!("{n} {} önce", ["saniye", "dakika", "saat"][unit]),
        // Chinese
        15 => format!("{n} {}前", ["秒", "分钟", "小时"][unit]),
        // English, English (UK), Debug
        _ => format!("{n} {} ago", sp(["second", "minute", "hour"], ["seconds", "minutes", "hours"])),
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
