//! Files written by DuckDB: Parquet (columnar, compressed and with its types) and
//! CSV. DuckDB only reaches the scratch folder, so each file is written there and
//! then put in its place.

use duckdb::Connection;
use std::fs::File;
use std::io::{BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};

use super::engine::{self, error_text, path_literal};
use super::{import, Cancellation, Incoming};

/// Lets Excel see that a CSV is UTF-8 when it is opened by double click.
const UTF8_BOM: &[u8] = b"\xEF\xBB\xBF";

pub fn is_parquet(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("parquet"))
}

/// Writes every row of `sql` to `target`, in the format its name says.
pub(super) fn copy_query(
    conn: &Connection,
    sql: &str,
    outbox: &Path,
    target: &Path,
) -> Result<u64, String> {
    let (options, prefix) = if is_parquet(target) {
        ("FORMAT parquet, COMPRESSION zstd", &b""[..])
    } else {
        ("FORMAT csv, HEADER true", UTF8_BOM)
    };
    let draft = outbox.join("export.tmp");
    let written = conn.execute(
        &format!("COPY (\n{sql}\n) TO {} ({options})", path_literal(&draft)),
        [],
    );
    let result = written
        .map_err(error_text)
        .and_then(|rows| place(&draft, target, prefix).map(|()| rows as u64));
    let _ = std::fs::remove_file(&draft);
    result
}

/// Moves a finished file to `target`, which only ever holds a complete file.
pub(super) fn place(draft: &Path, target: &Path, prefix: &[u8]) -> Result<(), String> {
    let mut partial = target.as_os_str().to_owned();
    partial.push(".partial");
    let partial = PathBuf::from(partial);
    let moved = (|| {
        // Another disk, or a prefix to write, needs a copy.
        if !prefix.is_empty() || std::fs::rename(draft, &partial).is_err() {
            let mut out = BufWriter::new(File::create(&partial)?);
            out.write_all(prefix)?;
            std::io::copy(&mut BufReader::new(File::open(draft)?), &mut out)?;
            out.flush()?;
            std::fs::remove_file(draft)?;
        }
        std::fs::rename(&partial, target)
    })();
    moved.map_err(|error| {
        let _ = std::fs::remove_file(&partial);
        crate::tr!("localAnalysis.writeError", error = error)
    })
}

/// Rows of a table or query of a connection straight to a Parquet file, without
/// touching the analysis of the user. Runs on a blocking thread.
pub fn export_rows(
    incoming: Incoming,
    target: &Path,
    runtime: &tokio::runtime::Handle,
    cancellation: &Cancellation,
    progress: &dyn Fn(u64),
) -> Result<u64, String> {
    let folder = super::default_root().join(format!(
        "parquet-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_micros()
    ));
    let outbox = folder.join("out");
    std::fs::create_dir_all(&outbox)
        .map_err(|error| crate::tr!("localAnalysis.fileError", error = error))?;
    let result = (|| {
        let conn =
            engine::open(&folder.join(super::DATABASE_FILE), &[], &outbox).map_err(error_text)?;
        let staged = import::stage(&conn, incoming.rows, runtime, cancellation, progress)?;
        let typed = import::typed_select(&conn, &staged, incoming.engine, &incoming.declared)?;
        copy_query(&conn, &typed.select, &outbox, target)?;
        Ok(staged.rows)
    })();
    let _ = std::fs::remove_dir_all(&folder);
    result
}
