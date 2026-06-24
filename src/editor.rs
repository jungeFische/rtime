use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use chrono::NaiveDate;

#[derive(Debug, Clone, PartialEq, Eq)]
struct EditorSpec {
    program: String,
    args: Vec<String>,
}

/// Resolve editor command from `RTIME_EDITOR`, then `VISUAL`, then `EDITOR`, then `vi`.
pub fn resolve_editor_command() -> io::Result<String> {
    for var in ["RTIME_EDITOR", "VISUAL", "EDITOR"] {
        if let Ok(value) = std::env::var(var) {
            if !value.trim().is_empty() {
                return Ok(value);
            }
        }
    }
    Ok("vi".to_string())
}

pub fn spawn_editor(path: &Path, line: Option<usize>) -> io::Result<()> {
    let cmd = build_editor_command(path, line)?;
    let program = cmd.get_program().to_string_lossy().into_owned();
    let is_gui = is_gui_editor(&program);

    #[cfg(target_os = "macos")]
    let activation = if is_gui {
        let app_name = gui_editor_app_name(&program).map(str::to_string);
        Some(std::thread::spawn(move || {
            for _ in 0..20 {
                std::thread::sleep(Duration::from_millis(250));
                if let Some(ref name) = app_name {
                    activate_gui_app(name);
                }
            }
        }))
    } else {
        None
    };

    let status = run_editor_command(cmd, is_gui).map_err(|e| {
        io::Error::new(
            io::ErrorKind::NotFound,
            format!("Failed to launch editor: {e}"),
        )
    })?;

    #[cfg(target_os = "macos")]
    if let Some(handle) = activation {
        handle.join().ok();
    }

    if !status.success() {
        return Err(io::Error::new(
            io::ErrorKind::Other,
            format!("Editor exited with status {status}"),
        ));
    }
    Ok(())
}

fn run_editor_command(mut cmd: Command, is_gui: bool) -> io::Result<std::process::ExitStatus> {
    #[cfg(target_os = "macos")]
    if is_gui {
        return run_via_shell(cmd);
    }

    cmd.status()
}

#[cfg(target_os = "macos")]
fn run_via_shell(cmd: Command) -> io::Result<std::process::ExitStatus> {
    let mut argv: Vec<String> = vec![cmd.get_program().to_string_lossy().into_owned()];
    argv.extend(
        cmd.get_args()
            .map(|arg| arg.to_string_lossy().into_owned()),
    );
    let script = format!(
        "exec {}",
        shlex::try_join(argv.iter().map(String::as_str))
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e.to_string()))?
    );
    Command::new("sh").arg("-c").arg(script).status()
}

#[cfg(target_os = "macos")]
fn activate_gui_app(app_name: &str) {
    let _ = Command::new("open").arg("-a").arg(app_name).status();
}

#[cfg(target_os = "macos")]
fn gui_editor_app_name(program: &str) -> Option<&'static str> {
    match program_basename(program) {
        "code" => Some("Visual Studio Code"),
        "cursor" => Some("Cursor"),
        "codium" => Some("VSCodium"),
        _ => None,
    }
}

pub fn build_editor_command(path: &Path, line: Option<usize>) -> io::Result<Command> {
    let command = resolve_editor_command()?;
    let spec = parse_editor_spec(&command)?;
    Ok(configure_command(&spec, path, line))
}

fn parse_editor_spec(command: &str) -> io::Result<EditorSpec> {
    let parts = shlex::split(command).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("Invalid editor command: {command:?}"),
        )
    })?;
    let Some(program) = parts.first().cloned() else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Editor command is empty",
        ));
    };
    Ok(EditorSpec {
        program,
        args: parts.into_iter().skip(1).collect(),
    })
}

fn configure_command(spec: &EditorSpec, path: &Path, line: Option<usize>) -> Command {
    let mut args = spec.args.clone();
    let base = program_basename(&spec.program);
    let abs_path = absolute_path(path);

    if is_gui_editor_base(base) {
        if needs_wait(&spec.program) && !args.iter().any(|arg| arg == "--wait") {
            args.push("--wait".to_string());
        }
        #[cfg(target_os = "macos")]
        if !args.iter().any(|arg| {
            matches!(arg.as_str(), "--new-window" | "-n" | "--reuse-window" | "-r")
        }) {
            args.push("--new-window".to_string());
        }
    }

    let mut cmd = Command::new(&spec.program);

    if let Some(line) = line {
        match base {
            "code" | "cursor" | "codium" => {
                for arg in &args {
                    cmd.arg(arg);
                }
                cmd.arg("--goto")
                    .arg(format!("{}:{}:1", abs_path.display(), line));
                return cmd;
            }
            "vim" | "nvim" | "vi" => {
                for arg in &args {
                    cmd.arg(arg);
                }
                cmd.arg(format!("+{line}"));
                cmd.arg(&abs_path);
                return cmd;
            }
            "emacs" | "emacsclient" => {
                for arg in &args {
                    cmd.arg(arg);
                }
                cmd.arg(format!("+{line}:1"));
                cmd.arg(&abs_path);
                return cmd;
            }
            "subl" | "subl-text" => {
                for arg in &args {
                    cmd.arg(arg);
                }
                cmd.arg(format!("{}:{line}", abs_path.display()));
                return cmd;
            }
            _ => {}
        }
    }

    for arg in &args {
        cmd.arg(arg);
    }
    cmd.arg(abs_path);
    cmd
}

fn absolute_path(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    })
}

fn needs_wait(program: &str) -> bool {
    is_gui_editor_base(program_basename(program))
}

fn is_gui_editor(program: &str) -> bool {
    is_gui_editor_base(program_basename(program))
}

fn is_gui_editor_base(base: &str) -> bool {
    matches!(base, "code" | "cursor" | "codium" | "subl" | "subl-text")
}

fn program_basename(program: &str) -> &str {
    Path::new(program)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(program)
}

/// Find the 1-based line number of a day's entry in raw YAML text.
pub fn entry_line_in_file(contents: &str, date: NaiveDate, mut entry_index: usize) -> Option<usize> {
    let date_key = format!("{date}:");
    let mut in_date = false;

    for (index, line) in contents.lines().enumerate() {
        let trimmed = line.trim();

        if !in_date {
            if trimmed == date_key {
                in_date = true;
            }
            continue;
        }

        if !line.starts_with(' ') && !line.is_empty() {
            break;
        }

        if trimmed.starts_with("- ") {
            if entry_index == 0 {
                return Some(index + 1);
            }
            entry_index -= 1;
        }
    }

    None
}

pub fn date_line_in_file(contents: &str, date: NaiveDate) -> Option<usize> {
    let date_key = format!("{date}:");
    for (index, line) in contents.lines().enumerate() {
        if line.trim() == date_key {
            return Some(index + 1);
        }
    }
    None
}

pub fn entry_line_on_disk(path: &Path, date: NaiveDate, entry_index: usize) -> Option<usize> {
    let contents = std::fs::read_to_string(path).ok()?;
    entry_line_in_file(&contents, date, entry_index)
        .or_else(|| date_line_in_file(&contents, date))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_editor_spec_splits_flags() {
        let spec = parse_editor_spec("code --wait").unwrap();
        assert_eq!(spec.program, "code");
        assert_eq!(spec.args, vec!["--wait".to_string()]);
    }

    #[test]
    fn parse_editor_spec_handles_quoted_args() {
        let spec = parse_editor_spec(r#"code --wait "my file.yaml""#).unwrap();
        assert_eq!(spec.program, "code");
        assert_eq!(
            spec.args,
            vec!["--wait".to_string(), "my file.yaml".to_string()]
        );
    }

    #[test]
    fn auto_wait_is_added_for_code() {
        let spec = EditorSpec {
            program: "code".to_string(),
            args: Vec::new(),
        };
        let cmd = configure_command(&spec, Path::new("timesheet.yaml"), None);
        let args = command_args(&cmd);
        assert_eq!(args[0], "code");
        assert!(args.contains(&"--wait".to_string()));
        assert!(args.last().unwrap().ends_with("timesheet.yaml"));
    }

    #[test]
    fn goto_line_for_code_uses_file_line_format() {
        let spec = EditorSpec {
            program: "code".to_string(),
            args: Vec::new(),
        };
        let cmd = configure_command(&spec, Path::new("timesheet.yaml"), Some(42));
        let args = command_args(&cmd);
        assert_eq!(args[0], "code");
        assert!(args.contains(&"--wait".to_string()));
        let goto = args
            .iter()
            .find(|arg| arg.contains(":42:1"))
            .expect("goto argument");
        assert!(goto.ends_with("timesheet.yaml:42:1"));
        assert!(!args.iter().any(|arg| arg == "timesheet.yaml"));
    }

    #[test]
    fn goto_line_for_vim() {
        let spec = EditorSpec {
            program: "nvim".to_string(),
            args: Vec::new(),
        };
        let cmd = configure_command(&spec, Path::new("timesheet.yaml"), Some(7));
        let args = command_args(&cmd);
        assert_eq!(
            args,
            vec![
                "nvim".to_string(),
                "+7".to_string(),
                absolute_path(Path::new("timesheet.yaml"))
                    .display()
                    .to_string(),
            ]
        );
    }

    #[test]
    fn entry_line_in_file_finds_second_entry() {
        let contents = "\
2026-06-24:
  - project: Alpha
    start: \"08:00\"
  - project: Beta
    start: \"09:00\"
";
        let date = NaiveDate::from_ymd_opt(2026, 6, 24).unwrap();
        assert_eq!(entry_line_in_file(contents, date, 0), Some(2));
        assert_eq!(entry_line_in_file(contents, date, 1), Some(4));
    }

    fn command_args(cmd: &Command) -> Vec<String> {
        let mut args = Vec::new();
        args.push(
            cmd.get_program()
                .to_str()
                .expect("program")
                .to_string(),
        );
        for arg in cmd.get_args() {
            args.push(arg.to_str().expect("arg").to_string());
        }
        args
    }
}
