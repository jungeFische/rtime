mod edit;
mod editor;
mod model;
mod plain;
mod tui;
mod watcher;

use std::fs;
use std::ffi::OsString;
use std::path::PathBuf;
use std::process;
use std::env;

use chrono::Local;
use clap::Parser;

use edit::seed_today_if_empty;
use model::{sort_timesheet_by_start, TimesheetFile};

#[derive(Parser)]
#[command(name = "rtime", version, about = "Evaluate YAML-based time tracking files")]
struct Cli {
    /// Path to the timesheet YAML file
    file: Option<PathBuf>,

    /// Use plain text output instead of the interactive TUI
    #[arg(long)]
    plain: bool,

    /// Watch the file for external changes and reload automatically
    #[arg(short, long)]
    watch: bool,
}

const FILE_ENV_VAR: &str = "RTIME_FILE";

fn resolve_input_path(file: Option<PathBuf>, env_file: Option<OsString>) -> Result<PathBuf, String> {
    if let Some(path) = file {
        return Ok(path);
    }

    if let Some(value) = env_file
        && !value.is_empty()
    {
        return Ok(PathBuf::from(value));
    }

    Err(format!(
        "No input file provided. Pass a filename argument or set {}.",
        FILE_ENV_VAR
    ))
}

fn main() {
    let cli = Cli::parse();
    let path = resolve_input_path(cli.file, env::var_os(FILE_ENV_VAR)).unwrap_or_else(|msg| {
        eprintln!("{msg}");
        process::exit(1);
    });

    let contents = fs::read_to_string(&path).unwrap_or_else(|e| {
        eprintln!("Error reading '{}': {}", path.display(), e);
        process::exit(1);
    });

    let mut file: TimesheetFile = serde_saphyr::from_str(&contents).unwrap_or_else(|e| {
        eprintln!("Error parsing YAML file: {}", e);
        process::exit(1);
    });
    sort_timesheet_by_start(&mut file);

    let today = Local::now().date_naive();
    let now = Local::now().time();
    let seeded = seed_today_if_empty(&mut file, today, now);

    if cli.plain {
        plain::evaluate(&file);
    } else if let Err(e) = tui::run(file, path, cli.watch, seeded) {
        eprintln!("TUI error: {}", e);
        process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::path::PathBuf;

    use super::resolve_input_path;

    #[test]
    fn cli_file_takes_precedence_over_env() {
        let cli_path = PathBuf::from("from_cli.yaml");
        let env_path = OsString::from("from_env.yaml");

        let resolved = resolve_input_path(Some(cli_path.clone()), Some(env_path)).expect("resolve");

        assert_eq!(resolved, cli_path);
    }

    #[test]
    fn env_is_used_when_cli_file_is_missing() {
        let env_path = OsString::from("from_env.yaml");

        let resolved = resolve_input_path(None, Some(env_path)).expect("resolve");

        assert_eq!(resolved, PathBuf::from("from_env.yaml"));
    }

    #[test]
    fn missing_cli_and_env_returns_helpful_error() {
        let err = resolve_input_path(None, None).expect_err("missing file should error");

        assert!(err.contains("No input file provided"));
        assert!(err.contains("RTIME_FILE"));
    }
}
