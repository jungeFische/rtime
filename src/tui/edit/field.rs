use rtime_core::edit::clamp_break_minutes;
use rtime_core::model::TimeEntry;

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

pub(crate) const ALL_FIELDS: [EditField; 9] = [
    EditField::Date,
    EditField::Start,
    EditField::End,
    EditField::Break,
    EditField::Billable,
    EditField::Project,
    EditField::Account,
    EditField::Description,
    EditField::Tags,
];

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

    pub(crate) fn next(self) -> Self {
        match self {
            Self::Date => Self::Start,
            Self::Start => Self::End,
            Self::End => Self::Break,
            Self::Break => Self::Billable,
            Self::Billable => Self::Project,
            Self::Project => Self::Account,
            Self::Account => Self::Description,
            Self::Description => Self::Tags,
            Self::Tags => Self::Tags,
        }
    }

    pub(crate) fn prev(self) -> Self {
        match self {
            Self::Date => Self::Date,
            Self::Start => Self::Date,
            Self::End => Self::Start,
            Self::Break => Self::End,
            Self::Billable => Self::Break,
            Self::Project => Self::Billable,
            Self::Account => Self::Project,
            Self::Description => Self::Account,
            Self::Tags => Self::Description,
        }
    }

    pub(crate) fn apply(self, entry: &mut TimeEntry, value: &str) -> Result<(), String> {
        let value = value.trim();
        match self {
            Self::Date => return Err("date changes are handled separately".to_string()),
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
            Self::Description => entry.description = value.trim().to_string(),
            Self::Tags => return Err("tags must be edited with the tag picker".to_string()),
        }
        Ok(())
    }

    pub(crate) fn apply_tags(entry: &mut TimeEntry, tags: Vec<String>) {
        entry.tags = tags;
    }
}
