mod edit;
mod editor;
mod model;
mod plain;
mod tui;
mod watcher;

use std::fs;
use std::path::PathBuf;
use std::process;

use clap::Parser;

use model::TimesheetFile;

#[derive(Parser)]
#[command(name = "rtime", about = "Evaluate YAML-based time tracking files")]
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

    let file: TimesheetFile = serde_saphyr::from_str(&contents).unwrap_or_else(|e| {
        eprintln!("Error parsing YAML file: {}", e);
        process::exit(1);
    });

    if file.days.is_empty() && file.notes.is_empty() {
        println!("No entries found.");
        return;
    }

    if cli.plain {
        plain::evaluate(&file);
    } else {
        if let Err(e) = tui::run(file, cli.file, cli.watch) {
            eprintln!("TUI error: {}", e);
            process::exit(1);
        }
    }
}
