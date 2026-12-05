//! Runs `php spark ragnos:make --from-spec=<file> [--dry-run]` in a Ragnos project.
//!
//! The output is returned as is. Arguments are passed straight to the process
//! (no shell), and the project folder must have been chosen in a native dialog.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{normalize_file_text, parse_spec_text, validate_spec};
use crate::db::error::PyroError;

/// Longest a `ragnos:make` run may take before it is stopped.
const MAKE_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RagnosMakeOutput {
    /// The command as a user would type it in the project folder.
    pub command: String,
    pub stdout: String,
    pub stderr: String,
    /// `None` when the process was stopped (timeout) or ended by a signal.
    pub exit_code: Option<i32>,
    pub timed_out: bool,
}

/// The command shown to the user for a spec saved as `file_name`.
pub fn command_line(file_name: &str, dry_run: bool) -> String {
    let quoted = if file_name.contains(char::is_whitespace) {
        format!("\"{file_name}\"")
    } else {
        file_name.to_string()
    };
    let mut command = format!("php spark ragnos:make --from-spec={quoted}");
    if dry_run {
        command.push_str(" --dry-run");
    }
    command
}

/// A file name safe to create inside a folder (no separators, ends in `.json`).
pub fn safe_file_name(name: &str) -> String {
    let base = Path::new(name)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("dataset.json");
    let clean: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let clean = clean.trim_start_matches('.').to_string();
    let clean = if clean.is_empty() {
        "dataset.json".to_string()
    } else {
        clean
    };
    if clean.to_ascii_lowercase().ends_with(".json") {
        clean
    } else {
        format!("{clean}.json")
    }
}

/// True if `dir` looks like a CodeIgniter 4 / Ragnos project (has `spark`).
pub fn is_ragnos_project(dir: &Path) -> bool {
    dir.join("spark").is_file()
}

/// Folder where PyroStudio writes the spec it passes to `ragnos:make`.
fn work_dir() -> PathBuf {
    std::env::temp_dir().join("pyrostudio-ragnos")
}

/// Validates `spec`, writes it to a temporary file and runs `ragnos:make`.
pub async fn run_make(
    project_dir: &Path,
    spec_text: &str,
    file_name: &str,
    dry_run: bool,
    php: Option<&str>,
) -> Result<RagnosMakeOutput, PyroError> {
    if !is_ragnos_project(project_dir) {
        return Err(PyroError::InvalidOperation(format!(
            "'{}' no parece un proyecto Ragnos: falta el archivo 'spark'.",
            project_dir.display()
        )));
    }
    let spec: Value = parse_spec_text(spec_text)?;
    let issues = validate_spec(&spec);
    if !issues.is_empty() {
        return Err(PyroError::InvalidOperation(format!(
            "La spec no es válida ({} problema(s)); corrígela antes de ejecutar ragnos:make.",
            issues.len()
        )));
    }

    let file_name = safe_file_name(file_name);
    let dir = work_dir();
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| PyroError::Io(format!("No se pudo crear {}: {e}", dir.display())))?;
    let spec_path = dir.join(&file_name);
    tokio::fs::write(&spec_path, normalize_file_text(spec_text))
        .await
        .map_err(|e| PyroError::Io(format!("No se pudo escribir la spec: {e}")))?;

    let php = php
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .unwrap_or("php");
    let mut command = tokio::process::Command::new(php);
    command
        .arg("spark")
        .arg("ragnos:make")
        .arg(format!("--from-spec={}", spec_path.display()))
        .current_dir(project_dir)
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    if dry_run {
        command.arg("--dry-run");
    }
    #[cfg(windows)]
    {
        // CREATE_NO_WINDOW: no console flashes over the app.
        command.creation_flags(0x0800_0000);
    }

    let shown = command_line(&spec_path.display().to_string(), dry_run);
    let child = command.output();
    match tokio::time::timeout(MAKE_TIMEOUT, child).await {
        Err(_) => Ok(RagnosMakeOutput {
            command: shown,
            stdout: String::new(),
            stderr: String::new(),
            exit_code: None,
            timed_out: true,
        }),
        Ok(Err(e)) => Err(PyroError::Io(format!(
            "No se pudo ejecutar '{php}': {e}. Revisa que PHP esté instalado y en el PATH."
        ))),
        Ok(Ok(output)) => Ok(RagnosMakeOutput {
            command: shown,
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            exit_code: output.status.code(),
            timed_out: false,
        }),
    }
}
