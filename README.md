# rtime

A command-line tool for evaluating YAML-based time tracking files. rtime provides an interactive terminal UI (TUI) and a plain-text output mode.

## Quick start

```bash
rtime examples/timesheet.yaml
rtime --plain examples/timesheet.yaml
rtime --watch examples/timesheet.yaml
```

## Installation

Team members can install pre-built binaries from GitLab:

```bash
curl -fsSL "https://gitlab.com/your-group/rtime/-/raw/main/scripts/install.sh" \
  | RTIME_GITLAB_PROJECT=your-group/rtime bash
```

Replace `your-group/rtime` with your GitLab project path. For private projects, see [docs/installation.md](docs/installation.md).

Developers with Rust installed can also run:

```bash
cargo install --git git@gitlab.com:your-group/rtime.git --tag v0.1.0
```

## Documentation

- [Installation guide](docs/installation.md) — team install
- [Release guide](docs/releasing.md) — versioning, changelog, CI releases
- [Usage guide](docs/usage.md) — YAML format, TUI keys, entry creation flow, VS Code snippets
- [Architecture](docs/architecture.md) — developer reference

## License

Copyright (C) 2026 Theo Thomas Weiss <theo@m1theo.org>

rtime is free software: you can redistribute it and/or modify it under the
terms of the GNU General Public License as published by the Free Software
Foundation, either version 3 of the License, or (at your option) any later
version. See [LICENSE](LICENSE) for the full text.
