use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::io;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use chrono::{Datelike, Local, NaiveDate, NaiveTime, Timelike};
use ratatui::{
    DefaultTerminal,
    crossterm::event::{self, Event, KeyCode, KeyModifiers},
    widgets::{ListState, TableState},
};
use tui_input::backend::crossterm::EventHandler;
use tui_input::Input;

use crate::edit::{
    self, apply_pending_tag_add, build_list_items, clamp_break_minutes, collect_entry_metadata,
    default_entry_times_at, last_entry_defaults, ordered_selected_tags, parse_time_field,
    TimeSegment,
};
use crate::editor;
use crate::model::{
    collect_overlap_warnings, EntryValidation, TimeEntry, TimesheetFile,
    save_timesheet, validate_timesheet, validation_status_summary,
};
use crate::watcher::FileWatch;

// ---------------------------------------------------------------------------
// Enums & small types
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DateFilter {
    All,
    ThisWeek,
    Today,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Panel {
    Filters,
    Entries,
    Notes,
    Messages,
}


pub(crate) struct FlatRow {
    pub(crate) date: NaiveDate,
    pub(crate) entry_index: usize,
    pub(crate) project: String,
    pub(crate) account: String,
    pub(crate) start: String,
    pub(crate) end_time: String,
    pub(crate) net_minutes: i64,
    pub(crate) break_mins: u32,
    pub(crate) billable: bool,
    pub(crate) description: String,
}

pub(crate) struct DaySummary {
    pub(crate) date: NaiveDate,
    pub(crate) entry_count: usize,
    pub(crate) total_minutes: i64,
    pub(crate) break_minutes: i64,
    pub(crate) billable_minutes: i64,
    pub(crate) projects: String,
}

/// A visual row in the collapsed table — either a day header or a child entry.
#[derive(Clone)]
pub(crate) enum DisplayRow {
    Day(usize),
    Entry(usize),
}

pub(crate) struct FilterItem {
    pub(crate) label: String,
    pub(crate) kind: FilterKind,
}

#[derive(Clone)]
pub(crate) enum FilterKind {
    DateRadio(DateFilter),
    Tag(String),
    Project(String),
    BillableYes,
    BillableNo,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EditField {
    Date,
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
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Date => "Date",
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
            Self::Date => Self::Start,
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
            Self::Date => Self::Date,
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

    /// Backward navigation within the creation flow: `Start` goes back to `Date`
    /// instead of wrapping to `Tags`.
    fn prev_in_creation_flow(self) -> Self {
        match self {
            Self::Start => Self::Date,
            other => other.prev(),
        }
    }

    fn apply(self, entry: &mut TimeEntry, value: &str) -> Result<(), String> {
        let value = value.trim();
        match self {
            Self::Date => {
                return Err("date changes are handled separately".to_string());
            }
            Self::Start | Self::End => {
                chrono::NaiveTime::parse_from_str(value, "%H:%M")
                    .map_err(|_| format!("Invalid time '{value}', use HH:MM"))?;
                if matches!(self, Self::Start) {
                    entry.start = value.to_string();
                } else {
                    entry.end_time = Some(value.to_string());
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

pub(crate) enum EditWidget {
    DateInput {
        input: Input,
    },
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
            EditField::Date => {
                unreachable!("Date widget is constructed directly in edit_state_for_field")
            }
            EditField::Start | EditField::End => {
                let end_fallback = Local::now().format("%H:%M").to_string();
                let raw = if matches!(field, EditField::Start) {
                    entry.start.as_str()
                } else {
                    entry.end_time.as_deref().unwrap_or(&end_fallback)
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

    pub(crate) fn overlay_height(&self) -> u16 {
        match self {
            Self::DateInput { .. } | Self::Time { .. } | Self::BreakMinutes { .. } | Self::BillableToggle { .. } => 3,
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
            Self::DateInput { input } => CommitPayload::Text(input.value().to_string()),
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

    pub(crate) fn edit_hints(&self) -> &'static str {
        match self {
            Self::DateInput { .. } => {
                "Type YYYY-MM-DD  Tab:Confirm  Esc:Discard & cancel"
            }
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

    pub(crate) fn in_submode(&self) -> bool {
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

    pub(crate) fn cancel_submode(&mut self) {
        match self {
            Self::ListSelect { custom, .. } => *custom = None,
            Self::TagSelect { add_input, .. } => *add_input = None,
            _ => {}
        }
    }

    pub(crate) fn flush_submode_input(&mut self) {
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

    pub(crate) fn handle_key(&mut self, key: &event::KeyEvent, event: &Event) {
        match self {
            Self::DateInput { input } => {
                input.handle_event(event);
            }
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
                TagSelection {
                    selected,
                    tag_order,
                },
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

struct TagSelection<'a> {
    selected: &'a mut BTreeSet<String>,
    tag_order: &'a mut Vec<String>,
}

fn handle_tag_key(
    key: &event::KeyEvent,
    event: &Event,
    items: &mut Vec<String>,
    tags: TagSelection<'_>,
    cursor: &mut usize,
    add_input: &mut Option<Input>,
    list_state: &mut ListState,
) {
    let TagSelection { selected, tag_order } = tags;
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
            if let Some(tag) = items.get(*cursor).cloned()
                && !tag.is_empty() {
                    if selected.contains(&tag) {
                        selected.remove(&tag);
                    } else {
                        selected.insert(tag);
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

pub(crate) struct EditState {
    pub(crate) date: NaiveDate,
    pub(crate) entry_index: usize,
    pub(crate) field: EditField,
    pub(crate) widget: EditWidget,
    pub(crate) creating: bool,
}

struct ReloadContext {
    date_filter: DateFilter,
    active_tags: BTreeSet<String>,
    active_projects: BTreeSet<String>,
    show_billable: bool,
    show_non_billable: bool,
    known_tags: BTreeSet<String>,
    known_projects: BTreeSet<String>,
    expanded_days: BTreeSet<NaiveDate>,
    selected_date: Option<NaiveDate>,
    selected_entry_index: Option<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum AppMessageKind {
    Info,
    Warning,
    Error,
    Validation,
}

pub(crate) enum FieldNavDirection {
    Stay,
    Next,
    Prev,
}

pub(crate) struct AppMessage {
    pub(crate) kind: AppMessageKind,
    pub(crate) text: String,
}

/// Width reserved for message number + separator (e.g. `12 │ `).
const MSG_PREFIX_WIDTH: usize = 5;

pub(crate) struct FlatMessageLine {
    pub(crate) text: String,
    pub(crate) kind: AppMessageKind,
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

const MESSAGE_LOG_CAP: usize = 100;
pub(crate) const MESSAGES_PANEL_HEIGHT: u16 = 5;
pub(crate) const MESSAGES_VIEWPORT_LINES: u16 = 3;

pub(crate) fn flatten_message_log(log: &[AppMessage], width: usize) -> Vec<FlatMessageLine> {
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

pub(crate) struct App {
    pub(crate) file: TimesheetFile,
    pub(crate) path: PathBuf,
    // Filters
    pub(crate) date_filter: DateFilter,
    pub(crate) active_tags: BTreeSet<String>,
    pub(crate) active_projects: BTreeSet<String>,
    pub(crate) show_billable: bool,
    pub(crate) show_non_billable: bool,
    // UI
    pub(crate) focus: Panel,
    pub(crate) filter_cursor: usize,
    // Table
    pub(crate) collapsed_table_state: TableState,
    pub(crate) expanded_days: BTreeSet<NaiveDate>,
    // Derived data
    pub(crate) filtered_rows: Vec<FlatRow>,
    pub(crate) day_summaries: Vec<DaySummary>,
    pub(crate) display_rows: Vec<DisplayRow>,
    pub(crate) validation_issues: Vec<EntryValidation>,
    pub(crate) invalid_entries: HashSet<(NaiveDate, usize)>,
    // Reference
    pub(crate) all_tags: Vec<String>,
    pub(crate) all_projects: Vec<String>,
    pub(crate) all_accounts: Vec<String>,
    pub(crate) all_descriptions: Vec<String>,
    // Notes editing
    pub(crate) notes_cursor: usize,
    pub(crate) notes_editing: bool,
    pub(crate) notes_edit_buffer: String,
    // Editing
    pub(crate) dirty: bool,
    pub(crate) edit: Option<EditState>,
    pub(crate) quit_pending: bool,
    pub(crate) message_log: Vec<AppMessage>,
    pub(crate) message_scroll_offset: usize,
    pub(crate) message_scroll_pending: bool,
    pub(crate) messages_panel_width: u16,
    pub(crate) messages_viewport_lines: u16,
    pub(crate) validation_summary: Option<String>,
    pub(crate) watch: FileWatch,
    pub(crate) live_entry: Option<(NaiveDate, usize)>,
    pub(crate) last_auto_save: Instant,
}

impl App {
    pub(crate) fn recompute(&mut self) {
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
                let is_live = self.live_entry == Some((*date, entry_index));
                let (end_time, net_minutes) = if is_live {
                    let now = Local::now().time();
                    let end_str = format!("{:02}:{:02}", now.hour(), now.minute());
                    let mins = entry.net_minutes_until(now).unwrap_or(0);
                    (end_str, mins)
                } else {
                    let end_str = entry
                        .end_time
                        .clone()
                        .unwrap_or_else(|| "live".to_string());
                    (end_str, entry.net_minutes().unwrap_or(0))
                };
                self.filtered_rows.push(FlatRow {
                    date: *date,
                    entry_index,
                    project: entry.project.clone(),
                    account: entry.account.clone(),
                    start: entry.start.clone(),
                    end_time,
                    net_minutes,
                    break_mins: entry.break_mins,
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

    pub(crate) fn messages_panel_visible(&self) -> bool {
        !self.message_log.is_empty()
    }

    /// Notes panel is visible when there are notes, or when the user has
    /// focused it (so an empty panel can be used to create the first note).
    pub(crate) fn notes_panel_visible(&self) -> bool {
        !self.file.notes.is_empty() || self.focus == Panel::Notes
    }

    fn clamp_messages_focus(&mut self) {
        if self.focus == Panel::Messages && !self.messages_panel_visible() {
            self.focus = Panel::Entries;
        }
    }

    /// Enter inline edit mode for the note at `notes_cursor`.  If the notes
    /// list is empty the cursor is implicitly pointing at a new (empty) note.
    pub(crate) fn start_notes_edit(&mut self) {
        use crate::model::Note;
        let text = self.file.notes.get(self.notes_cursor).map(|n| match n {
            Note::Text(s) => s.clone(),
            Note::Todo { text, .. } => text.clone(),
        }).unwrap_or_default();
        self.notes_edit_buffer = text;
        self.notes_editing = true;
    }

    /// Commit the current `notes_edit_buffer` back into the notes list and
    /// mark the file dirty.
    pub(crate) fn commit_notes_edit(&mut self) {
        use crate::model::Note;
        let buf = self.notes_edit_buffer.clone();
        if self.notes_cursor < self.file.notes.len() {
            match &mut self.file.notes[self.notes_cursor] {
                Note::Text(s) => *s = buf,
                Note::Todo { text, .. } => *text = buf,
            }
        } else {
            self.file.notes.push(Note::Text(buf));
            // keep cursor pointing at the newly created note
            self.notes_cursor = self.file.notes.len().saturating_sub(1);
        }
        self.dirty = true;
        self.notes_editing = false;
        self.notes_edit_buffer.clear();
    }

    /// Discard any in-progress notes edit without mutating the notes list.
    pub(crate) fn cancel_notes_edit(&mut self) {
        self.notes_editing = false;
        self.notes_edit_buffer.clear();
    }

    pub(crate) fn next_focus(&self, reverse: bool) -> Panel {
        let has_notes = !self.file.notes.is_empty();
        let has_messages = self.messages_panel_visible();
        if reverse {
            match self.focus {
                Panel::Filters => {
                    if has_messages {
                        Panel::Messages
                    } else if has_notes {
                        Panel::Notes
                    } else {
                        Panel::Entries
                    }
                }
                Panel::Entries => Panel::Filters,
                Panel::Notes => Panel::Entries,
                Panel::Messages => {
                    if has_notes {
                        Panel::Notes
                    } else {
                        Panel::Entries
                    }
                }
            }
        } else {
            match self.focus {
                Panel::Filters => Panel::Entries,
                Panel::Entries => {
                    if has_notes {
                        Panel::Notes
                    } else if has_messages {
                        Panel::Messages
                    } else {
                        Panel::Filters
                    }
                }
                Panel::Notes => {
                    if has_messages {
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

    pub(crate) fn push_app_message(&mut self, kind: AppMessageKind, text: impl Into<String>) {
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

    pub(crate) fn scroll_messages_panel(&mut self, direction: i8) {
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

    pub(crate) fn is_invalid_entry(&self, date: NaiveDate, entry_index: usize) -> bool {
        self.invalid_entries.contains(&(date, entry_index))
    }

    fn rebuild_day_summaries(&mut self) {
        let mut by_date: BTreeMap<NaiveDate, (usize, i64, i64, i64, BTreeSet<String>)> =
            BTreeMap::new();
        for row in &self.filtered_rows {
            let e = by_date.entry(row.date).or_default();
            e.0 += 1;
            e.1 += row.net_minutes;
            e.2 += row.break_mins as i64;
            if row.billable {
                e.3 += row.net_minutes;
            }
            e.4.insert(row.project.clone());
        }
        self.day_summaries = by_date
            .into_iter()
            .map(|(date, (count, total, break_mins, bill, projs))| DaySummary {
                date,
                entry_count: count,
                total_minutes: total,
                break_minutes: break_mins,
                billable_minutes: bill,
                projects: projs.into_iter().collect::<Vec<_>>().join(", "),
            })
            .collect();
    }

    pub(crate) fn rebuild_display_rows(&mut self) {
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

    pub(crate) fn toggle_day_expansion(&mut self, date: NaiveDate) {
        if self.expanded_days.contains(&date) {
            self.expanded_days.remove(&date);
        } else {
            self.expanded_days.insert(date);
        }
        self.rebuild_display_rows();
        self.clamp_selections();
    }

    pub(crate) fn expand_all_days(&mut self) {
        for summary in &self.day_summaries {
            self.expanded_days.insert(summary.date);
        }
        self.rebuild_display_rows();
        self.clamp_selections();
    }

    pub(crate) fn collapse_all_days(&mut self) {
        self.expanded_days.clear();
        self.rebuild_display_rows();
        self.clamp_selections();
    }

    fn select_collapsed_entry(&mut self, date: NaiveDate, entry_index: usize) {
        self.expanded_days.insert(date);
        self.rebuild_display_rows();
        for (sel, display_row) in self.display_rows.iter().enumerate() {
            if let DisplayRow::Entry(ri) = display_row {
                let row = &self.filtered_rows[*ri];
                if row.date == date && row.entry_index == entry_index {
                    self.collapsed_table_state.select(Some(sel));
                    return;
                }
            }
        }
        self.clamp_selections();
    }

    pub(crate) fn clamp_selections(&mut self) {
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
    }

    fn matches_entry(&self, entry: &TimeEntry) -> bool {
        if entry.billable && !self.show_billable {
            return false;
        }
        if !entry.billable && !self.show_non_billable {
            return false;
        }
        if !entry.project.is_empty() && !self.active_projects.contains(&entry.project) {
            return false;
        }
        if (!self.active_tags.is_empty() || !entry.tags.is_empty())
            && !entry.tags.is_empty() && !entry.tags.iter().any(|t| self.active_tags.contains(t)) {
                return false;
            }
        true
    }

    pub(crate) fn selected_day(&self) -> Option<NaiveDate> {
        let sel = self.collapsed_table_state.selected()?;
        let dr = self.display_rows.get(sel)?;
        match dr {
            DisplayRow::Day(si) => Some(self.day_summaries[*si].date),
            DisplayRow::Entry(ri) => Some(self.filtered_rows[*ri].date),
        }
    }

    pub(crate) fn collapsed_row_count(&self) -> usize {
        self.display_rows.len()
    }

    pub(crate) fn start_edit_by_index(&mut self, date: NaiveDate, entry_index: usize) {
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

    pub(crate) fn delete_selected_collapsed_entry(&mut self) {
        let Some(sel) = self.collapsed_table_state.selected() else {
            return;
        };
        let Some(DisplayRow::Entry(ri)) = self.display_rows.get(sel) else {
            return;
        };
        let row = &self.filtered_rows[*ri];
        let date = row.date;
        let entry_index = row.entry_index;
        self.delete_entry_by_index(date, entry_index);
    }

    pub(crate) fn delete_entry_by_index(&mut self, date: NaiveDate, entry_index: usize) {
        let Some(entries) = self.file.days.get_mut(&date) else {
            return;
        };
        if entry_index >= entries.len() {
            return;
        }
        if let Some((live_date, live_idx)) = self.live_entry {
            if live_date == date {
                if live_idx == entry_index {
                    self.live_entry = None;
                } else if live_idx > entry_index {
                    self.live_entry = Some((date, live_idx - 1));
                }
            }
        }
        entries.remove(entry_index);
        if entries.is_empty() {
            self.file.days.remove(&date);
            self.expanded_days.remove(&date);
            self.edit = None;
        }
        self.dirty = true;
        self.quit_pending = false;
        self.refresh_metadata();
        self.recompute();
        self.clamp_selections();
    }

    pub(crate) fn summary(&self) -> (i64, i64, i64) {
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

    // -- Filter sidebar helpers ----------------------------------------------

    pub(crate) fn build_filter_items(&self) -> Vec<FilterItem> {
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

    pub(crate) fn selectable_indices(&self) -> Vec<usize> {
        self.build_filter_items()
            .iter()
            .enumerate()
            .filter(|(_, item)| Self::is_selectable_filter(item))
            .map(|(i, _)| i)
            .collect()
    }

    pub(crate) fn toggle_current_filter(&mut self) {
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
        self.all_tags = all_tags;
        self.all_projects = all_projects;
        self.all_accounts = all_accounts;
        self.all_descriptions = all_descriptions;
        // Only auto-enable tags/projects that are brand-new; preserve user's filter choices.
        for tag in self.all_tags.iter().filter(|t| !old_tags.contains(*t)) {
            self.active_tags.insert(tag.clone());
        }
        for proj in self
            .all_projects
            .iter()
            .filter(|p| !old_projects.contains(*p))
        {
            self.active_projects.insert(proj.clone());
        }
        // Drop active entries that no longer exist.
        self.active_tags.retain(|t| self.all_tags.contains(t));
        self.active_projects
            .retain(|p| self.all_projects.contains(p));
    }

    pub(crate) fn cancel_edit(&mut self) {
        if let Some(edit) = self.edit.take()
            && edit.creating
        {
            if let Some(entries) = self.file.days.get_mut(&edit.date) {
                if edit.entry_index < entries.len() {
                    entries.remove(edit.entry_index);
                }
                if entries.is_empty() {
                    self.file.days.remove(&edit.date);
                    self.expanded_days.remove(&edit.date);
                }
            }
            self.refresh_metadata();
            self.recompute();
        }
        self.maybe_retry_auto_reload();
    }

    fn edit_state_for_field(
        &self,
        date: NaiveDate,
        entry_index: usize,
        field: EditField,
        entry: &TimeEntry,
    ) -> (EditState, Option<String>) {
        if field == EditField::Date {
            let input: Input = date.format("%Y-%m-%d").to_string().into();
            return (
                EditState {
                    date,
                    entry_index,
                    field,
                    widget: EditWidget::DateInput { input },
                    creating: false,
                },
                None,
            );
        }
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
                creating: false,
            },
            warn,
        )
    }

    pub(crate) fn commit_edit_field(&mut self, dir: FieldNavDirection) {
        let Some(edit) = self.edit.take() else {
            return;
        };

        // The Date field is only present during creation and needs special handling
        // because the date lives in the BTreeMap key, not in TimeEntry.
        if edit.field == EditField::Date {
            let date_str = match edit.widget.commit_payload() {
                CommitPayload::Text(s) => s,
                CommitPayload::Tags(_) => unreachable!(),
            };
            match NaiveDate::parse_from_str(&date_str, "%Y-%m-%d") {
                Err(_) => {
                    self.push_app_message(
                        AppMessageKind::Error,
                        format!("Invalid date '{date_str}', use YYYY-MM-DD"),
                    );
                    self.edit = Some(edit);
                }
                Ok(new_date) => {
                    let entry_index = if new_date != edit.date {
                        self.move_draft_entry(edit.date, edit.entry_index, new_date)
                    } else {
                        self.refresh_metadata();
                        self.recompute();
                        edit.entry_index
                    };
                    self.select_collapsed_entry(new_date, entry_index);
                    if !self.date_matches_filter(new_date) {
                        self.push_app_message(
                            AppMessageKind::Warning,
                            "Entry hidden by current date filter — press 'a' to show all",
                        );
                    }
                    let Some(entry) = self
                        .file
                        .days
                        .get(&new_date)
                        .and_then(|v| v.get(entry_index))
                    else {
                        return;
                    };
                    let (next_state, warn) = self.edit_state_for_field(
                        new_date,
                        entry_index,
                        EditField::Start,
                        entry,
                    );
                    if let Some(msg) = warn {
                        self.push_app_message(AppMessageKind::Warning, msg);
                    }
                    self.edit = Some(EditState {
                        creating: true,
                        ..next_state
                    });
                }
            }
            return;
        }

        let payload = edit.widget.commit_payload();
        let apply_result = self
            .file
            .days
            .get_mut(&edit.date)
            .and_then(|entries| entries.get_mut(edit.entry_index))
            .map(|entry| apply_edit_payload(edit.field, entry, payload));

        match apply_result {
            Some(Ok(())) => {
                if edit.field == EditField::End
                    && self.live_entry == Some((edit.date, edit.entry_index))
                {
                    self.live_entry = None;
                }
                if !edit.creating {
                    self.dirty = true;
                    self.quit_pending = false;
                }
                self.refresh_metadata();
                self.recompute();

                let finalising = edit.creating
                    && matches!(edit.field, EditField::Tags)
                    && matches!(dir, FieldNavDirection::Next);

                if finalising {
                    self.dirty = true;
                    self.quit_pending = false;
                } else {
                    let next_field = match dir {
                        FieldNavDirection::Next => Some(edit.field.next()),
                        FieldNavDirection::Prev if edit.creating => {
                            Some(edit.field.prev_in_creation_flow())
                        }
                        FieldNavDirection::Prev => Some(edit.field.prev()),
                        FieldNavDirection::Stay if edit.creating => Some(edit.field),
                        FieldNavDirection::Stay => None,
                    };
                    if let Some(field) = next_field
                        && let Some(entry) = self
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
                        self.edit = Some(EditState {
                            creating: edit.creating,
                            ..next
                        });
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

    pub(crate) fn save(&mut self) -> io::Result<()> {
        let live_snapshot = self.live_entry;
        if let Some((date, idx)) = live_snapshot {
            self.write_live_end_time(date, idx);
        }
        save_timesheet(&self.path, &self.file)?;
        if let Some((date, idx)) = live_snapshot {
            self.restore_live_end_none(date, idx);
            self.live_entry = live_snapshot;
        }
        self.dirty = false;
        self.quit_pending = false;
        self.watch.note_write(&self.path);
        self.recompute();
        Ok(())
    }

    pub(crate) fn add_entry_and_start_edit(&mut self, date: NaiveDate) {
        let defaults = last_entry_defaults(&self.file);
        let (start, end_time) = default_entry_times_at(Local::now().time());
        let entries = self.file.days.entry(date).or_default();
        entries.push(TimeEntry {
            project: defaults.project,
            account: defaults.account,
            start,
            end_time: Some(end_time),
            break_mins: 0,
            billable: defaults.billable,
            description: defaults.description,
            tags: defaults.tags,
        });
        self.refresh_metadata();
        self.recompute();

        let entry_index = self.file.days[&date].len() - 1;
        self.select_collapsed_entry(date, entry_index);

        let Some(entry) = self
            .file
            .days
            .get(&date)
            .and_then(|v| v.get(entry_index))
        else {
            return;
        };
        let (base_state, warn) =
            self.edit_state_for_field(date, entry_index, EditField::Date, entry);
        if let Some(msg) = warn {
            self.push_app_message(AppMessageKind::Warning, msg);
        }
        self.edit = Some(EditState {
            creating: true,
            ..base_state
        });
    }

    /// Move the draft entry at `(from, idx)` to the `to` date during creation.
    /// Uses the idiomatic `Entry::or_default()` upsert to create the target day
    /// if it does not yet exist. Returns the new `entry_index` in the target day.
    fn move_draft_entry(&mut self, from: NaiveDate, idx: usize, to: NaiveDate) -> usize {
        let entry = self
            .file
            .days
            .get_mut(&from)
            .filter(|v| idx < v.len())
            .map(|v| v.remove(idx));
        if let Some(removed) = self.file.days.get(&from)
            .map(|v| v.is_empty())
            .filter(|&empty| empty)
        {
            let _ = removed;
            self.file.days.remove(&from);
        }
        if let Some(entry) = entry {
            self.file.days.entry(to).or_default().push(entry);
        }
        self.refresh_metadata();
        self.recompute();
        self.file.days.get(&to).map(|v| v.len() - 1).unwrap_or(0)
    }

    /// Returns `true` when `date` is visible under the current `date_filter`.
    fn date_matches_filter(&self, date: NaiveDate) -> bool {
        let today = Local::now().date_naive();
        match self.date_filter {
            DateFilter::All => true,
            DateFilter::Today => date == today,
            DateFilter::ThisWeek => {
                let week_start = today
                    - chrono::Duration::days(today.weekday().num_days_from_monday() as i64);
                let week_end = week_start + chrono::Duration::days(6);
                date >= week_start && date <= week_end
            }
        }
    }

    fn snapshot_reload_context(&self) -> ReloadContext {
        let (selected_date, selected_entry_index) = {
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

        self.recompute();
        self.restore_selection(ctx.selected_date, ctx.selected_entry_index);
    }

    fn reload(&mut self) -> io::Result<()> {
        let ctx = self.snapshot_reload_context();
        let contents = std::fs::read_to_string(&self.path)?;
        let file: TimesheetFile = serde_saphyr::from_str(&contents)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
        self.file = file;

        let (all_tags, all_projects, all_accounts, all_descriptions) =
            collect_entry_metadata(&self.file);
        self.all_tags = all_tags;
        self.all_projects = all_projects;
        self.all_accounts = all_accounts;
        self.all_descriptions = all_descriptions;

        self.edit = None;
        self.live_entry = None;
        self.dirty = false;
        self.quit_pending = false;
        self.restore_reload_context(ctx);
        self.watch.note_write(&self.path);
        Ok(())
    }

    pub(crate) fn try_auto_reload(&mut self) {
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

    pub(crate) fn toggle_watch(&mut self) {
        let enabled = !self.watch.enabled();
        self.watch.set_enabled(enabled);
        self.push_app_message(
            AppMessageKind::Info,
            if enabled { "Watch on" } else { "Watch off" },
        );
    }

    pub(crate) fn is_live_entry(&self, date: NaiveDate, entry_index: usize) -> bool {
        self.live_entry == Some((date, entry_index))
    }

    pub(crate) fn toggle_live_tracking(&mut self, date: NaiveDate, entry_index: usize) {
        if self.live_entry == Some((date, entry_index)) {
            self.stop_live_tracking();
            return;
        }
        if self.live_entry.is_some() {
            self.stop_live_tracking();
        }
        self.start_live_tracking(date, entry_index);
    }

    fn start_live_tracking(&mut self, date: NaiveDate, entry_index: usize) {
        let Some(entries) = self.file.days.get_mut(&date) else {
            return;
        };
        let Some(entry) = entries.get_mut(entry_index) else {
            return;
        };
        entry.end_time = None;
        self.live_entry = Some((date, entry_index));
        self.dirty = true;
        self.quit_pending = false;
        self.last_auto_save = Instant::now();
        self.recompute();
        self.push_app_message(AppMessageKind::Info, "Live tracking on");
    }

    fn stop_live_tracking(&mut self) {
        let Some((date, entry_index)) = self.live_entry.take() else {
            return;
        };
        self.write_live_end_time(date, entry_index);
        self.dirty = true;
        self.quit_pending = false;
        self.recompute();
        self.push_app_message(AppMessageKind::Info, "Live tracking off");
    }

    fn write_live_end_time(&mut self, date: NaiveDate, entry_index: usize) {
        let now_str = Local::now().format("%H:%M").to_string();
        if let Some(entries) = self.file.days.get_mut(&date) {
            if let Some(entry) = entries.get_mut(entry_index) {
                entry.end_time = Some(now_str);
            }
        }
    }

    fn restore_live_end_none(&mut self, date: NaiveDate, entry_index: usize) {
        if let Some(entries) = self.file.days.get_mut(&date) {
            if let Some(entry) = entries.get_mut(entry_index) {
                entry.end_time = None;
            }
        }
    }

    pub(crate) fn tick_live(&mut self) {
        if self.edit.is_some() {
            return;
        }
        if self.live_entry.is_none() {
            return;
        }
        self.recompute();
    }

    pub(crate) fn maybe_auto_save(&mut self) {
        if self.live_entry.is_none() {
            return;
        }
        if self.last_auto_save.elapsed() < Duration::from_secs(60) {
            return;
        }
        let Some((date, idx)) = self.live_entry else {
            return;
        };
        self.write_live_end_time(date, idx);
        if save_timesheet(&self.path, &self.file).is_ok() {
            self.watch.note_write(&self.path);
            self.restore_live_end_none(date, idx);
        }
        self.last_auto_save = Instant::now();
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

        self.restore_collapsed_selection(date, selected_entry_index);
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
            if let DisplayRow::Day(si) = display_row
                && self.day_summaries[*si].date == date {
                    self.collapsed_table_state.select(Some(sel));
                    return;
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

    pub(crate) fn open_external_editor(&mut self, terminal: &mut DefaultTerminal) {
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

#[cfg(test)]
mod creation_flow_tests {
    use std::path::PathBuf;

    use chrono::NaiveDate;

    use crate::edit::last_entry_defaults;
    use crate::model::{TimeEntry, TimesheetFile};

    use super::*;

    fn test_app() -> App {
        App {
            file: TimesheetFile {
                notes: vec![],
                days: Default::default(),
            },
            path: PathBuf::from("test.yaml"),
            date_filter: DateFilter::All,
            active_tags: BTreeSet::new(),
            active_projects: BTreeSet::new(),
            show_billable: true,
            show_non_billable: true,
            focus: Panel::Entries,
            filter_cursor: 0,
            collapsed_table_state: TableState::default(),
            expanded_days: BTreeSet::new(),
            filtered_rows: Vec::new(),
            day_summaries: Vec::new(),
            display_rows: Vec::new(),
            validation_issues: Vec::new(),
            invalid_entries: HashSet::new(),
            all_tags: Vec::new(),
            all_projects: Vec::new(),
            all_accounts: Vec::new(),
            all_descriptions: Vec::new(),
            notes_cursor: 0,
            notes_editing: false,
            notes_edit_buffer: String::new(),
            dirty: false,
            edit: None,
            quit_pending: false,
            message_log: Vec::new(),
            message_scroll_offset: 0,
            message_scroll_pending: false,
            messages_panel_width: 80,
            messages_viewport_lines: MESSAGES_VIEWPORT_LINES,
            validation_summary: None,
            watch: FileWatch::new(&PathBuf::from("test.yaml"), false),
            live_entry: None,
            last_auto_save: Instant::now(),
        }
    }

    const DATE: NaiveDate = match NaiveDate::from_ymd_opt(2026, 6, 24) {
        Some(d) => d,
        None => panic!("invalid test date"),
    };

    #[test]
    fn add_entry_and_start_edit_leaves_dirty_false() {
        let mut app = test_app();
        app.add_entry_and_start_edit(DATE);
        assert!(!app.dirty);
        assert!(app.edit.as_ref().is_some_and(|e| e.creating));
        assert_eq!(app.file.days[&DATE].len(), 1);
    }

    #[test]
    fn cancel_edit_discards_draft_entry() {
        let mut app = test_app();
        app.add_entry_and_start_edit(DATE);
        app.cancel_edit();
        assert!(!app.dirty);
        assert!(app.edit.is_none());
        assert!(!app.file.days.contains_key(&DATE));
    }

    #[test]
    fn tab_through_fields_finalises_entry() {
        let mut app = test_app();
        app.add_entry_and_start_edit(DATE);

        // 8 Tab presses advance through Date→Start→End→Break→Billable→Project→Account→Description→Tags
        // without finalising (dirty stays false, creating stays true).
        for _ in 0..8 {
            app.commit_edit_field(FieldNavDirection::Next);
            assert!(
                !app.dirty,
                "dirty should stay false until final Tab from Tags"
            );
            assert!(app.edit.as_ref().is_some_and(|e| e.creating));
        }
        // 9th Tab: on Tags field → finalises the creation.
        app.commit_edit_field(FieldNavDirection::Next);
        assert!(app.dirty);
        assert!(app.edit.is_none());
        assert_eq!(app.file.days[&DATE].len(), 1);
    }

    #[test]
    fn stay_during_creation_on_date_field_advances_to_start() {
        let mut app = test_app();
        app.add_entry_and_start_edit(DATE);
        assert!(matches!(app.edit.as_ref().unwrap().field, EditField::Date));
        // Enter on Date field confirms the date and opens Start.
        app.commit_edit_field(FieldNavDirection::Stay);
        assert!(!app.dirty);
        assert!(app.edit.as_ref().is_some_and(|e| e.creating));
        assert!(matches!(app.edit.as_ref().unwrap().field, EditField::Start));
    }

    #[test]
    fn prev_during_creation_from_start_returns_to_date() {
        let mut app = test_app();
        app.add_entry_and_start_edit(DATE);
        // Tab: Date → Start
        app.commit_edit_field(FieldNavDirection::Next);
        assert!(matches!(app.edit.as_ref().unwrap().field, EditField::Start));
        // Shift+Tab: Start → Date (via prev_in_creation_flow)
        app.commit_edit_field(FieldNavDirection::Prev);
        assert!(!app.dirty);
        assert!(app.edit.as_ref().is_some_and(|e| e.creating));
        assert!(matches!(app.edit.as_ref().unwrap().field, EditField::Date));
    }

    #[test]
    fn add_entry_seeds_defaults_from_last_entry() {
        let prior_date = NaiveDate::from_ymd_opt(2026, 6, 23).unwrap();
        let mut app = test_app();
        app.file.days.insert(
            prior_date,
            vec![TimeEntry {
                project: "Alpha".into(),
                account: "ACC-1".into(),
                start: "10:00".into(),
                end_time: Some("18:00".into()),
                break_mins: 45,
                billable: false,
                description: "Prior work".into(),
                tags: vec!["backend".into(), "dev".into()],
            }],
        );
        app.add_entry_and_start_edit(DATE);

        let entry = &app.file.days[&DATE][0];
        assert_eq!(entry.project, "Alpha");
        assert_eq!(entry.account, "ACC-1");
        assert!(!entry.billable);
        assert_eq!(entry.tags, vec!["backend", "dev"]);
        assert_eq!(entry.description, "Prior work");
        assert_eq!(entry.break_mins, 0);
    }

    #[test]
    fn add_entry_seeds_times_from_rounded_now() {
        use crate::edit::{default_entry_times_at, round_to_nearest_quarter_hour};

        let now = chrono::Local::now().time();
        let (expected_start, expected_end) = default_entry_times_at(now);
        let mut app = test_app();
        app.add_entry_and_start_edit(DATE);

        let entry = &app.file.days[&DATE][0];
        assert_eq!(entry.start, expected_start);
        assert_eq!(entry.end_time, Some(expected_end));
        assert_eq!(
            entry.start,
            format!(
                "{:02}:{:02}",
                round_to_nearest_quarter_hour(now).hour(),
                round_to_nearest_quarter_hour(now).minute()
            )
        );
    }

    #[test]
    fn add_entry_uses_empty_sheet_fallback() {
        let mut app = test_app();
        app.add_entry_and_start_edit(DATE);

        let entry = &app.file.days[&DATE][0];
        assert!(entry.project.is_empty());
        assert!(entry.account.is_empty());
        assert!(entry.billable);
        assert!(entry.tags.is_empty());
        assert_eq!(last_entry_defaults(&app.file).billable, true);
    }

    // -----------------------------------------------------------------------
    // Implicit Day Creation tests
    // -----------------------------------------------------------------------

    #[test]
    fn n_from_collapsed_opens_date_field_in_creation_mode() {
        let mut app = test_app();
        // Ensure we start in Collapsed view.
        let today = chrono::Local::now().date_naive();
        app.add_entry_and_start_edit(today);
        let edit = app.edit.as_ref().expect("edit should be open");
        assert!(edit.creating);
        assert!(matches!(edit.field, EditField::Date));
        // Draft entry is inserted at today.
        assert_eq!(app.file.days[&today].len(), 1);
    }

    #[test]
    fn confirming_different_date_moves_draft_entry() {
        let mut app = test_app();
        let other_date = NaiveDate::from_ymd_opt(2026, 1, 15).unwrap();
        // Start creation for DATE; draft is at DATE.
        app.add_entry_and_start_edit(DATE);
        assert!(app.file.days.contains_key(&DATE));

        // Overwrite the DateInput value with a different date string.
        if let Some(edit) = &mut app.edit {
            if let EditWidget::DateInput { input } = &mut edit.widget {
                *input = other_date.format("%Y-%m-%d").to_string().into();
            }
        }
        // Tab confirms the date — draft should move to other_date.
        app.commit_edit_field(FieldNavDirection::Next);

        assert!(!app.file.days.contains_key(&DATE), "old day should be removed");
        assert!(app.file.days.contains_key(&other_date), "new day should be created");
        assert_eq!(app.file.days[&other_date].len(), 1);
        assert!(app.expanded_days.contains(&other_date));
        // Creation continues at Start field.
        assert!(app.edit.as_ref().is_some_and(|e| {
            e.creating && matches!(e.field, EditField::Start) && e.date == other_date
        }));
    }

    #[test]
    fn cancel_on_date_field_removes_draft_and_returns_collapsed() {
        let mut app = test_app();
        app.add_entry_and_start_edit(DATE);
        assert!(app.file.days.contains_key(&DATE));
        assert!(matches!(app.edit.as_ref().unwrap().field, EditField::Date));

        app.cancel_edit();

        assert!(app.edit.is_none());
        assert!(!app.file.days.contains_key(&DATE));
        assert!(!app.dirty);
    }

    #[test]
    fn full_creation_from_collapsed_ends_with_dirty_and_expanded_day() {
        let mut app = test_app();
        app.add_entry_and_start_edit(DATE);

        // 9 Tabs: Date + 7 entry fields lands on Tags; one more finalises.
        for _ in 0..9 {
            app.commit_edit_field(FieldNavDirection::Next);
        }

        assert!(app.dirty);
        assert!(app.edit.is_none());
        assert!(app.expanded_days.contains(&DATE));
        assert_eq!(app.file.days[&DATE].len(), 1);
    }

    #[test]
    fn invalid_date_string_shows_error_and_keeps_date_field() {
        let mut app = test_app();
        app.add_entry_and_start_edit(DATE);

        // Replace DateInput value with garbage.
        if let Some(edit) = &mut app.edit {
            if let EditWidget::DateInput { input } = &mut edit.widget {
                *input = "not-a-date".to_string().into();
            }
        }
        app.commit_edit_field(FieldNavDirection::Next);

        // Should stay on Date field, not advance.
        assert!(app.edit.as_ref().is_some_and(|e| {
            e.creating && matches!(e.field, EditField::Date)
        }));
        assert!(!app.dirty);
        // An error message should have been pushed.
        assert!(app.message_log.iter().any(|m| m.kind == AppMessageKind::Error));
    }

    #[test]
    fn date_outside_filter_pushes_warning_message() {
        let mut app = test_app();
        // Set filter to Today so any other date is hidden.
        app.date_filter = DateFilter::Today;
        // Use a fixed historical date that is definitely not today.
        app.add_entry_and_start_edit(DATE);
        // Tab to confirm the date (2026-06-24 is not "today").
        app.commit_edit_field(FieldNavDirection::Next);

        // A warning should be in the message log.
        let has_filter_warning = app
            .message_log
            .iter()
            .any(|m| m.kind == AppMessageKind::Warning && m.text.contains("date filter"));
        assert!(has_filter_warning, "expected a filter-mismatch warning");
    }
}

#[cfg(test)]
mod accordion_tests {
    use std::path::PathBuf;

    use chrono::NaiveDate;

    use crate::edit::collect_entry_metadata;
    use crate::model::{TimeEntry, TimesheetFile};

    use super::*;

    fn test_app_with_day(date: NaiveDate, entries: Vec<TimeEntry>) -> App {
        let mut file = TimesheetFile {
            notes: vec![],
            days: Default::default(),
        };
        file.days.insert(date, entries);
        let (all_tags, all_projects, all_accounts, all_descriptions) =
            collect_entry_metadata(&file);

        let mut app = App {
            file,
            path: PathBuf::from("test.yaml"),
            date_filter: DateFilter::All,
            active_tags: all_tags.iter().cloned().collect(),
            active_projects: all_projects.iter().cloned().collect(),
            show_billable: true,
            show_non_billable: true,
            focus: Panel::Entries,
            filter_cursor: 0,
            collapsed_table_state: TableState::default(),
            expanded_days: BTreeSet::new(),
            filtered_rows: Vec::new(),
            day_summaries: Vec::new(),
            display_rows: Vec::new(),
            validation_issues: Vec::new(),
            invalid_entries: HashSet::new(),
            all_tags,
            all_projects,
            all_accounts,
            all_descriptions,
            notes_cursor: 0,
            notes_editing: false,
            notes_edit_buffer: String::new(),
            dirty: false,
            edit: None,
            quit_pending: false,
            message_log: Vec::new(),
            message_scroll_offset: 0,
            message_scroll_pending: false,
            messages_panel_width: 80,
            messages_viewport_lines: MESSAGES_VIEWPORT_LINES,
            validation_summary: None,
            watch: FileWatch::new(&PathBuf::from("test.yaml"), false),
            live_entry: None,
            last_auto_save: Instant::now(),
        };
        app.recompute();
        app.collapsed_table_state.select(Some(0));
        app
    }

    fn sample_entry() -> TimeEntry {
        TimeEntry {
            project: "P".into(),
            account: "A".into(),
            start: "09:00".into(),
            end_time: Some("12:00".into()),
            break_mins: 0,
            billable: true,
            description: "Work".into(),
            tags: Vec::new(),
        }
    }

    const DATE: NaiveDate = match NaiveDate::from_ymd_opt(2026, 6, 24) {
        Some(d) => d,
        None => panic!("invalid test date"),
    };

    #[test]
    fn toggle_day_expansion_shows_child_rows() {
        let mut app = test_app_with_day(DATE, vec![sample_entry()]);
        assert_eq!(app.display_rows.len(), 1);

        app.toggle_day_expansion(DATE);

        assert!(app.expanded_days.contains(&DATE));
        assert_eq!(app.display_rows.len(), 2);
        assert!(matches!(app.display_rows[1], DisplayRow::Entry(_)));
    }

    #[test]
    fn expand_all_then_collapse_all() {
        let other_date = NaiveDate::from_ymd_opt(2026, 6, 23).unwrap();
        let mut app = test_app_with_day(DATE, vec![sample_entry()]);
        app.file.days.insert(other_date, vec![sample_entry()]);
        app.refresh_metadata();
        app.recompute();

        app.expand_all_days();
        assert_eq!(app.expanded_days.len(), 2);
        assert_eq!(app.display_rows.len(), 4);

        app.collapse_all_days();
        assert!(app.expanded_days.is_empty());
        assert_eq!(app.display_rows.len(), 2);
    }

    #[test]
    fn delete_day_clears_expanded() {
        let mut app = test_app_with_day(DATE, vec![sample_entry()]);
        app.expand_all_days();
        assert!(app.expanded_days.contains(&DATE));

        app.delete_entry_by_index(DATE, 0);

        assert!(!app.file.days.contains_key(&DATE));
        assert!(!app.expanded_days.contains(&DATE));
    }

    #[test]
    fn toggle_live_tracking_sets_and_clears_end_time() {
        let mut app = test_app_with_day(DATE, vec![sample_entry()]);
        app.toggle_live_tracking(DATE, 0);
        assert_eq!(app.live_entry, Some((DATE, 0)));
        assert_eq!(app.file.days[&DATE][0].end_time, None);
        assert!(app.dirty);

        app.toggle_live_tracking(DATE, 0);
        assert!(app.live_entry.is_none());
        assert!(app.file.days[&DATE][0].end_time.is_some());
    }

    #[test]
    fn tick_live_skips_during_edit() {
        let mut app = test_app_with_day(DATE, vec![sample_entry()]);
        app.toggle_live_tracking(DATE, 0);
        app.start_edit_by_index(DATE, 0);
        let net_before = app.filtered_rows[0].net_minutes;
        std::thread::sleep(Duration::from_millis(1100));
        app.tick_live();
        assert_eq!(app.filtered_rows[0].net_minutes, net_before);
    }

    #[test]
    fn delete_entry_adjusts_live_index() {
        let mut app = test_app_with_day(
            DATE,
            vec![sample_entry(), TimeEntry {
                project: "Q".into(),
                account: "A".into(),
                start: "13:00".into(),
                end_time: Some("17:00".into()),
                break_mins: 0,
                billable: true,
                description: String::new(),
                tags: Vec::new(),
            }],
        );
        app.toggle_live_tracking(DATE, 1);
        app.delete_entry_by_index(DATE, 0);
        assert_eq!(app.live_entry, Some((DATE, 0)));
    }
}
