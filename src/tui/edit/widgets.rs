use std::collections::BTreeSet;

use chrono::{NaiveTime, Timelike};
use ratatui::{
    crossterm::event::{self, Event, KeyCode, KeyModifiers},
    widgets::ListState,
};
use tui_input::backend::crossterm::EventHandler;
use tui_input::Input;

use crate::edit::{
    self, apply_pending_tag_add, build_list_items, ordered_selected_tags, parse_time_field,
    TimeSegment,
};

use super::field::EditField;

pub(crate) enum CommitPayload {
    Text(String),
    Tags(Vec<String>),
}

pub(crate) enum FieldWidget {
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

impl FieldWidget {
    pub(crate) fn for_field(
        field: EditField,
        entry: &crate::model::TimeEntry,
        app: &crate::tui::state::App,
        date_str: &str,
        is_live: bool,
    ) -> (Self, Option<String>) {
        match field {
            EditField::Date => (
                Self::DateInput {
                    input: date_str.to_string().into(),
                },
                None,
            ),
            EditField::Start | EditField::End => {
                let end_fallback = chrono::Local::now().format("%H:%M").to_string();
                let raw = if matches!(field, EditField::Start) {
                    entry.start.as_str()
                } else if is_live {
                    return (
                        Self::Time {
                            time: chrono::Local::now().time(),
                            segment: TimeSegment::Hour,
                            digit_buf: String::new(),
                        },
                        None,
                    );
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
            EditField::Project => (Self::list_select(&app.all_projects, &entry.project), None),
            EditField::Account => (Self::list_select(&app.all_accounts, &entry.account), None),
            EditField::Description => {
                (Self::list_select(&app.all_descriptions, &entry.description), None)
            }
            EditField::Tags => {
                let mut items: Vec<String> = app.all_tags.to_vec();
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

    pub(crate) fn form_height(&self) -> u16 {
        match self {
            // ListSelect always renders as a single collapsed line in the form;
            // the picker itself lives in a popup while active (see render.rs).
            Self::ListSelect { .. } => 1,
            // TagSelect also renders as a single line and opens a popup while
            // active, matching other selectable fields.
            Self::TagSelect { .. } => 1,
            _ => 1,
        }
    }

    /// Whether this widget has a distinct "active" interaction mode where it
    /// consumes arrow keys itself instead of them moving field focus. Only
    /// `DateInput` has no such mode (its keys never conflict with navigation).
    pub(crate) fn supports_activation(&self) -> bool {
        !matches!(self, Self::DateInput { .. })
    }

    pub(crate) fn commit_payload(&self) -> CommitPayload {
        match self {
            Self::DateInput { input } => CommitPayload::Text(input.value().to_string()),
            Self::Time { time, .. } => CommitPayload::Text(time.format("%H:%M").to_string()),
            Self::BreakMinutes { minutes, .. } => CommitPayload::Text(minutes.to_string()),
            Self::BillableToggle { billable } => CommitPayload::Text(billable.to_string()),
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

    pub(crate) fn edit_hints(&self, active: bool) -> &'static str {
        match self {
            Self::DateInput { .. } => "Type YYYY-MM-DD",
            Self::Time { .. } => {
                if active {
                    "←→:Segment  ↑↓:Adjust  0-9:Type  Esc:Done"
                } else {
                    "Enter:Adjust  ←→:Segment  0-9:Type"
                }
            }
            Self::BreakMinutes { .. } => {
                if active {
                    "↑↓:Adjust  0-9:Type  Esc:Done"
                } else {
                    "Enter:Adjust  0-9:Type"
                }
            }
            Self::BillableToggle { .. } => {
                if active {
                    "↑↓/Space:Toggle  Esc:Done"
                } else {
                    "Space:Toggle  Enter:Adjust"
                }
            }
            Self::ListSelect { custom, .. } => {
                if custom.is_some() {
                    "Esc:Back  Enter:Accept"
                } else if active {
                    "↑↓:Select  a:New  Enter:Accept  Esc:Cancel"
                } else {
                    "Enter:Open"
                }
            }
            Self::TagSelect { add_input, .. } => {
                if add_input.is_some() {
                    "Esc:Back  Enter/Tab:Add tag"
                } else if active {
                    "↑↓:Select  Space:Toggle  a:Add  Enter:Accept  Esc:Cancel"
                } else {
                    "Enter:Open"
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
            *time = edit::adjust_time(
                *time,
                *segment,
                delta,
                key.modifiers.contains(KeyModifiers::SHIFT),
            );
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
                *minutes = edit::clamp_break_minutes(minutes.saturating_add(step));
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
                *minutes = edit::clamp_break_minutes(val);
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
                && !tag.is_empty()
            {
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

pub(crate) fn apply_payload(
    field: EditField,
    entry: &mut crate::model::TimeEntry,
    payload: CommitPayload,
) -> Result<(), String> {
    match payload {
        CommitPayload::Text(value) => field.apply(entry, &value),
        CommitPayload::Tags(tags) => {
            EditField::apply_tags(entry, tags);
            Ok(())
        }
    }
}
