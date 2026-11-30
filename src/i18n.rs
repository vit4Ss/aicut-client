//! 界面语言 (i18n). The Chinese text in the code is the source and the default language; other languages are
//! catalogues — `assets/i18n/<lang>/*.json`, each an object from the Chinese text to its translation — built
//! into the program. `t!("导出")` is that text in the language chosen in 设置 · 常规 (the Chinese itself when the
//! catalogue has no entry); `t!("已导入 {n} 个素材", n = count)` fills named values in after translating, so a
//! translation may put them anywhere. Everything is looked up while drawing, so switching applies at once.
//!
//! Not translated: what is sent to the AI (prompts, briefs), file and folder names, the log.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

/// `t!("中文")` → the text in the current language (`&'static str`); `t!("{n} 个", n = 3)` → `String`.
#[macro_export]
macro_rules! t {
    ($s:literal) => {
        $crate::i18n::tr($s)
    };
    ($s:literal, $($k:ident = $v:expr),+ $(,)?) => {
        $crate::i18n::fill($crate::i18n::tr($s), &[$((stringify!($k), ($v).to_string())),+])
    };
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Lang {
    #[default]
    #[serde(rename = "zh-CN")]
    Zh,
    #[serde(rename = "en")]
    En,
}

impl Lang {
    pub const ALL: [Lang; 2] = [Lang::Zh, Lang::En];

    /// The language's own name (shown untranslated in 设置).
    pub fn name(self) -> &'static str {
        match self {
            Lang::Zh => "简体中文",
            Lang::En => "English",
        }
    }

    fn dir(self) -> &'static str {
        match self {
            Lang::Zh => "zh-CN",
            Lang::En => "en",
        }
    }
}

static LANG: AtomicU8 = AtomicU8::new(0);

pub fn set(lang: Lang) {
    LANG.store(lang as u8, Ordering::Relaxed);
}

pub fn current() -> Lang {
    match LANG.load(Ordering::Relaxed) {
        1 => Lang::En,
        _ => Lang::Zh,
    }
}

fn catalogue(lang: Lang) -> Option<&'static HashMap<String, String>> {
    static EN: OnceLock<HashMap<String, String>> = OnceLock::new();
    match lang {
        Lang::Zh => None,
        Lang::En => Some(EN.get_or_init(|| load(lang))),
    }
}

/// Every `i18n/<lang>/*.json` among the built-in assets, merged.
fn load(lang: Lang) -> HashMap<String, String> {
    let prefix = format!("i18n/{}/", lang.dir());
    let mut all = HashMap::new();
    for path in crate::assets::Assets::iter().filter(|p| p.starts_with(&prefix) && p.ends_with(".json")) {
        let Some(f) = crate::assets::Assets::get(&path) else { continue };
        match serde_json::from_slice::<HashMap<String, String>>(&f.data) {
            Ok(part) => all.extend(part),
            Err(e) => log::warn!("i18n {path}: {e}"),
        }
    }
    all
}

/// `src` (the Chinese text) in the current language.
pub fn tr(src: &'static str) -> &'static str {
    match catalogue(current()) {
        Some(c) => c.get(src).map(String::as_str).unwrap_or(src),
        None => src,
    }
}

/// `{name}` in `template` replaced by the values given; `{name:one|other}` becomes the word for that number
/// ("one" when the value is 1 — English plurals: `{n} {n:clip|clips}`).
#[allow(dead_code)] // used through `t!` with values
pub fn fill(template: &str, args: &[(&str, String)]) -> String {
    let mut out = template.to_string();
    for (k, v) in args {
        let open = format!("{{{k}:");
        while let Some(i) = out.find(&open) {
            let Some(len) = out[i..].find('}') else { break };
            let body = out[i + open.len()..i + len].to_string();
            let (one, other) = body.split_once('|').unwrap_or((&body, &body));
            let word = if v.trim() == "1" { one } else { other }.to_string();
            out.replace_range(i..i + len + 1, &word);
        }
        out = out.replace(&format!("{{{k}}}"), v);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::path::Path;

    /// The texts given to `t!` anywhere in src/.
    fn sources() -> BTreeSet<String> {
        fn walk(dir: &Path, out: &mut BTreeSet<String>) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, out);
                } else if p.extension().is_some_and(|x| x == "rs") && p.file_name().is_some_and(|n| n != "i18n.rs") {
                    // comments do not count (they may show `t!` in examples)
                    let s: String = std::fs::read_to_string(&p).unwrap().lines().filter(|l| !l.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
                    let mut rest = s.as_str();
                    while let Some(i) = rest.find("t!(") {
                        // `t!` itself, not the end of `format!` / `assert!` / `print!`
                        let own = rest[..i].chars().last().is_none_or(|c| !(c.is_alphanumeric() || c == '_'));
                        rest = &rest[i + 3..];
                        if !own {
                            continue;
                        }
                        let r = rest.trim_start();
                        if !r.starts_with('"') {
                            continue;
                        }
                        // the string literal, with its escapes undone
                        let mut lit = String::new();
                        let mut chars = r[1..].chars();
                        while let Some(c) = chars.next() {
                            match c {
                                '"' => break,
                                '\\' => match chars.next() {
                                    Some('n') => lit.push('\n'),
                                    Some(o) => lit.push(o),
                                    None => {}
                                },
                                c => lit.push(c),
                            }
                        }
                        out.insert(lit);
                    }
                }
            }
        }
        let mut out = BTreeSet::new();
        walk(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut out);
        out
    }

    fn catalogue_on_disk(lang: &str) -> HashMap<String, String> {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/i18n").join(lang);
        let mut all = HashMap::new();
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let part: HashMap<String, String> = serde_json::from_slice(&std::fs::read(e.path()).unwrap()).unwrap_or_else(|err| panic!("{}: {err}", e.path().display()));
            all.extend(part);
        }
        all
    }

    /// The value names a text uses (`{n}`, and `{n:one|other}` counts as `n`).
    fn names(s: &str) -> BTreeSet<String> {
        let mut v = BTreeSet::new();
        let mut rest = s;
        while let Some(i) = rest.find('{') {
            rest = &rest[i + 1..];
            if let Some(j) = rest.find('}') {
                let inner = &rest[..j];
                v.insert(inner.split(':').next().unwrap_or(inner).to_string());
                rest = &rest[j + 1..];
            }
        }
        v
    }

    /// Every text on screen has an English translation, with the same `{names}` filled in.
    #[test]
    fn english_covers_every_text() {
        let en = catalogue_on_disk("en");
        let src = sources();
        let missing: Vec<&String> = src.iter().filter(|s| !en.contains_key(*s)).collect();
        assert!(missing.is_empty(), "{} texts without English:\n{}", missing.len(), missing.iter().map(|s| format!("  {s:?}")).collect::<Vec<_>>().join("\n"));
        for (zh, tr) in &en {
            assert_eq!(names(zh), names(tr), "the same {{names}} in {zh:?} → {tr:?}");
            assert!(!tr.trim().is_empty(), "empty translation for {zh:?}");
        }
    }

    /// The built-in English catalogue is found; filling puts values where the translation has them. (The
    /// language itself is not switched here: tests run side by side.)
    #[test]
    fn catalogue_and_filling() {
        assert_eq!(fill("已导入 {n} 个素材", &[("n", "3".into())]), "已导入 3 个素材");
        assert_eq!(fill("{a} of {b}", &[("b", "9".into()), ("a", "2".into())]), "2 of 9");
        assert_eq!(fill("{n} {n:clip|clips}", &[("n", "1".into())]), "1 clip");
        assert_eq!(fill("{n} {n:clip|clips} · {m} {m:item|items}", &[("n", "3".into()), ("m", "1".into())]), "3 clips · 1 item");
        assert_eq!(catalogue(Lang::En).and_then(|c| c.get("导出")).map(String::as_str), Some("Export"));
        assert!(catalogue(Lang::Zh).is_none());
    }
}
