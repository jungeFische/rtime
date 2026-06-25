use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::io;
use std::path::PathBuf;
use std::time::Duration;

use chrono::{Datelike, Local, NaiveDate, NaiveTime, Timelike};
use ratatui::{
    DefaultTerminal, Frame,
    crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Cell, List, ListItem, ListState, Paragraph, Row, Table, TableState},
};
use tui_input::backend::crossterm::EventHandler;
use tui_input::Input;

use crate::edit::{
    self, apply_pending_tag_add, build_list_items, clamp_break_minutes, collect_entry_metadata,
    ordered_selected_tags, parse_time_field, TimeSegment,
};
use crate::editor;
use crate::model::{
    collect_overlap_warnings, EntryValidation, Note, TimeEntry, TimesheetFile, format_hm,
    save_timesheet, validate_timesheet, validation_status_summary,
};
use crate::watcher::{FileWatch, WatchEvent};

// ---------------------------------------------------------------------------
// Enums & small types
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DateFilter {
    All,
    ThisWeek,
    Today,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Panel {
    Filters,
    Entries,
    Messages,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum TableView {
    Collapsed,
    DrillIn(NaiveDate),
}

struct FlatRow {
    date: NaiveDate,
    entry_index: usize,
    project: String,
    account: String,
    start: String,
    end_time: String,
    net_minutes: i64,
    billable: bool,
    description: String,
}

struct DaySummary {
    date: NaiveDate,
    entry_count: usize,
    total_minutes: i64,
    billable_minutes: i64,
    projects: String,
}

/// A visual row in the collapsed table — either a day header or a child entry.
#[derive(Clone)]
enum DisplayRow {
    Day(usize),
    Entry(usize),
}

struct FilterItem {
    label: String,
    kind: FilterKind,
}

#[derive(Clone)]
enum FilterKind {
    DateRadio(DateFilter),
    Tag(String),
    Project(String),
    BillableYes,
    BillableNo,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditField {
    Start,
    End,
    Break,
    Billable,
    Project,
    Account,
    Description,
    Tags,
}

impl EditField {
    fn label(self) -> &'static str {
        match self {
            Self::Start => "Start",
            Self::End => "End",
            Self::Break => "Break (min)",
            Self::Billable => "Billable",
            Self::Project => "Project",
            Self::Account => "Account",
            Self::Description => "Description",
            Self::Tags => "Tags",
        }
    }

    fn next(self) -> Self {
        match self {
            Self::Start => Self::End,
            Self::End => Self::Break,
            Self::Break => Self::Billable,
            Self::Billable => Self::Project,
            Self::Project => Self::Account,
            Self::Account => Self::Description,
            Self::Description => Self::Tags,
            Self::Tags => Self::Start,
        }
    }

    fn prev(self) -> Self {
        match self {
            Self::Start => Self::Tags,
            Self::End => Self::Start,
            Self::Break => Self::End,
            Self::Billable => Self::Break,
            Self::Project => Self::Billable,
            Self::Account => Self::Project,
            Self::Description => Self::Account,
            Self::Tags => Self::Description,
        }
    }

    fn apply(self, entry: &mut TimeEntry, value: &str) -> Result<(), String> {
        let value = value.trim();
        match self {
            Self::Start | Self::End => {
                chrono::NaiveTime::parse_from_str(value, "%H:%M")
                    .map_err(|_| format!("Invalid time '{value}', use HH:MM"))?;
                if matches!(self, Self::Start) {
                    entry.start = value.to_string();
                } else {
                    entry.end_time = value.to_string();
                }
            }
            Self::Break => {
                entry.break_mins = clamp_break_minutes(
                    value
                        .parse()
                        .map_err(|_| format!("Invalid break minutes '{value}'"))?,
                );
            }
            Self::Billable => match value.to_ascii_lowercase().as_str() {
                "true" | "yes" | "1" => entry.billable = true,
                "false" | "no" | "0" => entry.billable = false,
                _ => return Err(format!("Invalid billable value '{value}'")),
            },
            Self::Project => entry.project = value.to_string(),
            Self::Account => entry.account = value.to_string(),
            Self::Description => entry.description = value.to_string(),
            Self::Tags => {
                return Err("tags must be edited with the tag picker".to_string());
            }
        }
        Ok(())
    }

    fn apply_tags(entry: &mut TimeEntry, tags: Vec<String>) {
        entry.tags = tags;
    }
}

enum EditWidget {
    Time {
        time: NaiveTime,
        segment: TimeSegment,
        digit_buf: String,
    },
    BreakMinutes {
        minutes: u32,
        digit_buf: String,
    },
    BillableToggle {
        billable: bool,
    },
    ListSelect {
        items: Vec<String>,
        cursor: usize,
        custom: Option<Input>,
        list_state: ListState,
    },
    TagSelect {
        items: Vec<String>,
        selected: BTreeSet<String>,
        tag_order: Vec<String>,
        cursor: usize,
        add_input: Option<Input>,
        list_state: ListState,
    },
}

enum CommitPayload {
    Text(String),
    Tags(Vec<String>),
}

impl EditWidget {
    fn for_field(
        field: EditField,
        entry: &TimeEntry,
        all_projects: &[String],
        all_tags: &[String],
        all_accounts: &[String],
        all_descriptions: &[String],
    ) -> (Self, Option<String>) {
        match field {
            EditField::Start | EditField::End => {
                let raw = if matches!(field, EditField::Start) {
                    &entry.start
                } else {
                    &entry.end_time
                };
                let (time, warn) = parse_time_field(raw);
                (
                    Self::Time {
                        time,
                        segment: TimeSegment::Hour,
                        digit_buf: String::new(),
                    },
                    warn,
                )
            }
            EditField::Break => (
                Self::BreakMinutes {
                    minutes: entry.break_mins,
                    digit_buf: String::new(),
                },
                None,
            ),
            EditField::Billable => (
                Self::BillableToggle {
                    billable: entry.billable,
                },
                None,
            ),
            EditField::Project => (Self::list_select(all_projects, &entry.project), None),
            EditField::Account => (Self::list_select(all_accounts, &entry.account), None),
            EditField::Description => {
                (Self::list_select(all_descriptions, &entry.description), None)
            }
            EditField::Tags => {
                let mut items: Vec<String> = all_tags.to_vec();
                for tag in &entry.tags {
                    if !items.iter().any(|t| t == tag) {
                        items.push(tag.clone());
                    }
                }
                let selected: BTreeSet<String> = entry.tags.iter().cloned().collect();
                (
                    Self::TagSelect {
                        items,
                        selected,
                        tag_order: entry.tags.clone(),
                        cursor: 0,
                        add_input: None,
                        list_state: ListState::default().with_selected(Some(0)),
                    },
                    None,
                )
            }
        }
    }

    fn list_select(known: &[String], current: &str) -> Self {
        let (items, cursor) = build_list_items(known, current);
        let mut list_state = ListState::default();
        list_state.select(Some(cursor));
        Self::ListSelect {
            items,
            cursor,
            custom: None,
            list_state,
        }
    }

    fn overlay_height(&self) -> u16 {
        match self {
            Self::Time { .. } | Self::BreakMinutes { .. } | Self::BillableToggle { .. } => 3,
            Self::ListSelect { items, custom, .. } => {
                if custom.is_some() {
                    3
                } else {
                    (items.len() as u16 + 2).clamp(3, 8)
                }
            }
            Self::TagSelect { items, add_input, .. } => {
                if add_input.is_some() {
                    3
                } else {
                    (items.len() as u16 + 2).clamp(3, 8)
                }
            }
        }
    }

    fn commit_payload(&self) -> CommitPayload {
        match self {
            Self::Time { time, .. } => CommitPayload::Text(time.format("%H:%M").to_string()),
            Self::BreakMinutes { minutes, .. } => CommitPayload::Text(minutes.to_string()),
            Self::BillableToggle { billable } => {
                CommitPayload::Text(billable.to_string())
            }
            Self::ListSelect {
                items, cursor, custom, ..
            } => {
                if let Some(input) = custom {
                    CommitPayload::Text(input.value().to_string())
                } else if items.is_empty() {
                    CommitPayload::Text(String::new())
                } else {
                    CommitPayload::Text(items[*cursor].clone())
                }
            }
            Self::TagSelect {
                items,
                selected,
                tag_order,
                ..
            } => CommitPayload::Tags(ordered_selected_tags(tag_order, items, selected)),
        }
    }

    fn edit_hints(&self) -> &'static str {
        match self {
            Self::Time { .. } => {
                "←→:Segment  ↑↓:Adjust  0-9:Type  Esc:Cancel  Enter:Save  Tab:Next"
            }
            Self::BreakMinutes { .. } => {
                "↑↓:Adjust  0-9:Type  Esc:Cancel  Enter:Save  Tab:Next"
            }
            Self::BillableToggle { .. } => {
                "Space/Arrows:Toggle  Esc:Cancel  Enter:Save  Tab:Next"
            }
            Self::ListSelect { custom, .. } => {
                if custom.is_some() {
                    "Esc:Back  Enter:Save  Tab:Next"
                } else {
                    "↑↓:Select  a:New  Enter:Save  Tab:Next  Esc:Cancel"
                }
            }
            Self::TagSelect { add_input, .. } => {
                if add_input.is_some() {
                    "Esc:Back  Enter/Tab:Add tag"
                } else {
                    "↑↓:Nav  Space:Toggle  a:Add  Enter:Save  Tab:Next  Esc:Cancel"
                }
            }
        }
    }

    fn in_submode(&self) -> bool {
        matches!(
            self,
            Self::ListSelect {
                custom: Some(_),
                ..
            } | Self::TagSelect {
                add_input: Some(_),
                ..
            }
        )
    }

    fn cancel_submode(&mut self) {
        match self {
            Self::ListSelect { custom, .. } => *custom = None,
            Self::TagSelect { add_input, .. } => *add_input = None,
            _ => {}
        }
    }

    fn flush_submode_input(&mut self) {
        let Self::TagSelect {
            items,
            selected,
            tag_order,
            cursor,
            add_input,
            list_state,
            ..
        } = self
        else {
            return;
        };
        let Some(input) = add_input.take() else {
            return;
        };
        if let Some(idx) = apply_pending_tag_add(items, selected, tag_order, input.value()) {
            *cursor = idx;
            list_state.select(Some(idx));
        }
    }

    fn handle_key(&mut self, key: &event::KeyEvent, event: &Event) {
        match self {
            Self::Time {
                time,
                segment,
                digit_buf,
            } => handle_time_key(key, time, segment, digit_buf),
            Self::BreakMinutes { minutes, digit_buf } => {
                handle_break_key(key, minutes, digit_buf)
            }
            Self::BillableToggle { billable } => handle_billable_key(key, billable),
            Self::ListSelect {
                items,
                cursor,
                custom,
                list_state,
            } => handle_list_select_key(key, event, items, cursor, custom, list_state),
            Self::TagSelect {
                items,
                selected,
                tag_order,
                cursor,
                add_input,
                list_state,
                ..
            } => handle_tag_key(
                key,
                event,
                items,
                selected,
                tag_order,
                cursor,
                add_input,
                list_state,
            ),
        }
    }
}

fn handle_time_key(
    key: &event::KeyEvent,
    time: &mut NaiveTime,
    segment: &mut TimeSegment,
    digit_buf: &mut String,
) {
    match key.code {
        KeyCode::Left => {
            *segment = TimeSegment::Hour;
            digit_buf.clear();
        }
        KeyCode::Right => {
            *segment = TimeSegment::Minute;
            digit_buf.clear();
        }
        KeyCode::Up | KeyCode::Down => {
            let delta = if key.code == KeyCode::Up { 1 } else { -1 };
            *time = edit::adjust_time(*time, *segment, delta, key.modifiers.contains(KeyModifiers::SHIFT));
            digit_buf.clear();
        }
        KeyCode::Char(c) if c.is_ascii_digit() => {
            digit_buf.push(c);
            if digit_buf.len() > 2 {
                digit_buf.remove(0);
            }
            if let Ok(mut val) = digit_buf.parse::<u32>() {
                match segment {
                    TimeSegment::Hour => {
                        val = val.min(23);
                        if let Some(t) = time.with_hour(val) {
                            *time = t;
                        }
                    }
                    TimeSegment::Minute => {
                        val = val.min(59);
                        if let Some(t) = time.with_minute(val) {
                            *time = t;
                        }
                    }
                }
            }
        }
        _ => {}
    }
}

fn handle_break_key(
    key: &event::KeyEvent,
    minutes: &mut u32,
    digit_buf: &mut String,
) {
    match key.code {
        KeyCode::Up | KeyCode::Down => {
            let step = if key.modifiers.contains(KeyModifiers::SHIFT) {
                1
            } else {
                5
            };
            if key.code == KeyCode::Up {
                *minutes = clamp_break_minutes(minutes.saturating_add(step));
            } else {
                *minutes = minutes.saturating_sub(step);
            }
            digit_buf.clear();
        }
        KeyCode::Char(c) if c.is_ascii_digit() => {
            digit_buf.push(c);
            if digit_buf.len() > 3 {
                digit_buf.remove(0);
            }
            if let Ok(val) = digit_buf.parse::<u32>() {
                *minutes = clamp_break_minutes(val);
            }
        }
        _ => {}
    }
}

fn handle_billable_key(key: &event::KeyEvent, billable: &mut bool) {
    match key.code {
        KeyCode::Char(' ') | KeyCode::Up | KeyCode::Down | KeyCode::Left | KeyCode::Right => {
            *billable = !*billable;
        }
        _ => {}
    }
}

fn handle_list_select_key(
    key: &event::KeyEvent,
    event: &Event,
    items: &mut [String],
    cursor: &mut usize,
    custom: &mut Option<Input>,
    list_state: &mut ListState,
) {
    if let Some(input) = custom {
        input.handle_event(event);
        return;
    }

    match key.code {
        KeyCode::Up if *cursor > 0 => {
            *cursor -= 1;
            list_state.select(Some(*cursor));
        }
        KeyCode::Down if *cursor + 1 < items.len() => {
            *cursor += 1;
            list_state.select(Some(*cursor));
        }
        KeyCode::Char('a') => {
            let current = items.get(*cursor).cloned().unwrap_or_default();
            *custom = Some(current.into());
        }
        _ => {}
    }
}

fn handle_tag_key(
    key: &event::KeyEvent,
    event: &Event,
    items: &mut Vec<String>,
    selected: &mut BTreeSet<String>,
    tag_order: &mut Vec<String>,
    cursor: &mut usize,
    add_input: &mut Option<Input>,
    list_state: &mut ListState,
) {
    if let Some(input) = add_input {
        if key.code == KeyCode::Enter {
            if let Some(idx) = apply_pending_tag_add(items, selected, tag_order, input.value()) {
                *cursor = idx;
                list_state.select(Some(idx));
            }
            *add_input = None;
            return;
        }
        input.handle_event(event);
        return;
    }

    match key.code {
        KeyCode::Up if *cursor > 0 => {
            *cursor -= 1;
            list_state.select(Some(*cursor));
        }
        KeyCode::Down if *cursor + 1 < items.len() => {
            *cursor += 1;
            list_state.select(Some(*cursor));
        }
        KeyCode::Char(' ') => {
            if let Some(tag) = items.get(*cursor).cloned() {
                if !tag.is_empty() {
                    if selected.contains(&tag) {
                        selected.remove(&tag);
                    } else {
                        selected.insert(tag);
                    }
                }
            }
        }
        KeyCode::Char('a') => {
            *add_input = Some(String::new().into());
        }
        _ => {}
    }
}

fn apply_edit_payload(field: EditField, entry: &mut TimeEntry, payload: CommitPayload) -> Result<(), String> {
    match payload {
        CommitPayload::Text(value) => field.apply(entry, &value),
        CommitPayload::Tags(tags) => {
            EditField::apply_tags(entry, tags);
            Ok(())
        }
    }
}

struct EditState {
    date: NaiveDate,
    entry_index: usize,
    field: EditField,
    widget: EditWidget,
}

struct ReloadContext {
    date_filter: DateFilter,
    active_tags: BTreeSet<String>,
    active_projects: BTreeSet<String>,
    show_billable: bool,
    show_non_billable: bool,
    known_tags: BTreeSet<String>,
    known_projects: BTreeSet<String>,
    view: TableView,
    expanded_days: BTreeSet<NaiveDate>,
    selected_date: Option<NaiveDate>,
    selected_entry_index: Option<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AppMessageKind {
    Info,
    Warning,
    Error,
    Validation,
}

struct AppMessage {
    kind: AppMessageKind,
    text: String,
}

/// Width reserved for message number + separator (e.g. `12 │ `).
const MSG_PREFIX_WIDTH: usize = 5;

struct FlatMessageLine {
    text: String,
    kind: AppMessageKind,
}

fn wrap_text(text: &str, width: usize) -> Vec<String> {
    if width == 0 {
        return vec![text.to_string()];
    }
    let mut lines = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        if current.is_empty() {
            current = word.to_string();
        } else if current.len() + 1 + word.len() <= width {
            current.push(' ');
            current.push_str(word);
        } else {
            lines.push(current);
            current = word.to_string();
        }
    }
    if !current.is_empty() || lines.is_empty() {
        lines.push(current);
    }
    lines
}

fn message_kind_color(kind: AppMessageKind) -> Color {
    match kind {
        AppMessageKind::Error => Color::Red,
        AppMessageKind::Warning | AppMessageKind::Validation => Color::Yellow,
        AppMessageKind::Info => Color::Cyan,
    }
}

const MESSAGE_LOG_CAP: usize = 100;
const MESSAGES_PANEL_HEIGHT: u16 = 5;
const MESSAGES_VIEWPORT_LINES: u16 = 3;

fn flatten_message_log(log: &[AppMessage], width: usize) -> Vec<FlatMessageLine> {
    let content_width = width.saturating_sub(MSG_PREFIX_WIDTH);
    let mut items = Vec::new();
    for (i, msg) in log.iter().enumerate() {
        let num = i + 1;
        for (j, line) in wrap_text(&msg.text, content_width).into_iter().enumerate() {
            let text = if j == 0 {
                format!("{num:>2} │ {line}")
            } else {
                format!("    │ {line}")
            };
            items.push(FlatMessageLine {
                text,
                kind: msg.kind,
            });
        }
    }
    items
}

fn cap_message_log(log: &mut Vec<AppMessage>) {
    // Session messages are at the front; drop the oldest (furthest from 0)
    // while keeping validation lines at the end intact when possible.
    while log.len() > MESSAGE_LOG_CAP {
        if let Some(pos) = log.iter().rposition(|m| m.kind != AppMessageKind::Validation) {
            log.remove(pos);
        } else if let Some(pos) = log.iter().rposition(|m| m.kind == AppMessageKind::Validation) {
            log.remove(pos);
        } else {
            break;
        }
    }
}

fn validation_indicator_text(base: &str, total_invalid: usize, visible_invalid: usize) -> String {
    if visible_invalid < total_invalid {
        format!(
            "{base} ({} hidden by filters)",
            total_invalid - visible_invalid
        )
    } else {
        base.to_string()
    }
}

// ---------------------------------------------------------------------------
// App state
// ---------------------------------------------------------------------------

struct App {
    file: TimesheetFile,
    path: PathBuf,
    // Filters
    date_filter: DateFilter,
    active_tags: BTreeSet<String>,
    active_projects: BTreeSet<String>,
    show_billable: bool,
    show_non_billable: bool,
    // UI
    focus: Panel,
    filter_cursor: usize,
    // Table views
    view: TableView,
    table_state: TableState,
    collapsed_table_state: TableState,
    expanded_days: BTreeSet<NaiveDate>,
    // Derived data
    filtered_rows: Vec<FlatRow>,
    day_summaries: Vec<DaySummary>,
    display_rows: Vec<DisplayRow>,
    validation_issues: Vec<EntryValidation>,
    invalid_entries: HashSet<(NaiveDate, usize)>,
    // Reference
    all_tags: Vec<String>,
    all_projects: Vec<String>,
    all_accounts: Vec<String>,
    all_descriptions: Vec<String>,
    // Editing
    dirty: bool,
    edit: Option<EditState>,
    quit_pending: bool,
    message_log: Vec<AppMessage>,
    message_scroll_offset: usize,
    message_scroll_pending: bool,
    messages_panel_width: u16,
    messages_viewport_lines: u16,
    validation_summary: Option<String>,
    watch: FileWatch,
}

impl App {
    fn new(file: TimesheetFile, path: PathBuf, watch_enabled: bool) -> Self {
        let (all_tags, all_projects, all_accounts, all_descriptions) =
            collect_entry_metadata(&file);
        let watch = FileWatch::new(&path, watch_enabled);

        let mut app = App {
            file,
            path,
            date_filter: DateFilter::All,
            active_tags: all_tags.clone(),
            active_projects: all_projects.clone(),
            show_billable: true,
            show_non_billable: true,
            focus: Panel::Entries,
            filter_cursor: 0,
            view: TableView::Collapsed,
            table_state: TableState::default(),
            collapsed_table_state: TableState::default(),
            expanded_days: BTreeSet::new(),
            filtered_rows: Vec::new(),
            day_summaries: Vec::new(),
            display_rows: Vec::new(),
            validation_issues: Vec::new(),
            invalid_entries: HashSet::new(),
            all_tags: all_tags.iter().cloned().collect(),
            all_projects: all_projects.iter().cloned().collect(),
            all_accounts: all_accounts.iter().cloned().collect(),
            all_descriptions: all_descriptions.iter().cloned().collect(),
            dirty: false,
            edit: None,
            quit_pending: false,
            message_log: Vec::new(),
            message_scroll_offset: 0,
            message_scroll_pending: false,
            messages_panel_width: 80,
            messages_viewport_lines: MESSAGES_VIEWPORT_LINES,
            validation_summary: None,
            watch,
        };
        app.recompute();
        if !app.display_rows.is_empty() {
            app.collapsed_table_state.select(Some(0));
        }
        app
    }

    fn recompute(&mut self) {
        let today = Local::now().date_naive();
        let week_start =
            today - chrono::Duration::days(today.weekday().num_days_from_monday() as i64);
        let week_end = week_start + chrono::Duration::days(6);

        self.filtered_rows.clear();
        for (date, entries) in &self.file.days {
            match self.date_filter {
                DateFilter::All => {}
                DateFilter::Today => {
                    if *date != today {
                        continue;
                    }
                }
                DateFilter::ThisWeek => {
                    if *date < week_start || *date > week_end {
                        continue;
                    }
                }
            }
            for (entry_index, entry) in entries.iter().enumerate() {
                if !self.matches_entry(entry) {
                    continue;
                }
                self.filtered_rows.push(FlatRow {
                    date: *date,
                    entry_index,
                    project: entry.project.clone(),
                    account: entry.account.clone(),
                    start: entry.start.clone(),
                    end_time: entry.end_time.clone(),
                    net_minutes: entry.net_minutes(),
                    billable: entry.billable,
                    description: entry.description.clone(),
                });
            }
        }

        self.rebuild_day_summaries();
        self.rebuild_display_rows();
        self.clamp_selections();
        self.update_validation();
    }

    fn update_validation(&mut self) {
        let issues = validate_timesheet(&self.file);
        let changed = issues != self.validation_issues;
        self.validation_issues = issues;
        self.invalid_entries = self
            .validation_issues
            .iter()
            .map(|issue| (issue.date, issue.index))
            .collect();
        self.validation_summary = if self.invalid_entries.is_empty() {
            None
        } else {
            Some(self.build_validation_indicator())
        };
        if changed {
            self.sync_validation_messages();
        }
        self.clamp_messages_focus();
    }

    fn sync_validation_messages(&mut self) {
        // Remove old validation lines, then append fresh ones at the end so
        // session messages remain at the top where offset-0 shows them.
        self.message_log
            .retain(|m| m.kind != AppMessageKind::Validation);
        let warnings = collect_overlap_warnings(&self.file);
        for text in warnings {
            self.message_log.push(AppMessage {
                kind: AppMessageKind::Validation,
                text,
            });
        }
    }

    fn messages_panel_visible(&self) -> bool {
        !self.message_log.is_empty()
    }

    fn clamp_messages_focus(&mut self) {
        if self.focus == Panel::Messages && !self.messages_panel_visible() {
            self.focus = Panel::Entries;
        }
    }

    fn next_focus(&self, reverse: bool) -> Panel {
        let visible = self.messages_panel_visible();
        if reverse {
            match self.focus {
                Panel::Filters => {
                    if visible {
                        Panel::Messages
                    } else {
                        Panel::Entries
                    }
                }
                Panel::Entries => Panel::Filters,
                Panel::Messages => Panel::Entries,
            }
        } else {
            match self.focus {
                Panel::Filters => Panel::Entries,
                Panel::Entries => {
                    if visible {
                        Panel::Messages
                    } else {
                        Panel::Filters
                    }
                }
                Panel::Messages => Panel::Filters,
            }
        }
    }

    fn build_validation_indicator(&self) -> String {
        let base = validation_status_summary(&self.validation_issues);
        let visible_invalid = self
            .filtered_rows
            .iter()
            .filter(|row| self.invalid_entries.contains(&(row.date, row.entry_index)))
            .map(|row| (row.date, row.entry_index))
            .collect::<HashSet<_>>()
            .len();
        validation_indicator_text(&base, self.invalid_entries.len(), visible_invalid)
    }

    fn push_app_message(&mut self, kind: AppMessageKind, text: impl Into<String>) {
        // Prepend: session messages always go at index 0 so offset-0 shows
        // the latest action immediately. Validation lines live at the end.
        self.message_log.insert(
            0,
            AppMessage {
                kind,
                text: text.into(),
            },
        );
        cap_message_log(&mut self.message_log);
        self.message_scroll_pending = true;
        self.clamp_messages_focus();
    }

    fn message_line_count(&self, width: usize) -> usize {
        flatten_message_log(&self.message_log, width).len()
    }

    fn scroll_messages_panel(&mut self, direction: i8) {
        if self.message_log.is_empty() {
            return;
        }
        let width = self.messages_panel_width.max(1) as usize;
        let viewport = self.messages_viewport_lines.max(1) as usize;
        let max_offset = self.message_line_count(width).saturating_sub(viewport);
        if max_offset == 0 {
            return;
        }
        if direction < 0 {
            self.message_scroll_offset = self.message_scroll_offset.saturating_sub(1);
        } else {
            self.message_scroll_offset = (self.message_scroll_offset + 1).min(max_offset);
        }
    }

    fn is_invalid_entry(&self, date: NaiveDate, entry_index: usize) -> bool {
        self.invalid_entries.contains(&(date, entry_index))
    }

    fn rebuild_day_summaries(&mut self) {
        let mut by_date: BTreeMap<NaiveDate, (usize, i64, i64, BTreeSet<String>)> =
            BTreeMap::new();
        for row in &self.filtered_rows {
            let e = by_date.entry(row.date).or_default();
            e.0 += 1;
            e.1 += row.net_minutes;
            if row.billable {
                e.2 += row.net_minutes;
            }
            e.3.insert(row.project.clone());
        }
        self.day_summaries = by_date
            .into_iter()
            .map(|(date, (count, total, bill, projs))| DaySummary {
                date,
                entry_count: count,
                total_minutes: total,
                billable_minutes: bill,
                projects: projs.into_iter().collect::<Vec<_>>().join(", "),
            })
            .collect();
    }

    fn rebuild_display_rows(&mut self) {
        self.display_rows.clear();
        for (si, summary) in self.day_summaries.iter().enumerate() {
            self.display_rows.push(DisplayRow::Day(si));
            if self.expanded_days.contains(&summary.date) {
                for (ri, row) in self.filtered_rows.iter().enumerate() {
                    if row.date == summary.date {
                        self.display_rows.push(DisplayRow::Entry(ri));
                    }
                }
            }
        }
    }

    fn clamp_selections(&mut self) {
        // Collapsed view
        if let Some(sel) = self.collapsed_table_state.selected() {
            if sel >= self.display_rows.len() {
                self.collapsed_table_state.select(if self.display_rows.is_empty() {
                    None
                } else {
                    Some(self.display_rows.len() - 1)
                });
            }
        } else if !self.display_rows.is_empty() {
            self.collapsed_table_state.select(Some(0));
        }

        // Drill-in view
        if let TableView::DrillIn(date) = self.view {
            let count = self.filtered_rows.iter().filter(|r| r.date == date).count();
            if let Some(sel) = self.table_state.selected() {
                if sel >= count {
                    self.table_state
                        .select(if count == 0 { None } else { Some(count - 1) });
                }
            } else if count > 0 {
                self.table_state.select(Some(0));
            }
        }
    }

    fn matches_entry(&self, entry: &TimeEntry) -> bool {
        if entry.billable && !self.show_billable {
            return false;
        }
        if !entry.billable && !self.show_non_billable {
            return false;
        }
        if !self.active_projects.contains(&entry.project) {
            return false;
        }
        if !self.active_tags.is_empty() || !entry.tags.is_empty() {
            if !entry.tags.is_empty() && !entry.tags.iter().any(|t| self.active_tags.contains(t)) {
                return false;
            }
        }
        true
    }

    fn selected_day(&self) -> Option<NaiveDate> {
        let sel = self.collapsed_table_state.selected()?;
        let dr = self.display_rows.get(sel)?;
        match dr {
            DisplayRow::Day(si) => Some(self.day_summaries[*si].date),
            DisplayRow::Entry(ri) => Some(self.filtered_rows[*ri].date),
        }
    }

    fn collapsed_row_count(&self) -> usize {
        self.display_rows.len()
    }

    fn drill_in_entry_index(&self, date: NaiveDate, filtered_idx: usize) -> Option<usize> {
        self.filtered_rows
            .iter()
            .filter(|row| row.date == date)
            .nth(filtered_idx)
            .map(|row| row.entry_index)
    }

    fn drill_in_rows(&self, date: NaiveDate) -> Vec<&FlatRow> {
        self.filtered_rows.iter().filter(|r| r.date == date).collect()
    }

    fn summary(&self) -> (i64, i64, i64) {
        let mut total = 0i64;
        let mut billable = 0i64;
        for row in &self.filtered_rows {
            total += row.net_minutes;
            if row.billable {
                billable += row.net_minutes;
            }
        }
        (total, billable, total - billable)
    }

    // -- Filter sidebar helpers (unchanged) ----------------------------------

    fn build_filter_items(&self) -> Vec<FilterItem> {
        let mut items = Vec::new();

        items.push(FilterItem {
            label: " Date Range".to_string(),
            kind: FilterKind::DateRadio(DateFilter::All),
        });
        for (df, label) in [
            (DateFilter::All, "All"),
            (DateFilter::ThisWeek, "This week"),
            (DateFilter::Today, "Today"),
        ] {
            let marker = if self.date_filter == df { "◉" } else { "○" };
            items.push(FilterItem {
                label: format!("  {marker} {label}"),
                kind: FilterKind::DateRadio(df),
            });
        }

        items.push(FilterItem {
            label: String::new(),
            kind: FilterKind::DateRadio(DateFilter::All),
        });
        items.push(FilterItem {
            label: " Tags".to_string(),
            kind: FilterKind::Tag(String::new()),
        });
        for tag in &self.all_tags {
            let marker = if self.active_tags.contains(tag) { "☑" } else { "☐" };
            items.push(FilterItem {
                label: format!("  {marker} {tag}"),
                kind: FilterKind::Tag(tag.clone()),
            });
        }

        items.push(FilterItem {
            label: String::new(),
            kind: FilterKind::Project(String::new()),
        });
        items.push(FilterItem {
            label: " Projects".to_string(),
            kind: FilterKind::Project(String::new()),
        });
        for proj in &self.all_projects {
            let marker = if self.active_projects.contains(proj) { "☑" } else { "☐" };
            items.push(FilterItem {
                label: format!("  {marker} {proj}"),
                kind: FilterKind::Project(proj.clone()),
            });
        }

        items.push(FilterItem {
            label: String::new(),
            kind: FilterKind::BillableYes,
        });
        items.push(FilterItem {
            label: " Billable".to_string(),
            kind: FilterKind::BillableYes,
        });
        let yes_marker = if self.show_billable { "☑" } else { "☐" };
        items.push(FilterItem {
            label: format!("  {yes_marker} Yes"),
            kind: FilterKind::BillableYes,
        });
        let no_marker = if self.show_non_billable { "☑" } else { "☐" };
        items.push(FilterItem {
            label: format!("  {no_marker} No"),
            kind: FilterKind::BillableNo,
        });

        items
    }

    fn is_selectable_filter(item: &FilterItem) -> bool {
        match &item.kind {
            FilterKind::DateRadio(_) => item.label.contains('◉') || item.label.contains('○'),
            FilterKind::Tag(t) => !t.is_empty(),
            FilterKind::Project(p) => !p.is_empty(),
            FilterKind::BillableYes => item.label.contains('☑') || item.label.contains('☐'),
            FilterKind::BillableNo => true,
        }
    }

    fn selectable_indices(&self) -> Vec<usize> {
        self.build_filter_items()
            .iter()
            .enumerate()
            .filter(|(_, item)| Self::is_selectable_filter(item))
            .map(|(i, _)| i)
            .collect()
    }

    fn toggle_current_filter(&mut self) {
        let items = self.build_filter_items();
        let selectable = self.selectable_indices();
        if self.filter_cursor >= selectable.len() {
            return;
        }
        let idx = selectable[self.filter_cursor];
        let item = &items[idx];
        match &item.kind {
            FilterKind::DateRadio(df) => self.date_filter = *df,
            FilterKind::Tag(tag) => {
                if self.active_tags.contains(tag) {
                    self.active_tags.remove(tag);
                } else {
                    self.active_tags.insert(tag.clone());
                }
            }
            FilterKind::Project(proj) => {
                if self.active_projects.contains(proj) {
                    self.active_projects.remove(proj);
                } else {
                    self.active_projects.insert(proj.clone());
                }
            }
            FilterKind::BillableYes => self.show_billable = !self.show_billable,
            FilterKind::BillableNo => self.show_non_billable = !self.show_non_billable,
        }
        self.recompute();
    }

    fn refresh_metadata(&mut self) {
        let (all_tags, all_projects, all_accounts, all_descriptions) =
            collect_entry_metadata(&self.file);
        let old_tags: BTreeSet<String> = self.all_tags.iter().cloned().collect();
        let old_projects: BTreeSet<String> = self.all_projects.iter().cloned().collect();
        self.all_tags = all_tags.iter().cloned().collect();
        self.all_projects = all_projects.iter().cloned().collect();
        self.all_accounts = all_accounts.iter().cloned().collect();
        self.all_descriptions = all_descriptions.iter().cloned().collect();
        // Only auto-enable tags/projects that are brand-new; preserve user's filter choices.
        for tag in all_tags.difference(&old_tags) {
            self.active_tags.insert(tag.clone());
        }
        for proj in all_projects.difference(&old_projects) {
            self.active_projects.insert(proj.clone());
        }
        // Drop active entries that no longer exist.
        self.active_tags.retain(|t| all_tags.contains(t));
        self.active_projects.retain(|p| all_projects.contains(p));
    }

    fn start_edit(&mut self, date: NaiveDate, filtered_idx: usize) {
        let Some(entry_index) = self
            .drill_in_rows(date)
            .get(filtered_idx)
            .map(|row| row.entry_index)
        else {
            return;
        };
        let field = EditField::Start;
        let Some(entry) = self
            .file
            .days
            .get(&date)
            .and_then(|entries| entries.get(entry_index))
        else {
            return;
        };
        let (edit, warn) = self.edit_state_for_field(date, entry_index, field, entry);
        if let Some(msg) = warn {
            self.push_app_message(AppMessageKind::Warning, msg);
        }
        self.edit = Some(edit);
    }

    fn edit_state_for_field(
        &self,
        date: NaiveDate,
        entry_index: usize,
        field: EditField,
        entry: &TimeEntry,
    ) -> (EditState, Option<String>) {
        let (widget, warn) = EditWidget::for_field(
            field,
            entry,
            &self.all_projects,
            &self.all_tags,
            &self.all_accounts,
            &self.all_descriptions,
        );
        (
            EditState {
                date,
                entry_index,
                field,
                widget,
            },
            warn,
        )
    }

    fn cancel_edit(&mut self) {
        self.edit = None;
        self.maybe_retry_auto_reload();
    }

    fn commit_edit_field(&mut self, advance: bool) {
        let Some(edit) = self.edit.take() else {
            return;
        };
        let payload = edit.widget.commit_payload();
        let apply_result = self
            .file
            .days
            .get_mut(&edit.date)
            .and_then(|entries| entries.get_mut(edit.entry_index))
            .map(|entry| apply_edit_payload(edit.field, entry, payload));

        match apply_result {
            Some(Ok(())) => {
                self.dirty = true;
                self.quit_pending = false;
                self.refresh_metadata();
                self.recompute();
                if advance {
                    let field = edit.field.next();
                    if let Some(entry) = self
                        .file
                        .days
                        .get(&edit.date)
                        .and_then(|entries| entries.get(edit.entry_index))
                    {
                        let (next, warn) = self.edit_state_for_field(
                            edit.date,
                            edit.entry_index,
                            field,
                            entry,
                        );
                        if let Some(msg) = warn {
                            self.push_app_message(AppMessageKind::Warning, msg);
                        }
                        self.edit = Some(next);
                    }
                }
            }
            Some(Err(err)) => {
                self.push_app_message(AppMessageKind::Error, err);
                self.edit = Some(edit);
            }
            None => {
                self.push_app_message(AppMessageKind::Error, "Entry not found");
            }
        }
        if self.edit.is_none() {
            self.maybe_retry_auto_reload();
        }
    }

    /// Like `commit_edit_field` but moves to the previous field on success.
    fn commit_edit_field_prev(&mut self) {
        let Some(edit) = self.edit.take() else {
            return;
        };
        let payload = edit.widget.commit_payload();
        let apply_result = self
            .file
            .days
            .get_mut(&edit.date)
            .and_then(|entries| entries.get_mut(edit.entry_index))
            .map(|entry| apply_edit_payload(edit.field, entry, payload));

        match apply_result {
            Some(Ok(())) => {
                self.dirty = true;
                self.quit_pending = false;
                self.refresh_metadata();
                self.recompute();
                let field = edit.field.prev();
                if let Some(entry) = self
                    .file
                    .days
                    .get(&edit.date)
                    .and_then(|entries| entries.get(edit.entry_index))
                {
                    let (next, warn) = self.edit_state_for_field(
                        edit.date,
                        edit.entry_index,
                        field,
                        entry,
                    );
                    if let Some(msg) = warn {
                        self.push_app_message(AppMessageKind::Warning, msg);
                    }
                    self.edit = Some(next);
                }
            }
            Some(Err(err)) => {
                self.push_app_message(AppMessageKind::Error, err);
                self.edit = Some(edit);
            }
            None => {
                self.push_app_message(AppMessageKind::Error, "Entry not found");
            }
        }
        if self.edit.is_none() {
            self.maybe_retry_auto_reload();
        }
    }

    fn save(&mut self) -> io::Result<()> {
        save_timesheet(&self.path, &self.file)?;
        self.dirty = false;
        self.quit_pending = false;
        self.watch.note_write(&self.path);
        self.recompute();
        Ok(())
    }

    fn add_entry(&mut self, date: NaiveDate) {
        let entries = self.file.days.entry(date).or_default();
        entries.push(TimeEntry {
            project: String::new(),
            account: String::new(),
            start: "09:00".to_string(),
            end_time: "17:00".to_string(),
            break_mins: 0,
            billable: true,
            description: String::new(),
            tags: Vec::new(),
        });
        self.dirty = true;
        self.quit_pending = false;
        self.refresh_metadata();
        self.recompute();
        let count = self.drill_in_rows(date).len();
        if count > 0 {
            self.table_state.select(Some(count - 1));
        }
    }

    fn delete_selected_entry(&mut self, date: NaiveDate, filtered_idx: usize) {
        let Some(entry_index) = self
            .drill_in_rows(date)
            .get(filtered_idx)
            .map(|row| row.entry_index)
        else {
            return;
        };
        let Some(entries) = self.file.days.get_mut(&date) else {
            return;
        };
        if entry_index >= entries.len() {
            return;
        }
        entries.remove(entry_index);
        if entries.is_empty() {
            self.file.days.remove(&date);
            self.view = TableView::Collapsed;
            self.edit = None;
        }
        self.dirty = true;
        self.quit_pending = false;
        self.refresh_metadata();
        self.recompute();
        self.clamp_selections();
    }

    fn reload(&mut self) -> io::Result<()> {
        let ctx = self.snapshot_reload_context();
        let contents = std::fs::read_to_string(&self.path)?;
        let file: TimesheetFile = serde_saphyr::from_str(&contents)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
        self.file = file;

        let (all_tags, all_projects, all_accounts, all_descriptions) =
            collect_entry_metadata(&self.file);
        self.all_tags = all_tags.iter().cloned().collect();
        self.all_projects = all_projects.iter().cloned().collect();
        self.all_accounts = all_accounts.iter().cloned().collect();
        self.all_descriptions = all_descriptions.iter().cloned().collect();

        self.edit = None;
        self.dirty = false;
        self.quit_pending = false;
        self.restore_reload_context(ctx);
        self.watch.note_write(&self.path);
        Ok(())
    }

    fn try_auto_reload(&mut self) {
        if self.edit.is_some() {
            return;
        }
        if self.dirty {
            self.push_app_message(
                AppMessageKind::Warning,
                "Disk changed — save (s) or discard (q) before reload",
            );
            return;
        }
        match self.reload() {
            Ok(()) => self.push_app_message(AppMessageKind::Info, "Reloaded from disk"),
            Err(e) => self.push_app_message(AppMessageKind::Error, format!("Reload failed: {e}")),
        }
    }

    fn maybe_retry_auto_reload(&mut self) {
        if self.watch.has_unacknowledged_change() && self.edit.is_none() && !self.dirty {
            self.try_auto_reload();
        }
    }

    fn toggle_watch(&mut self) {
        let enabled = !self.watch.enabled();
        self.watch.set_enabled(enabled);
        self.push_app_message(
            AppMessageKind::Info,
            if enabled { "Watch on" } else { "Watch off" },
        );
    }

    fn snapshot_reload_context(&self) -> ReloadContext {
        let (selected_date, selected_entry_index) = match &self.view {
            TableView::DrillIn(date) => {
                let entry_index = self
                    .table_state
                    .selected()
                    .and_then(|sel| self.drill_in_entry_index(*date, sel));
                (Some(*date), entry_index)
            }
            TableView::Collapsed => {
                let Some(sel) = self.collapsed_table_state.selected() else {
                    return self.base_reload_context(None, None);
                };
                match self.display_rows.get(sel) {
                    Some(DisplayRow::Day(si)) => (
                        Some(self.day_summaries[*si].date),
                        None,
                    ),
                    Some(DisplayRow::Entry(ri)) => {
                        let row = &self.filtered_rows[*ri];
                        (Some(row.date), Some(row.entry_index))
                    }
                    None => (None, None),
                }
            }
        };

        self.base_reload_context(selected_date, selected_entry_index)
    }

    fn base_reload_context(
        &self,
        selected_date: Option<NaiveDate>,
        selected_entry_index: Option<usize>,
    ) -> ReloadContext {
        ReloadContext {
            date_filter: self.date_filter,
            active_tags: self.active_tags.clone(),
            active_projects: self.active_projects.clone(),
            show_billable: self.show_billable,
            show_non_billable: self.show_non_billable,
            known_tags: self.all_tags.iter().cloned().collect(),
            known_projects: self.all_projects.iter().cloned().collect(),
            view: self.view.clone(),
            expanded_days: self.expanded_days.clone(),
            selected_date,
            selected_entry_index,
        }
    }

    fn restore_reload_context(&mut self, ctx: ReloadContext) {
        self.date_filter = ctx.date_filter;
        self.show_billable = ctx.show_billable;
        self.show_non_billable = ctx.show_non_billable;

        self.active_tags = ctx.active_tags;
        for tag in &self.all_tags {
            if !ctx.known_tags.contains(tag) {
                self.active_tags.insert(tag.clone());
            }
        }

        self.active_projects = ctx.active_projects;
        for project in &self.all_projects {
            if !ctx.known_projects.contains(project) {
                self.active_projects.insert(project.clone());
            }
        }

        self.expanded_days = ctx
            .expanded_days
            .into_iter()
            .filter(|date| self.file.days.contains_key(date))
            .collect();

        self.view = match ctx.view {
            TableView::DrillIn(date) if self.file.days.contains_key(&date) => {
                TableView::DrillIn(date)
            }
            _ => TableView::Collapsed,
        };

        self.recompute();
        self.restore_selection(ctx.selected_date, ctx.selected_entry_index);
    }

    fn restore_selection(
        &mut self,
        selected_date: Option<NaiveDate>,
        selected_entry_index: Option<usize>,
    ) {
        let Some(date) = selected_date else {
            if !self.display_rows.is_empty() {
                self.collapsed_table_state.select(Some(0));
            }
            return;
        };

        match self.view {
            TableView::DrillIn(drill_date) => {
                if let Some(entry_index) = selected_entry_index {
                    for (sel, row) in self
                        .filtered_rows
                        .iter()
                        .filter(|row| row.date == drill_date)
                        .enumerate()
                    {
                        if row.entry_index == entry_index {
                            self.table_state.select(Some(sel));
                            return;
                        }
                    }
                }
                if self.drill_in_rows(drill_date).is_empty() {
                    self.table_state.select(None);
                } else {
                    self.table_state.select(Some(0));
                }
            }
            TableView::Collapsed => self.restore_collapsed_selection(date, selected_entry_index),
        }
    }

    fn restore_collapsed_selection(
        &mut self,
        date: NaiveDate,
        selected_entry_index: Option<usize>,
    ) {
        if let Some(entry_index) = selected_entry_index {
            for (sel, display_row) in self.display_rows.iter().enumerate() {
                if let DisplayRow::Entry(ri) = display_row {
                    let row = &self.filtered_rows[*ri];
                    if row.date == date && row.entry_index == entry_index {
                        self.collapsed_table_state.select(Some(sel));
                        return;
                    }
                }
            }
        }

        for (sel, display_row) in self.display_rows.iter().enumerate() {
            if let DisplayRow::Day(si) = display_row {
                if self.day_summaries[*si].date == date {
                    self.collapsed_table_state.select(Some(sel));
                    return;
                }
            }
        }

        if !self.display_rows.is_empty() {
            self.collapsed_table_state.select(Some(0));
        }
    }

    fn selected_entry_line(&self) -> Option<usize> {
        let (date, entry_index) = self.selected_file_entry()?;
        editor::entry_line_on_disk(&self.path, date, entry_index)
    }

    fn selected_file_entry(&self) -> Option<(NaiveDate, usize)> {
        match &self.view {
            TableView::DrillIn(date) => {
                let sel = self.table_state.selected()?;
                let entry_index = self.drill_in_entry_index(*date, sel)?;
                Some((*date, entry_index))
            }
            TableView::Collapsed => {
                let sel = self.collapsed_table_state.selected()?;
                match self.display_rows.get(sel)? {
                    DisplayRow::Entry(ri) => {
                        let row = self.filtered_rows.get(*ri)?;
                        Some((row.date, row.entry_index))
                    }
                    DisplayRow::Day(si) => {
                        let date = self.day_summaries.get(*si)?.date;
                        Some((date, 0))
                    }
                }
            }
        }
    }

    fn open_external_editor(&mut self, terminal: &mut DefaultTerminal) {
        let line = self.selected_entry_line();
        ratatui::restore();
        // Let the terminal fully leave the alternate screen before launching a GUI editor.
        std::thread::sleep(std::time::Duration::from_millis(250));
        let result = editor::spawn_editor(&self.path, line);
        std::thread::sleep(std::time::Duration::from_millis(100));
        *terminal = ratatui::init();

        match result {
            Ok(()) => match self.reload() {
                Ok(()) => self.push_app_message(AppMessageKind::Info, "Reloaded from disk"),
                Err(e) => self.push_app_message(AppMessageKind::Error, format!("Reload failed: {e}")),
            },
            Err(e) => self.push_app_message(AppMessageKind::Error, format!("Editor failed: {e}")),
        }
    }
}

// ---------------------------------------------------------------------------
// Entry point & event loop
// ---------------------------------------------------------------------------

pub fn run(file: TimesheetFile, path: PathBuf, watch: bool) -> io::Result<()> {
    let mut terminal = ratatui::init();
    let result = run_loop(&mut terminal, App::new(file, path, watch));
    ratatui::restore();
    result
}

fn handle_edit_key(app: &mut App, key: &event::KeyEvent, event: &Event) {
    if key.code == KeyCode::Esc {
        if let Some(edit) = &mut app.edit {
            if edit.widget.in_submode() {
                edit.widget.cancel_submode();
                return;
            }
        }
        app.cancel_edit();
        return;
    }

    if key.code == KeyCode::Enter {
        if let Some(edit) = &mut app.edit {
            if matches!(edit.widget, EditWidget::TagSelect { add_input: Some(_), .. }) {
                edit.widget.handle_key(key, event);
                return;
            }
        }
        app.commit_edit_field(false);
        return;
    }

    if matches!(
        key.code,
        KeyCode::Tab | KeyCode::BackTab
    ) {
        if let Some(edit) = &mut app.edit {
            edit.widget.flush_submode_input();
        }
    }

    match key.code {
        KeyCode::Tab => {
            if key.modifiers.contains(KeyModifiers::SHIFT) {
                app.commit_edit_field_prev();
            } else {
                app.commit_edit_field(true);
            }
            return;
        }
        KeyCode::BackTab => {
            app.commit_edit_field_prev();
            return;
        }
        _ => {}
    }

    if let Some(edit) = &mut app.edit {
        edit.widget.handle_key(key, event);
    }
}

fn run_loop(terminal: &mut DefaultTerminal, mut app: App) -> io::Result<()> {
    const POLL_MS: u64 = 200;

    loop {
        terminal.draw(|f| draw(f, &mut app))?;

        if event::poll(Duration::from_millis(POLL_MS))? {
            if let Event::Key(key) = event::read()? {
                if key.kind != KeyEventKind::Press {
                    continue;
                }

                if app.edit.is_some() {
                    handle_edit_key(&mut app, &key, &Event::Key(key));
                    continue;
                }

                if app.focus == Panel::Messages && !app.message_log.is_empty() {
                    match key.code {
                        KeyCode::Char('[') | KeyCode::PageUp | KeyCode::Up | KeyCode::Char('k') => {
                            app.scroll_messages_panel(-1);
                            continue;
                        }
                        KeyCode::Char(']') | KeyCode::PageDown | KeyCode::Down | KeyCode::Char('j') => {
                            app.scroll_messages_panel(1);
                            continue;
                        }
                        _ => {}
                    }
                }

                // `q` and Ctrl-C always quit (with unsaved-changes guard)
                if key.code == KeyCode::Char('q')
                    || (key.code == KeyCode::Char('c')
                        && key.modifiers.contains(KeyModifiers::CONTROL))
                {
                    if app.dirty && !app.quit_pending {
                        app.quit_pending = true;
                        app.push_app_message(
                            AppMessageKind::Warning,
                            "Unsaved changes — press q again to quit",
                        );
                        continue;
                    }
                    return Ok(());
                }

                match key.code {
                KeyCode::Esc => match &app.view {
                    TableView::DrillIn(_) => {
                        app.view = TableView::Collapsed;
                    }
                    TableView::Collapsed => return Ok(()),
                },

                KeyCode::Backspace => {
                    if matches!(app.view, TableView::DrillIn(_)) {
                        app.view = TableView::Collapsed;
                    }
                }

                KeyCode::Tab | KeyCode::BackTab => {
                    app.focus = app.next_focus(key.code == KeyCode::BackTab);
                }

                KeyCode::Up | KeyCode::Char('k') => match app.focus {
                    Panel::Entries => {
                        let state = match &app.view {
                            TableView::Collapsed => &mut app.collapsed_table_state,
                            TableView::DrillIn(_) => &mut app.table_state,
                        };
                        if let Some(sel) = state.selected() {
                            if sel > 0 {
                                state.select(Some(sel - 1));
                            }
                        }
                    }
                    Panel::Filters => {
                        if app.filter_cursor > 0 {
                            app.filter_cursor -= 1;
                        }
                    }
                    Panel::Messages => {
                        app.scroll_messages_panel(-1);
                    }
                },

                KeyCode::Down | KeyCode::Char('j') => match app.focus {
                    Panel::Entries => match &app.view {
                        TableView::Collapsed => {
                            if let Some(sel) = app.collapsed_table_state.selected() {
                                if sel + 1 < app.collapsed_row_count() {
                                    app.collapsed_table_state.select(Some(sel + 1));
                                }
                            }
                        }
                        TableView::DrillIn(date) => {
                            let count = app.drill_in_rows(*date).len();
                            if let Some(sel) = app.table_state.selected() {
                                if sel + 1 < count {
                                    app.table_state.select(Some(sel + 1));
                                }
                            }
                        }
                    },
                    Panel::Filters => {
                        let max = app.selectable_indices().len();
                        if app.filter_cursor + 1 < max {
                            app.filter_cursor += 1;
                        }
                    }
                    Panel::Messages => {
                        app.scroll_messages_panel(1);
                    }
                },

                KeyCode::Enter => match app.focus {
                    Panel::Filters => app.toggle_current_filter(),
                    Panel::Entries => match &app.view {
                        TableView::Collapsed => {
                            if let Some(date) = app.selected_day() {
                                app.view = TableView::DrillIn(date);
                                app.table_state.select(Some(0));
                            }
                        }
                        TableView::DrillIn(date) => {
                            if let Some(sel) = app.table_state.selected() {
                                app.start_edit(*date, sel);
                            }
                        }
                    },
                    Panel::Messages => {}
                },

                KeyCode::Char(' ') => match app.focus {
                    Panel::Filters => app.toggle_current_filter(),
                    Panel::Entries => {
                        if matches!(app.view, TableView::Collapsed) {
                            if let Some(date) = app.selected_day() {
                                if app.expanded_days.contains(&date) {
                                    app.expanded_days.remove(&date);
                                } else {
                                    app.expanded_days.insert(date);
                                }
                                app.rebuild_display_rows();
                                app.clamp_selections();
                            }
                        }
                    }
                    Panel::Messages => {}
                },

                KeyCode::Char('a') => {
                    app.date_filter = DateFilter::All;
                    app.recompute();
                }
                KeyCode::Char('w') => {
                    app.date_filter = DateFilter::ThisWeek;
                    app.recompute();
                }
                KeyCode::Char('d') => {
                    app.date_filter = DateFilter::Today;
                    app.recompute();
                }

                KeyCode::Char('e') => {
                    if app.focus == Panel::Entries {
                        if app.dirty {
                            app.push_app_message(
                                AppMessageKind::Warning,
                                "Unsaved changes — save first (s) or quit without saving (q)",
                            );
                        } else {
                            app.open_external_editor(terminal);
                        }
                    }
                }

                KeyCode::Char('s') => {
                    match app.save() {
                        Ok(()) => app.push_app_message(AppMessageKind::Info, "Saved"),
                        Err(e) => app.push_app_message(AppMessageKind::Error, format!("Save failed: {e}")),
                    }
                }

                KeyCode::Char('n') => {
                    if app.focus == Panel::Entries {
                        if let TableView::DrillIn(date) = app.view {
                            app.add_entry(date);
                        }
                    }
                }

                KeyCode::Char('x') => {
                    if app.focus == Panel::Entries {
                        if let TableView::DrillIn(date) = app.view {
                            if let Some(sel) = app.table_state.selected() {
                                app.delete_selected_entry(date, sel);
                            }
                        }
                    }
                }

                KeyCode::Char('W') => {
                    app.toggle_watch();
                }

                _ => {}
            }
            }
        }

        if app.watch.enabled() {
            if let WatchEvent::Changed = app.watch.poll(&app.path) {
                app.try_auto_reload();
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Drawing
// ---------------------------------------------------------------------------

fn draw(f: &mut Frame, app: &mut App) {
    let area = f.area();
    let outer = Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).split(area);
    let main = Layout::horizontal([Constraint::Length(22), Constraint::Min(1)]).split(outer[0]);

    draw_filters(f, app, main[0]);
    draw_right(f, app, main[1]);
    draw_summary(f, app, outer[1]);
}

fn draw_filters(f: &mut Frame, app: &App, area: Rect) {
    let block = Block::default()
        .title(" Filters ")
        .borders(Borders::ALL)
        .border_style(if app.focus == Panel::Filters {
            Style::default().fg(Color::Cyan)
        } else {
            Style::default().fg(Color::DarkGray)
        });

    let items = app.build_filter_items();
    let selectable = app.selectable_indices();

    let list_items: Vec<ListItem> = items
        .iter()
        .enumerate()
        .map(|(i, item)| {
            let is_cursor = app.focus == Panel::Filters
                && selectable.get(app.filter_cursor).copied() == Some(i);
            let style = if is_cursor {
                Style::default().bg(Color::DarkGray).fg(Color::White)
            } else if item.label.starts_with(' ')
                && !item.label.starts_with("  ")
                && !item.label.is_empty()
            {
                Style::default()
                    .fg(Color::Yellow)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            };
            ListItem::new(Line::from(item.label.clone())).style(style)
        })
        .collect();

    let list = List::new(list_items).block(block);
    f.render_widget(list, area);
}

fn draw_right(f: &mut Frame, app: &mut App, area: Rect) {
    let has_notes = !app.file.notes.is_empty();
    let has_messages = app.messages_panel_visible();

    let messages_height = if has_messages {
        MESSAGES_PANEL_HEIGHT
    } else {
        0
    };
    let mut notes_height = if has_notes {
        (app.file.notes.len() as u16 + 2).min(8)
    } else {
        0
    };
    if notes_height > 0 && messages_height > 0 {
        notes_height = notes_height.min(area.height.saturating_sub(messages_height + 1));
    }

    let mut constraints = vec![Constraint::Min(1)];
    if notes_height > 0 {
        constraints.push(Constraint::Length(notes_height));
    }
    if messages_height > 0 {
        constraints.push(Constraint::Length(messages_height));
    }
    let chunks = Layout::vertical(constraints).split(area);

    match &app.view {
        TableView::Collapsed => draw_collapsed_table(f, app, chunks[0]),
        TableView::DrillIn(date) => draw_drill_in_table(f, app, *date, chunks[0]),
    }
    if app.edit.is_some() {
        draw_edit_overlay(f, app, chunks[0]);
    }

    let mut idx = 1;
    if notes_height > 0 {
        draw_notes(f, app, chunks[idx]);
        idx += 1;
    }
    if messages_height > 0 {
        draw_messages_panel(f, app, chunks[idx]);
    }
}

fn draw_collapsed_table(f: &mut Frame, app: &mut App, area: Rect) {
    let block = Block::default()
        .title(" Days ")
        .borders(Borders::ALL)
        .border_style(if app.focus == Panel::Entries {
            Style::default().fg(Color::Cyan)
        } else {
            Style::default().fg(Color::DarkGray)
        });

    let header = Row::new(vec![
        Cell::from(""),
        Cell::from("Date"),
        Cell::from("Entries"),
        Cell::from("Total"),
        Cell::from("Billable"),
        Cell::from("Non-bill."),
        Cell::from("Projects"),
    ])
    .style(
        Style::default()
            .fg(Color::Yellow)
            .add_modifier(Modifier::BOLD),
    )
    .bottom_margin(1);

    let rows: Vec<Row> = app
        .display_rows
        .iter()
        .map(|dr| match dr {
            DisplayRow::Day(si) => {
                let s = &app.day_summaries[*si];
                let expanded = app.expanded_days.contains(&s.date);
                let marker = if expanded { "▼" } else { "▶" };
                let non_bill = s.total_minutes - s.billable_minutes;
                Row::new(vec![
                    Cell::from(marker),
                    Cell::from(s.date.format("%a %d.%m").to_string()),
                    Cell::from(format!("{}", s.entry_count)),
                    Cell::from(format_hm(s.total_minutes)),
                    Cell::from(format_hm(s.billable_minutes))
                        .style(Style::default().fg(Color::Green)),
                    Cell::from(format_hm(non_bill)).style(Style::default().fg(Color::Red)),
                    Cell::from(s.projects.clone()),
                ])
                .style(Style::default().add_modifier(Modifier::BOLD))
            }
            DisplayRow::Entry(ri) => {
                let row = &app.filtered_rows[*ri];
                let bill = if row.billable { "✓" } else { "✗" };
                let bill_style = if row.billable {
                    Style::default().fg(Color::Green)
                } else {
                    Style::default().fg(Color::Red)
                };
                let row_style = if app.is_invalid_entry(row.date, row.entry_index) {
                    Style::default().fg(Color::Red)
                } else {
                    Style::default().fg(Color::White)
                };
                Row::new(vec![
                    Cell::from(""),
                    Cell::from(format!("  {} – {}", row.start, row.end_time)),
                    Cell::from(format_hm(row.net_minutes)),
                    Cell::from(bill).style(bill_style),
                    Cell::from(row.project.clone()),
                    Cell::from(row.account.clone()),
                    Cell::from(row.description.clone()),
                ])
                .style(row_style)
            }
        })
        .collect();

    let widths = [
        Constraint::Length(1),
        Constraint::Length(12),
        Constraint::Length(9),
        Constraint::Length(9),
        Constraint::Length(9),
        Constraint::Length(9),
        Constraint::Min(10),
    ];

    let table = Table::new(rows, widths)
        .header(header)
        .block(block)
        .row_highlight_style(
            Style::default()
                .bg(Color::DarkGray)
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol("▶ ");

    f.render_stateful_widget(table, area, &mut app.collapsed_table_state);
}

fn draw_drill_in_table(f: &mut Frame, app: &mut App, date: NaiveDate, area: Rect) {
    let title = format!(" Entries — {} ", date.format("%A, %d.%m.%Y"));
    let block = Block::default()
        .title(title)
        .borders(Borders::ALL)
        .border_style(if app.focus == Panel::Entries {
            Style::default().fg(Color::Cyan)
        } else {
            Style::default().fg(Color::DarkGray)
        });

    let header = Row::new(vec![
        Cell::from("Start"),
        Cell::from("End"),
        Cell::from("Net"),
        Cell::from("$"),
        Cell::from("Project"),
        Cell::from("Account"),
        Cell::from("Description"),
    ])
    .style(
        Style::default()
            .fg(Color::Yellow)
            .add_modifier(Modifier::BOLD),
    )
    .bottom_margin(1);

    let rows: Vec<Row> = app
        .filtered_rows
        .iter()
        .filter(|r| r.date == date)
        .map(|row| {
            let bill = if row.billable { "✓" } else { "✗" };
            let bill_style = if row.billable {
                Style::default().fg(Color::Green)
            } else {
                Style::default().fg(Color::Red)
            };
            let row_style = if app.is_invalid_entry(row.date, row.entry_index) {
                Style::default().fg(Color::Red)
            } else {
                Style::default()
            };
            Row::new(vec![
                Cell::from(row.start.clone()),
                Cell::from(row.end_time.clone()),
                Cell::from(format_hm(row.net_minutes)),
                Cell::from(bill).style(bill_style),
                Cell::from(row.project.clone()),
                Cell::from(row.account.clone()),
                Cell::from(row.description.clone()),
            ])
            .style(row_style)
        })
        .collect();

    let widths = [
        Constraint::Length(5),
        Constraint::Length(5),
        Constraint::Length(9),
        Constraint::Length(1),
        Constraint::Length(14),
        Constraint::Length(16),
        Constraint::Min(10),
    ];

    let table = Table::new(rows, widths)
        .header(header)
        .block(block)
        .row_highlight_style(
            Style::default()
                .bg(Color::DarkGray)
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol("▶ ");

    f.render_stateful_widget(table, area, &mut app.table_state);
}

fn draw_edit_overlay(f: &mut Frame, app: &App, area: Rect) {
    let Some(edit) = &app.edit else {
        return;
    };

    let height = edit.widget.overlay_height();
    let overlay_area =
        Layout::vertical([Constraint::Min(1), Constraint::Length(height)]).split(area)[1];
    let block = Block::default()
        .title(format!(" Edit: {} ", edit.field.label()))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Yellow));

    match &edit.widget {
        EditWidget::Time {
            time,
            segment,
            ..
        } => {
            let h = format!("{:02}", time.hour());
            let m = format!("{:02}", time.minute());
            let highlight = Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD);
            let normal = Style::default().fg(Color::White);
            let line = match segment {
                TimeSegment::Hour => Line::from(vec![
                    Span::styled(format!("[{h}]"), highlight),
                    Span::styled(":", normal),
                    Span::styled(m, normal),
                ]),
                TimeSegment::Minute => Line::from(vec![
                    Span::styled(h, normal),
                    Span::styled(":", normal),
                    Span::styled(format!("[{m}]"), highlight),
                ]),
            };
            let paragraph = Paragraph::new(line).block(block);
            f.render_widget(paragraph, overlay_area);
        }
        EditWidget::BreakMinutes { minutes, .. } => {
            let highlight = Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD);
            let line = Line::from(vec![
                Span::raw("Break: "),
                Span::styled(format!("[{minutes}]"), highlight),
                Span::raw(" min"),
            ]);
            let paragraph = Paragraph::new(line).block(block);
            f.render_widget(paragraph, overlay_area);
        }
        EditWidget::BillableToggle { billable } => {
            let yes_style = if *billable {
                Style::default()
                    .fg(Color::Green)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(Color::DarkGray)
            };
            let no_style = if *billable {
                Style::default().fg(Color::DarkGray)
            } else {
                Style::default()
                    .fg(Color::Red)
                    .add_modifier(Modifier::BOLD)
            };
            let line = Line::from(vec![
                Span::styled(if *billable { "[Yes]" } else { " Yes " }, yes_style),
                Span::raw("  "),
                Span::styled(if *billable { " No " } else { "[No]" }, no_style),
            ]);
            let paragraph = Paragraph::new(line).block(block);
            f.render_widget(paragraph, overlay_area);
        }
        EditWidget::ListSelect {
            items,
            cursor,
            custom,
            list_state,
        } => {
            if let Some(input) = custom {
                let width = overlay_area.width.saturating_sub(2) as usize;
                let scroll = input.visual_scroll(width);
                let paragraph = Paragraph::new(input.value())
                    .style(Style::default().fg(Color::White))
                    .scroll((0, scroll as u16))
                    .block(block.title(format!(" Edit: {} (new) ", edit.field.label())));
                f.render_widget(paragraph, overlay_area);
                let x = input.visual_cursor().max(scroll) - scroll + 1;
                f.set_cursor_position((overlay_area.x + x as u16, overlay_area.y + 1));
            } else {
                let list_items: Vec<ListItem> = items
                    .iter()
                    .enumerate()
                    .map(|(i, item)| {
                        let prefix = if i == *cursor { "▶ " } else { "  " };
                        let label = if item.is_empty() { "(none)" } else { item.as_str() };
                        ListItem::new(format!("{prefix}{label}"))
                    })
                    .collect();
                let list = List::new(list_items)
                    .block(block)
                    .highlight_style(
                        Style::default()
                            .bg(Color::DarkGray)
                            .add_modifier(Modifier::BOLD),
                    );
                let mut state = list_state.clone();
                state.select(Some(*cursor));
                f.render_stateful_widget(list, overlay_area, &mut state);
            }
        }
        EditWidget::TagSelect {
            items,
            selected,
            cursor,
            add_input,
            list_state,
            ..
        } => {
            if let Some(input) = add_input {
                let width = overlay_area.width.saturating_sub(2) as usize;
                let scroll = input.visual_scroll(width);
                let paragraph = Paragraph::new(input.value())
                    .style(Style::default().fg(Color::White))
                    .scroll((0, scroll as u16))
                    .block(block.title(" Edit: Tags (add) "));
                f.render_widget(paragraph, overlay_area);
                let x = input.visual_cursor().max(scroll) - scroll + 1;
                f.set_cursor_position((overlay_area.x + x as u16, overlay_area.y + 1));
            } else {
                let list_items: Vec<ListItem> = items
                    .iter()
                    .enumerate()
                    .map(|(i, tag)| {
                        let marker = if selected.contains(tag) { "☑" } else { "☐" };
                        let prefix = if i == *cursor { "▶" } else { " " };
                        ListItem::new(format!(" {prefix} {marker} {tag}"))
                    })
                    .collect();
                let list = List::new(list_items)
                    .block(block.title(" Edit: Tags "))
                    .highlight_style(
                        Style::default()
                            .bg(Color::DarkGray)
                            .add_modifier(Modifier::BOLD),
                    );
                let mut state = list_state.clone();
                state.select(Some(*cursor));
                f.render_stateful_widget(list, overlay_area, &mut state);
            }
        }
    }
}

fn draw_notes(f: &mut Frame, app: &App, area: Rect) {
    let block = Block::default()
        .title(" Notes ")
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::DarkGray));

    let items: Vec<ListItem> = app
        .file
        .notes
        .iter()
        .map(|note| match note {
            Note::Text(s) => ListItem::new(format!("  • {s}")),
            Note::Todo { text, done } => {
                let marker = if *done { "☑" } else { "☐" };
                let style = if *done {
                    Style::default().fg(Color::DarkGray)
                } else {
                    Style::default()
                };
                ListItem::new(format!("  {marker} {text}")).style(style)
            }
        })
        .collect();

    let list = List::new(items).block(block);
    f.render_widget(list, area);
}

fn draw_summary(f: &mut Frame, app: &App, area: Rect) {
    let (total, billable, non_billable) = app.summary();

    let hints = if let Some(edit) = &app.edit {
        edit.widget.edit_hints()
    } else {
        match &app.view {
            TableView::Collapsed => {
                "q:Quit  Tab:Focus  ↑↓:Nav  Space:Expand  Enter:Detail  e:Edit  a/w/d:Date  W:Watch"
            }
            TableView::DrillIn(_) => {
                "q:Quit  Esc:Back  ↑↓:Nav  Enter:Edit  n:New  x:Delete  s:Save  e:Ext  W:Watch"
            }
        }
    };

    let mut spans = vec![
        Span::raw(if app.dirty { " *" } else { "  " }),
    ];
    if app.watch.enabled() {
        spans.push(Span::styled("W● ", Style::default().fg(Color::Cyan)));
    }
    spans.extend([
        Span::raw(" Total: "),
        Span::styled(
            format_hm(total),
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw("  │  Billable: "),
        Span::styled(format_hm(billable), Style::default().fg(Color::Green)),
        Span::raw("  │  Non-billable: "),
        Span::styled(format_hm(non_billable), Style::default().fg(Color::Red)),
        Span::raw("  │  "),
        Span::styled(
            format!("{} entries", app.filtered_rows.len()),
            Style::default().fg(Color::Gray),
        ),
        Span::raw("  │  "),
        Span::styled(hints, Style::default().fg(Color::Gray)),
    ]);

    if let Some(summary) = &app.validation_summary {
        spans.push(Span::raw("  │  "));
        spans.push(Span::styled(
            format!("⚠ {summary}"),
            Style::default().fg(Color::Yellow),
        ));
    }

    let text = Line::from(spans);
    let bar = Paragraph::new(text).style(Style::default().bg(Color::Black));
    f.render_widget(bar, area);
}

fn draw_messages_panel(f: &mut Frame, app: &mut App, area: Rect) {
    if area.height == 0 || area.width == 0 {
        return;
    }

    let inner_width = area.width.saturating_sub(2).max(1) as usize;
    app.messages_panel_width = inner_width as u16;
    let viewport = area.height.saturating_sub(2).max(1) as usize;
    app.messages_viewport_lines = viewport as u16;

    let lines = flatten_message_log(&app.message_log, inner_width);
    let overflow = lines.len() > viewport;

    if app.message_scroll_pending {
        app.message_scroll_offset = 0;
        app.message_scroll_pending = false;
    }

    let max_offset = lines.len().saturating_sub(viewport);
    if app.message_scroll_offset > max_offset {
        app.message_scroll_offset = max_offset;
    }

    let offset = app.message_scroll_offset;

    let title = if overflow {
        let start = offset + 1;
        let end = (offset + viewport).min(lines.len());
        format!(" Messages {start}-{end}/{} (↑↓) ", lines.len())
    } else if lines.is_empty() {
        " Messages ".to_string()
    } else {
        format!(" Messages 1-{}/{} ", lines.len(), lines.len())
    };

    let block = Block::default()
        .title(title)
        .borders(Borders::ALL)
        .border_style(if app.focus == Panel::Messages {
            Style::default().fg(Color::Cyan)
        } else {
            Style::default().fg(Color::DarkGray)
        });

    let items: Vec<ListItem> = lines
        .iter()
        .skip(offset)
        .take(viewport)
        .map(|line| {
            ListItem::new(line.text.as_str())
                .style(Style::default().fg(message_kind_color(line.kind)))
        })
        .collect();

    let list = List::new(items).block(block);
    f.render_widget(list, area);
}

#[cfg(test)]
mod bar_tests {
    use super::*;

    #[test]
    fn validation_indicator_text_no_hidden() {
        let text = validation_indicator_text("2 overlapping entries on Tue 24.06.2026", 2, 2);
        assert_eq!(text, "2 overlapping entries on Tue 24.06.2026");
    }

    #[test]
    fn validation_indicator_text_with_hidden() {
        let text = validation_indicator_text("2 overlapping entries on Tue 24.06.2026", 2, 1);
        assert_eq!(
            text,
            "2 overlapping entries on Tue 24.06.2026 (1 hidden by filters)"
        );
    }

    #[test]
    fn wrap_text_splits_long_lines() {
        let lines = wrap_text("one two three four five", 10);
        assert_eq!(lines, vec!["one two", "three four", "five"]);
    }

    #[test]
    fn flatten_message_log_wraps_and_numbers() {
        let log = vec![
            AppMessage {
                kind: AppMessageKind::Info,
                text: "Saved".into(),
            },
            AppMessage {
                kind: AppMessageKind::Error,
                text: "one two three four five".into(),
            },
        ];
        let lines = flatten_message_log(&log, 14);
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[0].text, " 1 │ Saved");
        assert_eq!(lines[1].text, " 2 │ one two");
        assert_eq!(lines[2].text, "    │ three");
        assert_eq!(lines[3].text, "    │ four five");
    }

    #[test]
    fn cap_message_log_drops_oldest() {
        // Session messages are at the front; cap drops the last (oldest) session
        // message, so msg 100 (last) is dropped and msg 0..99 survive.
        let mut log: Vec<AppMessage> = (0..MESSAGE_LOG_CAP + 1)
            .map(|i| AppMessage {
                kind: AppMessageKind::Info,
                text: format!("msg {i}"),
            })
            .collect();
        cap_message_log(&mut log);
        assert_eq!(log.len(), MESSAGE_LOG_CAP);
        assert_eq!(log[0].text, "msg 0");
        assert_eq!(log.last().unwrap().text, "msg 99");
    }

    #[test]
    fn cap_message_log_trims_validation_when_only_validation() {
        let mut log: Vec<AppMessage> = (0..MESSAGE_LOG_CAP + 1)
            .map(|i| AppMessage {
                kind: AppMessageKind::Validation,
                text: format!("overlap {i}"),
            })
            .collect();
        cap_message_log(&mut log);
        assert_eq!(log.len(), MESSAGE_LOG_CAP);
        assert_eq!(log[0].text, "overlap 0");
        assert_eq!(log.last().unwrap().text, "overlap 99");
    }
}
