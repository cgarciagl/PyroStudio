//! Backend messages (errors, warnings, reports) in the interface language.
//!
//! The catalogs live in `src-tauri/locales/{es,en,pt}.json`: flat maps from a
//! key to a template with `{name}` placeholders (`{{` and `}}` are literal
//! braces). The frontend tells the backend its language with
//! `set_app_language`; until then, and for any key missing in a catalog,
//! Spanish is used. Write new messages with [`tr!`](crate::tr) and add the key
//! to the three catalogs: `catalogs_are_complete` checks them.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    Es = 0,
    En = 1,
    Pt = 2,
}

impl Lang {
    /// `es`, `en`, `pt` or a locale such as `pt-BR` / `es_MX.UTF-8`; any other
    /// language is English, as in the interface.
    pub fn from_code(code: &str) -> Lang {
        let code = code.trim().to_ascii_lowercase();
        if code.starts_with("es") {
            Lang::Es
        } else if code.starts_with("pt") {
            Lang::Pt
        } else {
            Lang::En
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Lang::Es => "es",
            Lang::En => "en",
            Lang::Pt => "pt",
        }
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(Lang::Es as u8);

/// Backend language for the operating system locale: Spanish or Portuguese when the
/// system language is one of them, English for anything else (or when it is unknown).
pub fn lang_for_system_locale(locale: Option<&str>) -> Lang {
    locale
        .map(str::trim)
        .filter(|l| !l.is_empty() && *l != "C" && *l != "POSIX")
        .map(Lang::from_code)
        .unwrap_or(Lang::En)
}

/// Starts the backend in the operating system language, until the frontend sends the
/// interface language. `sys-locale` reads the user locale on Windows, the preferred
/// languages on macOS and `LC_ALL`/`LC_MESSAGES`/`LANG` on Linux.
pub fn init_from_system() {
    let locale = sys_locale::get_locale();
    CURRENT.store(
        lang_for_system_locale(locale.as_deref()) as u8,
        Ordering::Relaxed,
    );
}

/// Operating system locale (`es-MX`, `pt-BR`, `fr-FR`…) for the frontend's first-run
/// default. The webview's `navigator.language` is not reliable for this: WKWebView on
/// macOS reports the app bundle's localization, and WebKitGTK falls back to `en-US`
/// when the locale is not installed.
#[tauri::command]
pub fn get_system_locale() -> Option<String> {
    sys_locale::get_locale()
}

pub fn set_language(code: &str) {
    CURRENT.store(Lang::from_code(code) as u8, Ordering::Relaxed);
}

pub fn current() -> Lang {
    match CURRENT.load(Ordering::Relaxed) {
        1 => Lang::En,
        2 => Lang::Pt,
        _ => Lang::Es,
    }
}

type Catalog = HashMap<String, String>;

fn catalogs() -> &'static [Catalog; 3] {
    static CATALOGS: OnceLock<[Catalog; 3]> = OnceLock::new();
    CATALOGS.get_or_init(|| {
        let parse = |json: &str| -> Catalog { serde_json::from_str(json).unwrap_or_default() };
        [
            parse(include_str!("../locales/es.json")),
            parse(include_str!("../locales/en.json")),
            parse(include_str!("../locales/pt.json")),
        ]
    })
}

/// The message `key` in the current language.
pub fn translate(key: &str, args: &[(&str, String)]) -> String {
    translate_in(current(), key, args)
}

/// The message `key` in `lang`, falling back to Spanish and then to the key.
pub fn translate_in(lang: Lang, key: &str, args: &[(&str, String)]) -> String {
    let all = catalogs();
    let template = all[lang as usize]
        .get(key)
        .or_else(|| all[Lang::Es as usize].get(key))
        .map(String::as_str)
        .unwrap_or(key);
    render(template, args)
}

/// Replaces `{name}` with its value; `{{` and `}}` are literal braces.
fn render(template: &str, args: &[(&str, String)]) -> String {
    let mut out = String::with_capacity(template.len() + 32);
    let mut rest = template;
    while let Some(pos) = rest.find(['{', '}']) {
        out.push_str(&rest[..pos]);
        let tail = &rest[pos..];
        if tail.starts_with("{{") || tail.starts_with("}}") {
            out.push_str(&tail[..1]);
            rest = &tail[2..];
            continue;
        }
        if tail.starts_with('{') {
            if let Some(end) = tail.find('}') {
                let name = &tail[1..end];
                if let Some((_, value)) = args.iter().find(|(n, _)| *n == name) {
                    out.push_str(value);
                    rest = &tail[end + 1..];
                    continue;
                }
            }
        }
        out.push_str(&tail[..1]);
        rest = &tail[1..];
    }
    out.push_str(rest);
    out
}

/// Whether `text` is the message `key` rendered in any language, whatever
/// its placeholder values: for code that must recognise a message it produced.
pub fn is_message(text: &str, key: &str) -> bool {
    catalogs()
        .iter()
        .filter_map(|c| c.get(key))
        .any(|template| {
            let literal = template.replace("{{", "\u{1}").replace("}}", "\u{2}");
            let mut pieces = Vec::new();
            let mut rest = literal.as_str();
            while let Some(start) = rest.find('{') {
                pieces.push(&rest[..start]);
                rest = rest[start..]
                    .find('}')
                    .map_or("", |end| &rest[start + end + 1..]);
            }
            pieces.push(rest);
            let pieces: Vec<String> = pieces
                .iter()
                .map(|p| p.replace('\u{1}', "{").replace('\u{2}', "}"))
                .collect();
            let (first, last) = (&pieces[0], &pieces[pieces.len() - 1]);
            if !text.starts_with(first.as_str()) || !text[first.len()..].ends_with(last.as_str()) {
                return pieces.len() == 1 && text == first;
            }
            if pieces.len() == 1 {
                return text == first;
            }
            let mut cursor = first.len();
            let end = text.len() - last.len();
            for middle in &pieces[1..pieces.len() - 1] {
                match text[cursor..end].find(middle.as_str()) {
                    Some(found) => cursor += found + middle.len(),
                    None => return false,
                }
            }
            cursor <= end
        })
}

/// `tr!("key")` or `tr!("key", name = value, ...)`: the message in the current
/// language. Values are formatted with `Display`.
#[macro_export]
macro_rules! tr {
    ($key:literal) => {
        $crate::i18n::translate($key, &[])
    };
    ($key:literal, $($name:ident = $value:expr),+ $(,)?) => {
        $crate::i18n::translate($key, &[$((stringify!($name), ($value).to_string())),+])
    };
}

/// Called by the frontend when the interface language is set or changes.
#[tauri::command]
pub fn set_app_language(language: String) {
    set_language(&language);
}

#[cfg(test)]
#[path = "i18n_literals_test.rs"]
mod literals_test;

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn placeholders(template: &str) -> BTreeSet<String> {
        let cleaned = template.replace("{{", "").replace("}}", "");
        let mut names = BTreeSet::new();
        let mut rest = cleaned.as_str();
        while let Some(start) = rest.find('{') {
            let Some(end) = rest[start..].find('}') else {
                break;
            };
            names.insert(rest[start + 1..start + end].to_string());
            rest = &rest[start + end + 1..];
        }
        names
    }

    #[test]
    fn catalogs_are_complete() {
        let all = catalogs();
        let es = &all[Lang::Es as usize];
        assert!(!es.is_empty());
        for lang in [Lang::En, Lang::Pt] {
            let other = &all[lang as usize];
            let missing: Vec<_> = es.keys().filter(|k| !other.contains_key(*k)).collect();
            assert!(missing.is_empty(), "{}: missing {missing:?}", lang.code());
            let extra: Vec<_> = other.keys().filter(|k| !es.contains_key(*k)).collect();
            assert!(extra.is_empty(), "{}: unknown {extra:?}", lang.code());
            for (key, template) in es {
                let translated = &other[key];
                assert!(
                    !translated.trim().is_empty(),
                    "{}: empty {key}",
                    lang.code()
                );
                assert_eq!(
                    placeholders(template),
                    placeholders(translated),
                    "{}: placeholders of {key}",
                    lang.code()
                );
            }
        }
    }

    #[test]
    fn every_key_used_in_the_code_exists() {
        let es = &catalogs()[Lang::Es as usize];
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut stack = vec![root];
        let mut missing = Vec::new();
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    let source = std::fs::read_to_string(&path).unwrap();
                    for (i, _) in source.match_indices("tr!(\"") {
                        let before = source[..i].chars().next_back();
                        if before.is_some_and(|c| c.is_alphanumeric() || c == '_') {
                            continue;
                        }
                        let rest = &source[i + 5..];
                        let key = &rest[..rest.find('"').unwrap()];
                        if !es.contains_key(key) && key != "key" {
                            missing.push(format!("{}: {key}", path.display()));
                        }
                    }
                }
            }
        }
        assert!(missing.is_empty(), "keys without a message: {missing:?}");
    }

    #[test]
    fn renders_placeholders_and_literal_braces() {
        let args = [("name", "users".to_string()), ("n", "3".to_string())];
        assert_eq!(
            render("{name}: {n} {{x}} {other}", &args),
            "users: 3 {x} {other}"
        );
        assert_eq!(render("sin marcas", &[]), "sin marcas");
    }

    #[test]
    fn recognises_a_rendered_message() {
        let text = translate_in(Lang::Es, "error.database", &[("message", "x".into())]);
        assert!(is_message(&text, "error.database"));
        assert!(!is_message("otra cosa", "error.database"));
        assert!(is_message(
            &translate_in(Lang::Es, "error.notConnected", &[]),
            "error.notConnected"
        ));
    }

    #[test]
    fn language_codes() {
        assert_eq!(Lang::from_code("pt-BR"), Lang::Pt);
        assert_eq!(Lang::from_code("en-US"), Lang::En);
        assert_eq!(Lang::from_code("es"), Lang::Es);
        assert_eq!(Lang::from_code("es_MX.UTF-8"), Lang::Es);
        assert_eq!(Lang::from_code("pt_BR.UTF-8"), Lang::Pt);
        assert_eq!(Lang::from_code("fr"), Lang::En);
        assert_eq!(Lang::from_code("de_DE.UTF-8"), Lang::En);
        assert_eq!(Lang::from_code(""), Lang::En);
    }

    #[test]
    fn system_locale_picks_spanish_portuguese_or_english() {
        assert_eq!(lang_for_system_locale(Some("es-MX")), Lang::Es);
        assert_eq!(lang_for_system_locale(Some("es_AR.UTF-8")), Lang::Es);
        assert_eq!(lang_for_system_locale(Some("pt-BR")), Lang::Pt);
        assert_eq!(lang_for_system_locale(Some("pt-PT")), Lang::Pt);
        assert_eq!(lang_for_system_locale(Some("fr-FR")), Lang::En);
        assert_eq!(lang_for_system_locale(Some("ja-JP")), Lang::En);
        assert_eq!(lang_for_system_locale(Some("C")), Lang::En);
        assert_eq!(lang_for_system_locale(Some("")), Lang::En);
        assert_eq!(lang_for_system_locale(None), Lang::En);
    }
}
