mod edit;
mod editor;
mod model;
mod plain;
mod tui;
mod watcher;

use std::fs;
use std::path::PathBuf;
use std::process;

use chrono::Local;
use clap::Parser;

use edit::seed_today_if_empty;
use model::TimesheetFile;

#[derive(Parser)]
#[command(name = "rtime", version, about = "Evaluate YAML-based time tracking files")]
struct Cli {
    /// Path to the timesheet YAML file
    file: PathBuf,

    /// Use plain text output instead of the interactive TUI
    #[arg(long)]
    plain: bool,

    /// Watch the file for external changes and reload automatically
    #[arg(short, long)]
    watch: bool,
}

fn main() {
    let cli = Cli::parse();

    let contents = fs::read_to_string(&cli.file).unwrap_or_else(|e| {
        eprintln!("Error reading '{}': {}", cli.file.display(), e);
        process::exit(1);
    });

    let mut file: TimesheetFile = serde_saphyr::from_str(&contents).unwrap_or_else(|e| {
        eprintln!("Error parsing YAML file: {}", e);
        process::exit(1);
    });

    let today = Local::now().date_naive();
    let now = Local::now().time();
    let seeded = seed_today_if_empty(&mut file, today, now);

    if cli.plain {
        plain::evaluate(&file);
    } else if let Err(e) = tui::run(file, cli.file, cli.watch, seeded) {
        eprintln!("TUI error: {}", e);
        process::exit(1);
    }
}
