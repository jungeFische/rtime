import SwiftUI

/// One row per account, for billing a month. Double-click shows the account's
/// days (Enter in the TUI).
struct AccountTable: View {
    let accounts: [AccountRow]
    let onSelect: (String) -> Void

    var body: some View {
        if accounts.isEmpty {
            ContentUnavailableView("No entries match the filters", systemImage: "line.3.horizontal.decrease.circle")
        } else {
            Table(accounts) {
                TableColumn("Account") { row in
                    Text(row.label)
                        .italic(row.account.isEmpty)
                        .foregroundStyle(row.account.isEmpty ? .secondary : .primary)
                }
                .width(min: 140, ideal: 220)
                TableColumn("Entries") { Text("\($0.entryCount)").monospacedDigit() }
                    .width(min: 50, ideal: 60)
                    .alignment(.trailing)
                TableColumn("Total") { Text(formatHm($0.totalMinutes)).monospacedDigit() }
                    .width(min: 70, ideal: 80)
                    .alignment(.trailing)
                TableColumn("Billable") { Text(formatHm($0.billableMinutes)).monospacedDigit() }
                    .width(min: 70, ideal: 80)
                    .alignment(.trailing)
                TableColumn("Projects") { Text($0.projects).foregroundStyle(.secondary).lineLimit(1) }
            }
            .contextMenu(forSelectionType: AccountRow.ID.self) { ids in
                if let id = ids.first {
                    Button("Show this account's entries") { onSelect(id) }
                }
            } primaryAction: { ids in
                if let id = ids.first { onSelect(id) }
            }
        }
    }
}

extension AccountRow: Identifiable {
    public var id: String { account }
}
