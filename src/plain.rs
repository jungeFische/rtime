use std::process;

use rtime_core::model::{collect_overlap_warnings, format_hm, TimeEntry, TimesheetFile};

fn print_overlap_warnings(file: &TimesheetFile) -> bool {
    let warnings = collect_overlap_warnings(file);
    for warning in &warnings {
        eprintln!("warning: {warning}");
    }
    !warnings.is_empty()
}

/// `Project (ACCOUNT) [tags]`, with the same `(no project)` / `(no account)`
/// placeholders as the TUI, so blank values never print as `()`.
fn describe(entry: &TimeEntry) -> String {
    let project = if entry.project.is_empty() { "(no project)" } else { &entry.project };
    let account = if entry.account.is_empty() {
        "(no account)".to_string()
    } else {
        format!("({})", entry.account)
    };
    let tags = if entry.tags.is_empty() {
        String::new()
    } else {
        format!(" [{}]", entry.tags.join(", "))
    };
    format!("{project} {account}{tags}")
}

pub fn evaluate(file: &TimesheetFile) {
    let has_overlaps = print_overlap_warnings(file);

    let mut grand_total: i64 = 0;
    let mut grand_billable: i64 = 0;
    let mut grand_non_billable: i64 = 0;

    for (date, entries) in &file.days {
        println!("═══ {} ═══", date.format("%A, %d.%m.%Y"));

        let mut day_total: i64 = 0;
        let mut day_billable: i64 = 0;

        for entry in entries {
            let mins = entry.net_minutes().unwrap_or(0);
            day_total += mins;
            if entry.billable {
                day_billable += mins;
            }

            let billable_marker = if entry.billable { "✓" } else { "✗" };

            println!(
                "  {start} – {end}  {net:>8}  {bill} {what}",
                start = entry.start,
                end = entry
                    .end_time
                    .as_deref()
                    .unwrap_or("live"),
                net = format_hm(mins),
                bill = billable_marker,
                what = describe(entry),
            );
            if !entry.description.is_empty() {
                println!("                             └─ {}", entry.description);
            }
        }

        let day_non_billable = day_total - day_billable;
        println!("  ─────────────────────────────────────────");
        println!(
            "  Total: {}  (billable: {} | non-billable: {})",
            format_hm(day_total),
            format_hm(day_billable),
            format_hm(day_non_billable),
        );
        println!();

        grand_total += day_total;
        grand_billable += day_billable;
        grand_non_billable += day_non_billable;
    }

    if file.days.len() > 1 {
        println!("═══════════════════════════════════════════");
        println!(
            "Grand total: {}  (billable: {} | non-billable: {})",
            format_hm(grand_total),
            format_hm(grand_billable),
            format_hm(grand_non_billable),
        );
    }

    if has_overlaps {
        process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rtime_core::model::EntryId;

    fn entry(project: &str, account: &str, tags: &[&str]) -> TimeEntry {
        TimeEntry {
            id: EntryId::fresh(),
            project: project.into(),
            account: account.into(),
            start: "09:00".into(),
            end_time: Some("10:00".into()),
            break_mins: 0,
            billable: true,
            description: String::new(),
            tags: tags.iter().map(|t| t.to_string()).collect(),
        }
    }

    #[test]
    fn describe_shows_project_account_and_tags() {
        assert_eq!(
            describe(&entry("Projekt Alpha", "PRJ-ALPHA", &["backend", "review"])),
            "Projekt Alpha (PRJ-ALPHA) [backend, review]"
        );
    }

    #[test]
    fn describe_names_missing_values_instead_of_printing_empty_parens() {
        assert_eq!(describe(&entry("", "", &[])), "(no project) (no account)");
        assert_eq!(describe(&entry("Projekt Beta", "", &[])), "Projekt Beta (no account)");
        assert_eq!(describe(&entry("", "PRJ-ALPHA", &[])), "(no project) (PRJ-ALPHA)");
    }
}
