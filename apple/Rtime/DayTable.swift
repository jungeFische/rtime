import SwiftUI

/// Days with their totals; each day expands to its entries.
struct DayTable: View {
    let days: [DayRow]
    @State private var newestFirst = true

    var body: some View {
        if days.isEmpty {
            ContentUnavailableView("No entries match the filters", systemImage: "line.3.horizontal.decrease.circle")
        } else {
            Table(rows, children: \.children) {
                TableColumn("Date / time") { row in
                    switch row.kind {
                    case .day(let day):
                        Text(day.label).fontWeight(day.isToday ? .bold : .regular)
                    case .entry(let entry):
                        Text("\(entry.start)–\(entry.end)").monospacedDigit()
                    }
                }
                .width(min: 110, ideal: 130)

                TableColumn("Entries / project") { row in
                    switch row.kind {
                    case .day(let day):
                        Text("\(day.entryCount) \(day.entryCount == 1 ? "entry" : "entries")")
                            .foregroundStyle(.secondary)
                    case .entry(let entry):
                        HStack(spacing: 4) {
                            Text(entry.project.isEmpty ? "(no project)" : entry.project)
                            if !entry.account.isEmpty {
                                Text("· \(entry.account)").foregroundStyle(.secondary)
                            }
                        }
                        .lineLimit(1)
                    }
                }
                .width(min: 120, ideal: 220)

                TableColumn("Total") { row in
                    Text(formatHm(row.totalMinutes)).monospacedDigit()
                }
                .width(min: 70, ideal: 80)
                .alignment(.trailing)

                TableColumn("Billable") { row in
                    switch row.kind {
                    case .day(let day):
                        Text(formatHm(day.billableMinutes)).monospacedDigit()
                    case .entry(let entry):
                        Text(entry.billable ? formatHm(entry.netMinutes) : "–").monospacedDigit()
                    }
                }
                .width(min: 70, ideal: 80)
                .alignment(.trailing)

                TableColumn("Break") { row in
                    Text(row.breakText).monospacedDigit().foregroundStyle(.secondary)
                }
                .width(min: 50, ideal: 60)
                .alignment(.trailing)

                TableColumn("Projects / description") { row in
                    switch row.kind {
                    case .day(let day):
                        Text(day.projects).foregroundStyle(.secondary).lineLimit(1)
                    case .entry(let entry):
                        HStack(spacing: 4) {
                            Text(entry.description).lineLimit(1)
                            ForEach(entry.tags, id: \.self) { tag in
                                Text(tag)
                                    .font(.caption)
                                    .padding(.horizontal, 5)
                                    .background(.quaternary, in: Capsule())
                            }
                        }
                    }
                }
            }
            .safeAreaInset(edge: .top, spacing: 0) {
                HStack {
                    Spacer()
                    Button(newestFirst ? "Newest first" : "Oldest first", systemImage: "arrow.up.arrow.down") {
                        newestFirst.toggle()
                    }
                    .buttonStyle(.borderless)
                    .font(.callout)
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 4)
            }
        }
    }

    private var rows: [DayTableRow] {
        let ordered = newestFirst ? days : days.reversed()
        return ordered.map { day in
            let entries = newestFirst ? day.entries.reversed() : day.entries
            return DayTableRow(
                id: day.date,
                kind: .day(day),
                children: entries.map { DayTableRow(id: "\($0.key.date)#\($0.key.index)", kind: .entry($0), children: nil) }
            )
        }
    }
}

/// A row of the outline: a day, or one of its entries.
struct DayTableRow: Identifiable {
    enum Kind {
        case day(DayRow)
        case entry(EntryRow)
    }

    let id: String
    let kind: Kind
    let children: [DayTableRow]?

    var totalMinutes: Int64 {
        switch kind {
        case .day(let day): day.totalMinutes
        case .entry(let entry): entry.netMinutes
        }
    }

    var breakText: String {
        switch kind {
        case .day(let day): day.breakMinutes > 0 ? formatHm(day.breakMinutes) : ""
        case .entry(let entry): entry.breakMinutes > 0 ? "\(entry.breakMinutes)min" : ""
        }
    }
}
