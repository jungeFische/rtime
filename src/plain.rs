use std::process;

use crate::model::{collect_overlap_warnings, format_hm, Note, TimesheetFile};

fn print_overlap_warnings(file: &TimesheetFile) -> bool {
    let warnings = collect_overlap_warnings(file);
    for warning in &warnings {
        eprintln!("warning: {warning}");
    }
    !warnings.is_empty()
}

fn print_notes(notes: &[Note]) {
    if notes.is_empty() {
        return;
    }
    println!();
    println!("📋 Notes");
    for note in notes {
        match note {
            Note::Text(s) => println!("  • {s}"),
            Note::Todo { text, done } => {
                let marker = if *done { "☑" } else { "☐" };
                println!("  {marker} {text}");
            }
        }
    }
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
            let mins = match entry.net_minutes() {
                Ok(m) => m,
                Err(e) => {
                    eprintln!("warning: {e}");
                    0
                }
            };
            day_total += mins;
            if entry.billable {
                day_billable += mins;
            }

            let billable_marker = if entry.billable { "✓" } else { "✗" };
            let tags_str = if entry.tags.is_empty() {
                String::new()
            } else {
                format!(" [{}]", entry.tags.join(", "))
            };

            println!(
                "  {start} – {end}  {net:>8}  {bill} {project} ({account}){tags}",
                start = entry.start,
                end = entry.end_time,
                net = format_hm(mins),
                bill = billable_marker,
                project = entry.project,
                account = entry.account,
                tags = tags_str,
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

    print_notes(&file.notes);

    if has_overlaps {
        process::exit(1);
    }
}
