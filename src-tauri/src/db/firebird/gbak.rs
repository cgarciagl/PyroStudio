//! Discovery of a locally installed Firebird command-line backup utility.
//!
//! This module only locates and identifies gbak; it does not execute backups.
//! Native backups remain separate from PyroStudio's portable SQL dump/transfer.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use tokio::process::Command;
use tokio::time::timeout;

const PROBE_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GbakInstallation {
    pub executable: PathBuf,
    /// Version line reported by the gbak -z probe.
    pub version: String,
}

/// Finds the first usable local gbak executable in PATH or conventional
/// Firebird installation directories. A candidate is accepted only after
/// its own version banner has been verified.
pub async fn detect_gbak() -> Option<GbakInstallation> {
    for executable in candidate_paths() {
        if !executable.is_file() {
            continue;
        }
        if let Some(version) = probe_version(&executable).await {
            return Some(GbakInstallation {
                executable,
                version,
            });
        }
    }
    None
}

async fn probe_version(executable: &Path) -> Option<String> {
    // Firebird documents that gbak -z prints the version and then exits
    // with status 1 because the backup/restore filenames are missing.
    // Validate the banner rather than the exit status.
    let output = timeout(
        PROBE_TIMEOUT,
        Command::new(executable)
            .arg("-z")
            .kill_on_drop(true)
            .output(),
    )
    .await
    .ok()?
    .ok()?;

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    parse_version_banner(&stdout, &stderr)
}

fn parse_version_banner(stdout: &str, stderr: &str) -> Option<String> {
    stdout
        .lines()
        .chain(stderr.lines())
        .map(str::trim)
        .find(|line| {
            let lower = line.to_ascii_lowercase();
            lower.contains("gbak") && lower.contains("version")
        })
        .map(str::to_owned)
}

fn executable_name() -> &'static str {
    if cfg!(windows) {
        "gbak.exe"
    } else {
        "gbak"
    }
}

fn add_root_candidates(root: &Path, executable: &str, candidates: &mut Vec<PathBuf>) {
    candidates.push(root.join(executable));
    candidates.push(root.join("bin").join(executable));
}

fn candidate_paths() -> Vec<PathBuf> {
    let executable = executable_name();
    let mut candidates = Vec::new();

    if let Some(path) = std::env::var_os("PATH") {
        candidates.extend(std::env::split_paths(&path).map(|dir| dir.join(executable)));
    }

    for variable in ["FIREBIRD_HOME", "FIREBIRD"] {
        if let Some(root) = std::env::var_os(variable) {
            add_root_candidates(Path::new(&root), executable, &mut candidates);
        }
    }

    #[cfg(windows)]
    {
        for variable in ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"] {
            if let Some(program_files) = std::env::var_os(variable) {
                let firebird_root = PathBuf::from(program_files).join("Firebird");
                if let Ok(entries) = std::fs::read_dir(firebird_root) {
                    for entry in entries.flatten() {
                        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                            add_root_candidates(&entry.path(), executable, &mut candidates);
                        }
                    }
                }
            }
        }
    }

    #[cfg(target_os = "macos")]
    {
        for root in [
            "/Library/Frameworks/Firebird.framework/Versions/A",
            "/Library/Frameworks/Firebird.framework/Versions/Current",
            "/opt/homebrew",
            "/usr/local",
        ] {
            add_root_candidates(Path::new(root), executable, &mut candidates);
        }
    }

    #[cfg(target_os = "linux")]
    {
        for root in [
            "/opt/firebird",
            "/usr/lib/firebird",
            "/usr/lib/firebird/4.0",
            "/usr/lib/firebird/5.0",
            "/usr/local",
        ] {
            add_root_candidates(Path::new(root), executable, &mut candidates);
        }
    }

    let mut seen = HashSet::new();
    candidates.retain(|candidate| seen.insert(candidate.clone()));
    candidates
}

#[cfg(test)]
mod tests {
    use super::{add_root_candidates, parse_version_banner};
    use std::path::Path;

    #[test]
    fn parses_gbak_version_even_when_command_reports_an_error() {
        let stdout = "gbak:gbak version LI-V5.0.2.1613 Firebird 5.0";
        let stderr = "gbak: ERROR:requires both input and output filenames";
        assert_eq!(
            parse_version_banner(stdout, stderr).as_deref(),
            Some("gbak:gbak version LI-V5.0.2.1613 Firebird 5.0")
        );
    }

    #[test]
    fn rejects_output_without_a_gbak_version_banner() {
        assert!(parse_version_banner("not a Firebird utility", "access denied").is_none());
    }

    #[test]
    fn checks_install_root_and_bin_directory() {
        let mut candidates = Vec::new();
        add_root_candidates(Path::new("/opt/firebird"), "gbak", &mut candidates);
        assert_eq!(
            candidates,
            vec![
                Path::new("/opt/firebird/gbak").to_path_buf(),
                Path::new("/opt/firebird/bin/gbak").to_path_buf(),
            ]
        );
    }
}
