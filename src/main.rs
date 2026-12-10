mod editor;
mod plain;
mod tui;

use std::fs;
use std::ffi::OsString;
use std::path::PathBuf;
use std::process;
use std::env;

use chrono::Local;
use clap::Parser;

use rtime_core::config::{self, FavoritesSource};
use rtime_core::edit::seed_today_if_empty;
use rtime_core::model::{parse_timesheet, sort_timesheet_by_start};
use rtime_core::session::Session;
use tui::ThemeMode;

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

    /// Color theme: auto adapts to any terminal background [env: RTIME_THEME]
    #[arg(long, value_enum)]
    theme: Option<ThemeMode>,
}

const FILE_ENV_VAR: &str = "RTIME_FILE";
const THEME_ENV_VAR: &str = "RTIME_THEME";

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

/// `--theme` wins over `RTIME_THEME`, which wins over the default. An unrecognized
/// env value is a warning rather than an error, so a stale export never blocks
/// startup; an unrecognized `--theme` value is rejected by clap.
fn resolve_theme(theme: Option<ThemeMode>, env_theme: Option<OsString>) -> ThemeMode {
    if let Some(mode) = theme {
        return mode;
    }

    let Some(value) = env_theme.filter(|v| !v.is_empty()) else {
        return ThemeMode::default();
    };

    match value.to_str().and_then(ThemeMode::parse) {
        Some(mode) => mode,
        None => {
            eprintln!(
                "Ignoring {}={}: expected auto, dark, or light.",
                THEME_ENV_VAR,
                value.to_string_lossy()
            );
            ThemeMode::default()
        }
    }
}

fn main() {
    let cli = Cli::parse();
    let path = resolve_input_path(cli.file, env::var_os(FILE_ENV_VAR)).unwrap_or_else(|msg| {
        eprintln!("{msg}");
        process::exit(1);
    });

    if cli.plain {
        let contents = fs::read_to_string(&path).unwrap_or_else(|e| {
            eprintln!("Error reading '{}': {}", path.display(), e);
            process::exit(1);
        });
        let mut file = parse_timesheet(&contents).unwrap_or_else(|e| {
            eprintln!("Error parsing YAML file: {}", e);
            process::exit(1);
        });
        sort_timesheet_by_start(&mut file);
        seed_today_if_empty(&mut file, Local::now().date_naive(), Local::now().time());
        // Plain output has no color, so the theme is not resolved here at all —
        // a stale RTIME_THEME should not produce a warning about something this
        // run would ignore anyway.
        plain::evaluate(&file);
        return;
    }

    let mut session = Session::open(&path, Box::new(|| Local::now().naive_local()))
        .unwrap_or_else(|e| {
            eprintln!("{e}");
            process::exit(1);
        });
    session.set_favorites(FavoritesSource::new(config::config_path(
        env::var_os(config::CONFIG_ENV_VAR),
        env::var_os("XDG_CONFIG_HOME"),
        env::var_os("HOME"),
    )));
    let theme = resolve_theme(cli.theme, env::var_os(THEME_ENV_VAR));
    if let Err(e) = tui::run(session, cli.watch, theme) {
        eprintln!("TUI error: {}", e);
        process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::path::PathBuf;

    use super::{resolve_input_path, resolve_theme, ThemeMode};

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

    #[test]
    fn cli_theme_takes_precedence_over_env() {
        let resolved = resolve_theme(Some(ThemeMode::Dark), Some(OsString::from("light")));

        assert_eq!(resolved, ThemeMode::Dark);
    }

    #[test]
    fn env_theme_is_used_when_cli_theme_is_missing() {
        let resolved = resolve_theme(None, Some(OsString::from("light")));

        assert_eq!(resolved, ThemeMode::Light);
    }

    #[test]
    fn unknown_env_theme_falls_back_to_auto() {
        let resolved = resolve_theme(None, Some(OsString::from("solarized")));

        assert_eq!(resolved, ThemeMode::Auto);
    }

    #[test]
    fn missing_cli_and_env_theme_is_auto() {
        assert_eq!(resolve_theme(None, None), ThemeMode::Auto);
        assert_eq!(resolve_theme(None, Some(OsString::new())), ThemeMode::Auto);
    }
}
