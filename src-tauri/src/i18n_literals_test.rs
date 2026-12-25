//! Guard against user-visible Spanish text written directly in the code.
//!
//! Messages shown to the user go through `crate::tr!` and the catalogs in
//! `locales/`. This test lexes every source file, skips comments, `#[cfg(test)]`
//! modules and logging macros, and fails when a string literal looks Spanish.
//! Text that is Spanish on purpose (AI prompts, data-masking word lists, input
//! parsing) is listed in `ALLOWED` with the reason.

use std::path::{Path, PathBuf};

/// Files whose literals are data, not messages.
const ALLOWED_FILES: &[(&str, &str)] = &[
    (
        "db/masking.rs",
        "word lists to detect and fake personal data",
    ),
    (
        "db/test_data.rs",
        "sample data generated in the user's language",
    ),
    (
        "db/ai/table_relevance.rs",
        "keywords to match table names in any language",
    ),
    (
        "db/ai/mock.rs",
        "offline demo AI provider with canned answers",
    ),
    (
        "db/sqlite/demo.rs",
        "schema and rows of the bundled demo database",
    ),
    (
        "db/backend_contract.rs",
        "contract fixtures with non-ASCII sample data",
    ),
    ("db/ai/profile.rs", "AI prompt written in both languages"),
    ("i18n_literals_test.rs", "this guard"),
];

/// Literals allowed anywhere: (file suffix, substring of the literal, reason).
const ALLOWED: &[(&str, &str, &str)] = &[
    ("", "Spanish (Español)", "AI response-language directive"),
    ("", "SPANISH (Español)", "AI response-language directive"),
    (
        "db/ai/intelligence.rs",
        "Crítico",
        "AI facts written in the prompt language",
    ),
    (
        "db/ai/intelligence.rs",
        "Saludable",
        "AI facts written in the prompt language",
    ),
    (
        "db/ai/intelligence.rs",
        "Advertencia",
        "AI facts written in the prompt language",
    ),
    (
        "db/ai/copilot.rs",
        "título",
        "parses AI answers written in Spanish",
    ),
    (
        "db/ai/copilot.rs",
        "Please analyze and optimize",
        "AI prompt",
    ),
    (
        "db/ai/copilot.rs",
        "The following SQL query failed",
        "AI prompt",
    ),
    (
        "db/transfer.rs",
        "ya existe",
        "recognises the server's Spanish error text",
    ),
    (
        "excel/importer.rs",
        "sí",
        "accepts Spanish booleans when importing",
    ),
    (
        "excel/importer.rs",
        "Columna_",
        "generated header for unnamed columns",
    ),
    ("excel/importer.rs", "codigo", "header recognition"),
];

/// Words that only occur in Spanish text (accent-free forms included).
const SPANISH_WORDS: &[&str] = &[
    "abriendo",
    "actualizando",
    "agregando",
    "aplicando",
    "borrando",
    "cargando",
    "comprobando",
    "conectando",
    "creando",
    "descomprimiendo",
    "eliminando",
    "escribiendo",
    "ejecutando",
    "guardando",
    "iniciando",
    "inicializando",
    "leyendo",
    "restaurando",
    "serializando",
    "verificando",
    "desconocido",
    "desconocida",
    "completado",
    "completada",
    "conexiones",
    "consulta",
    "consultas",
    "columna",
    "columnas",
    "tabla",
    "tablas",
    "usuario",
    "usuarios",
    "fila",
    "filas",
    "clave",
    "claves",
    "servidor",
    "esquema",
    "esquemas",
    "sesiones",
    "bloqueadas",
    "disparadores",
    "rutinas",
    "perfiles",
    "cabecera",
    "celda",
    "advertencia",
    "advertencias",
    "informativas",
    "comentario",
    "observaciones",
    "saludable",
    "libro",
    "manifiesto",
    "saludables",
    "hallazgos",
    "recomendaciones",
    "renombrar",
    "motor",
    "estado",
    "nombre",
    "pudo",
    "existe",
    "debe",
    "puede",
    "porque",
    "ningún",
    "ninguna",
    "también",
    "está",
    "están",
];

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Str,
    Comment,
}

/// Returns the string literals (contents) and comment spans of a Rust source.
fn lex(src: &str) -> Vec<(Kind, usize, usize)> {
    let b = src.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'/' if b.get(i + 1) == Some(&b'/') => {
                let end = src[i..].find('\n').map_or(b.len(), |n| i + n);
                out.push((Kind::Comment, i, end));
                i = end;
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                let mut depth = 0;
                let start = i;
                while i < b.len() {
                    if b[i] == b'/' && b.get(i + 1) == Some(&b'*') {
                        depth += 1;
                        i += 2;
                    } else if b[i] == b'*' && b.get(i + 1) == Some(&b'/') {
                        depth -= 1;
                        i += 2;
                        if depth == 0 {
                            break;
                        }
                    } else {
                        i += 1;
                    }
                }
                out.push((Kind::Comment, start, i));
            }
            b'r' | b'b' if !is_ident(b, i) => {
                // r"..", r#".."#, br#".."#, b".."
                let mut j = i + 1;
                if b[i] == b'b' && b.get(j) == Some(&b'r') {
                    j += 1;
                }
                let raw = b[i] == b'r' || (b[i] == b'b' && b.get(i + 1) == Some(&b'r'));
                let hashes = b[j..].iter().take_while(|&&c| c == b'#').count();
                if b.get(j + hashes) == Some(&b'"') && (raw || hashes == 0) {
                    if raw {
                        let close = format!("\"{}", "#".repeat(hashes));
                        let body = j + hashes + 1;
                        let end = src[body..].find(&close).map_or(b.len(), |n| body + n);
                        out.push((Kind::Str, body, end));
                        i = end + close.len();
                    } else {
                        let end = string_end(b, j + 1);
                        out.push((Kind::Str, j + 1, end));
                        i = end + 1;
                    }
                } else {
                    i += 1;
                }
            }
            b'"' => {
                let end = string_end(b, i + 1);
                out.push((Kind::Str, i + 1, end));
                i = end + 1;
            }
            b'\'' => {
                // char literal or lifetime
                if b.get(i + 1) == Some(&b'\\') {
                    let end = src[i + 2..].find('\'').map_or(b.len(), |n| i + 2 + n);
                    i = end + 1;
                } else {
                    let ch_len = src[i + 1..].chars().next().map_or(1, char::len_utf8);
                    if b.get(i + 1 + ch_len) == Some(&b'\'') {
                        i += ch_len + 2;
                    } else {
                        i += 1;
                    }
                }
            }
            _ => i += 1,
        }
    }
    out
}

fn is_ident(b: &[u8], i: usize) -> bool {
    i > 0 && (b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_')
}

fn string_end(b: &[u8], mut i: usize) -> usize {
    while i < b.len() {
        match b[i] {
            b'\\' => i += 2,
            b'"' => return i,
            _ => i += 1,
        }
    }
    b.len()
}

/// The source with literals and comments blanked, so code can be searched.
fn masked(src: &str, toks: &[(Kind, usize, usize)]) -> Vec<u8> {
    let mut m = src.as_bytes().to_vec();
    for &(_, a, z) in toks {
        for c in &mut m[a..z.min(src.len())] {
            if *c != b'\n' {
                *c = b' ';
            }
        }
    }
    m
}

/// Byte ranges of `#[cfg(test)]` items (modules and functions).
fn test_ranges(m: &[u8]) -> Vec<(usize, usize)> {
    let text = String::from_utf8_lossy(m);
    let mut ranges = Vec::new();
    for (at, _) in text.match_indices("#[cfg(test)]") {
        let Some(open) = text[at..].find('{').map(|n| at + n) else {
            continue;
        };
        if text[at..open].contains(';') {
            continue; // `#[cfg(test)] mod tests;` or a use
        }
        let mut depth = 0;
        let mut end = m.len();
        for (k, &c) in m.iter().enumerate().skip(open) {
            if c == b'{' {
                depth += 1;
            } else if c == b'}' {
                depth -= 1;
                if depth == 0 {
                    end = k;
                    break;
                }
            }
        }
        ranges.push((at, end));
    }
    ranges
}

fn looks_spanish(text: &str) -> bool {
    if text.chars().any(|c| "áéíóúñÁÉÍÓÚÑ¿¡".contains(c)) {
        return true;
    }
    text.split(|c: char| !c.is_alphanumeric())
        .any(|w| SPANISH_WORDS.contains(&w.to_lowercase().as_str()))
}

/// Statement prefix before the literal belongs to a log macro or a catalog call.
fn is_exempt_context(m: &[u8], at: usize) -> bool {
    let start = m[..at]
        .iter()
        .rposition(|&c| c == b';' || c == b'{' || c == b'}')
        .map_or(0, |p| p + 1);
    let stmt = String::from_utf8_lossy(&m[start..at]);
    [
        "tracing::",
        "eprintln!",
        "println!",
        "debug!(",
        "info!(",
        "warn!(",
        "error!(",
        "trace!(",
        "log_outcome(",
        "tr!",
        "translate",
        "is_message(",
        "expect(",
        "panic!(",
        "unreachable!(",
        "assert",
    ]
    .iter()
    .any(|p| stmt.contains(p))
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            if path.file_name().is_some_and(|n| n == "tests") {
                continue;
            }
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// Spanish-looking literals in one source: (line, literal).
fn spanish_literals(rel: &str, src: &str) -> Vec<(usize, String)> {
    let toks = lex(src);
    let m = masked(src, &toks);
    let tests = test_ranges(&m);
    let mut found = Vec::new();
    for &(kind, a, z) in &toks {
        if kind != Kind::Str || tests.iter().any(|&(x, y)| x <= a && a < y) {
            continue;
        }
        let lit = &src[a..z.min(src.len())];
        if !looks_spanish(lit) || is_exempt_context(&m, a) {
            continue;
        }
        if ALLOWED
            .iter()
            .any(|(file, sub, _)| rel.ends_with(file) && lit.contains(sub))
        {
            continue;
        }
        found.push((src[..a].matches('\n').count() + 1, lit.to_string()));
    }
    found
}

#[test]
fn lexer_finds_literals_and_skips_tests_and_logs() {
    let src = r##"
fn a() -> String { "Error conectando".to_string() }
// "tabla en comentario"
fn b() { tracing::warn!("tabla perdida"); let _c = 'x'; let _r = r#"columna "cruda""#; }
fn c<'a>(x: &'a str) -> &'a str { x }
#[cfg(test)]
mod tests { fn t() { let _ = "usuario de prueba"; } }
fn d() -> &'static str { "Table ready" }
"##;
    let found = spanish_literals("x.rs", src);
    let lits: Vec<_> = found.iter().map(|(_, l)| l.as_str()).collect();
    assert_eq!(lits, ["Error conectando", "columna \"cruda\""]);
    assert_eq!(found[0].0, 2);
}

#[test]
fn no_spanish_literals_outside_the_catalog() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_files(&root, &mut files);
    let mut problems = Vec::new();
    for path in files {
        let rel = path
            .strip_prefix(&root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if ALLOWED_FILES.iter().any(|(f, _)| rel == *f) || rel.ends_with("tests.rs") {
            continue;
        }
        let src = std::fs::read_to_string(&path).unwrap();
        for (line, lit) in spanish_literals(&rel, &src) {
            let short: String = lit.chars().take(80).collect();
            problems.push(format!("{rel}:{line}: {short:?}"));
        }
    }
    assert!(
        problems.is_empty(),
        "User-visible text must go through crate::tr! and locales/*.json \
         (or be listed in ALLOWED with a reason):\n{}",
        problems.join("\n")
    );
}
