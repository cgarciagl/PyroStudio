//! CSV, Parquet and JSON files as DuckDB relations: `read_csv(…)` and the like,
//! with the types already decided so that every query reads the file the same way.

use duckdb::Connection;
use encoding_rs::{Encoding, UTF_16BE, UTF_16LE, WINDOWS_1252};
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use super::engine::{error_text, path_literal, quote_ident, quote_text, read_rows};

pub const FILE_EXTENSIONS: [&str; 9] = [
    "csv", "tsv", "txt", "gz", "parquet", "pq", "json", "jsonl", "ndjson",
];
/// Files up to this size are read whole to decide the types; larger ones, by a sample.
const FULL_SNIFF_BYTES: u64 = 200 * 1024 * 1024;
const SNIFF_ROWS: u64 = 1_000_000;
const COPY_BUFFER: usize = 256 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    Csv,
    Json,
    Parquet,
}

fn format_of(path: &Path) -> Format {
    let name = path.to_string_lossy().to_lowercase();
    let name = name.strip_suffix(".gz").unwrap_or(&name);
    match name.rsplit('.').next() {
        Some("parquet" | "pq") => Format::Parquet,
        Some("json" | "jsonl" | "ndjson") => Format::Json,
        _ => Format::Csv,
    }
}

fn is_gzip(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("gz"))
}

/// Name of the file without its extensions: `ventas.csv.gz` is `ventas`.
pub fn stem(path: &Path) -> String {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default();
    let mut stem = name.as_str();
    while let Some((before, extension)) = stem.rsplit_once('.') {
        if before.is_empty() || !FILE_EXTENSIONS.contains(&extension.to_lowercase().as_str()) {
            break;
        }
        stem = before;
    }
    stem.to_string()
}

/// Encoding a text file has to be converted from, or `None` when it is UTF-8.
/// Excel on Windows still saves CSV files in Windows-1252.
fn foreign_encoding(path: &Path) -> std::io::Result<Option<&'static Encoding>> {
    let mut reader = BufReader::with_capacity(COPY_BUFFER, File::open(path)?);
    let mut buffer = vec![0u8; COPY_BUFFER];
    // Bytes of a character cut by the end of the previous block.
    let mut pending = 0usize;
    let mut first = true;
    loop {
        let read = reader.read(&mut buffer[pending..])?;
        let filled = pending + read;
        if first {
            first = false;
            match Encoding::for_bom(&buffer[..filled]) {
                Some((encoding, _)) if encoding == UTF_16LE || encoding == UTF_16BE => {
                    return Ok(Some(encoding));
                }
                _ => {}
            }
        }
        if read == 0 {
            return Ok((pending > 0).then_some(WINDOWS_1252));
        }
        match std::str::from_utf8(&buffer[..filled]) {
            Ok(_) => pending = 0,
            Err(error) if error.error_len().is_none() => {
                buffer.copy_within(error.valid_up_to()..filled, 0);
                pending = filled - error.valid_up_to();
            }
            Err(_) => return Ok(Some(WINDOWS_1252)),
        }
    }
}

fn convert_to_utf8(from: &Path, to: &Path, encoding: &'static Encoding) -> std::io::Result<()> {
    let mut reader = BufReader::with_capacity(COPY_BUFFER, File::open(from)?);
    let mut writer = BufWriter::with_capacity(COPY_BUFFER, File::create(to)?);
    let mut decoder = encoding.new_decoder_with_bom_removal();
    let mut input = vec![0u8; COPY_BUFFER];
    // Enough for the worst case of one block.
    let mut output = vec![0u8; COPY_BUFFER * 3 + 16];
    loop {
        let read = reader.read(&mut input)?;
        let (_, _, written, _) = decoder.decode_to_utf8(&input[..read], &mut output, read == 0);
        writer.write_all(&output[..written])?;
        if read == 0 {
            return writer.flush();
        }
    }
}

/// File DuckDB has to read for `path`: itself, or a UTF-8 copy in `scratch`.
pub fn readable(path: &Path, scratch: &Path, name: &str) -> Result<PathBuf, String> {
    let unreadable = |error: std::io::Error| crate::tr!("localAnalysis.fileError", error = error);
    if format_of(path) == Format::Parquet || is_gzip(path) {
        File::open(path).map_err(unreadable)?;
        return Ok(path.to_path_buf());
    }
    let Some(encoding) = foreign_encoding(path).map_err(unreadable)? else {
        return Ok(path.to_path_buf());
    };
    let extension = path.extension().unwrap_or_default().to_string_lossy();
    let copy = scratch.join(format!("{name}.utf8.{extension}"));
    convert_to_utf8(path, &copy, encoding).map_err(unreadable)?;
    Ok(copy)
}

/// Expression that reads the file, such as `read_csv('…', types = {…})`.
pub fn relation(conn: &Connection, path: &Path, as_text: bool) -> Result<String, String> {
    let file = path_literal(path);
    match format_of(path) {
        Format::Parquet => Ok(format!("read_parquet({file})")),
        Format::Json => Ok(format!("read_json_auto({file}, sample_size = -1)")),
        Format::Csv if as_text => Ok(format!("read_csv({file}, all_varchar = true)")),
        Format::Csv => csv_relation(conn, path, &file),
    }
}

fn csv_relation(conn: &Connection, path: &Path, file: &str) -> Result<String, String> {
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let whole = size <= FULL_SNIFF_BYTES && !is_gzip(path);
    let sample = if whole {
        "-1".to_string()
    } else {
        SNIFF_ROWS.to_string()
    };
    let detected = format!("read_csv({file}, sample_size = {sample})");
    let (_, described) =
        read_rows(conn, &format!("DESCRIBE SELECT * FROM {detected}")).map_err(error_text)?;
    let mut columns: Vec<(String, String)> = described
        .iter()
        .filter_map(|row| {
            Some((
                row.first()?.as_str()?.to_string(),
                row.get(1)?.as_str()?.to_string(),
            ))
        })
        .collect();

    // Two guesses are corrected by looking at the text of the column. `01000` is a
    // postal code, not the number 1000, so leading zeros keep a column as text. And
    // amounts are exact decimals: added as floating point, 0.1 + 0.2 is not 0.3.
    let text = |index: usize| quote_ident(&columns[index].0);
    let checks: Vec<(usize, String)> = (0..columns.len())
        .filter_map(|index| {
            let check = match columns[index].1.as_str() {
                "BIGINT" | "HUGEINT" => format!(
                    "CASE WHEN bool_or(regexp_matches({}, '^\\s*0[0-9]')) THEN 'text' END",
                    text(index)
                ),
                // Only when every value was seen: a later one could need more digits.
                "DOUBLE" if whole => format!(
                    "CASE WHEN bool_and(regexp_full_match({0}, '\\s*[-+]?[0-9]{{1,12}}(\\.[0-9]{{0,6}})?\\s*')) \
                     THEN max(length(split_part(trim({0}), '.', 2)))::VARCHAR END",
                    text(index)
                ),
                _ => return None,
            };
            Some((index, format!("coalesce({check}, '')")))
        })
        .collect();
    if !checks.is_empty() {
        let limit = if whole {
            String::new()
        } else {
            format!(" LIMIT {SNIFF_ROWS}")
        };
        let list: Vec<&str> = checks.iter().map(|(_, check)| check.as_str()).collect();
        let sql = format!(
            "SELECT concat_ws(',', {}) FROM (SELECT * FROM read_csv({file}, all_varchar = true){limit})",
            list.join(", ")
        );
        let answers = super::engine::text_cell(conn, &sql).map_err(error_text)?;
        for ((index, _), answer) in checks.iter().zip(answers.split(',')) {
            match answer {
                "" => {}
                "text" => columns[*index].1 = "VARCHAR".to_string(),
                scale => columns[*index].1 = format!("DECIMAL(18,{scale})"),
            }
        }
    }
    if columns.is_empty() {
        return Ok(detected);
    }
    let types: Vec<String> = columns
        .iter()
        .map(|(name, kind)| format!("{}: {}", quote_text(name), quote_text(kind)))
        .collect();
    Ok(format!(
        "read_csv({file}, types = {{{}}})",
        types.join(", ")
    ))
}
