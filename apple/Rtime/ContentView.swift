import SwiftUI
import UniformTypeIdentifiers

struct ContentView: View {
    let model: TimesheetModel
    @State private var choosingFile = false

    var body: some View {
        content
            .toolbar {
                ToolbarItem {
                    Button("Open…", systemImage: "folder") { choosingFile = true }
                }
                ToolbarItem {
                    Button("Reload", systemImage: "arrow.clockwise") { model.reload() }
                        .disabled(model.overview == nil)
                }
            }
            .fileImporter(isPresented: $choosingFile, allowedContentTypes: [.yaml, .plainText]) { result in
                if case .success(let url) = result {
                    model.open(path: url.path)
                }
            }
            .navigationTitle(model.overview.map { URL(fileURLWithPath: $0.path).lastPathComponent } ?? "rtime")
            .navigationSubtitle(model.overview.map { "\($0.totalEntries) entries · \(formatHm($0.totalMinutes))" } ?? "")
    }

    @ViewBuilder
    private var content: some View {
        if let overview = model.overview {
            VStack(spacing: 0) {
                if let error = model.error {
                    banner(error, color: .red)
                }
                ForEach(overview.warnings, id: \.self) { banner($0, color: .orange) }
                DayTable(days: overview.days)
            }
        } else {
            ContentUnavailableView {
                Label("No timesheet open", systemImage: "clock")
            } description: {
                Text(model.error ?? "Open a timesheet YAML file.")
            } actions: {
                Button("Open…") { choosingFile = true }
            }
        }
    }

    private func banner(_ text: String, color: Color) -> some View {
        Text(text)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(8)
            .background(color.opacity(0.15))
    }
}

struct DayTable: View {
    let days: [DayRow]

    var body: some View {
        Table(days) {
            TableColumn("Date", value: \.date)
                .width(min: 90, ideal: 100)
            TableColumn("Entries") { Text("\($0.entryCount)").monospacedDigit() }
                .width(min: 50, ideal: 60)
            TableColumn("Total") { Text(formatHm($0.totalMinutes)).monospacedDigit() }
                .width(min: 50, ideal: 60)
            TableColumn("Billable") { Text(formatHm($0.billableMinutes)).monospacedDigit() }
                .width(min: 50, ideal: 60)
            TableColumn("Projects", value: \.projects)
        }
    }
}

extension DayRow: Identifiable {
    public var id: String { date }
}
