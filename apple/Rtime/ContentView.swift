import SwiftUI
import UniformTypeIdentifiers

struct ContentView: View {
    @Bindable var model: TimesheetModel
    @State private var choosingFile = false

    var body: some View {
        Group {
            if let overview = model.overview {
                NavigationSplitView {
                    FilterSidebar(model: model, filters: overview.filters)
                        .navigationSplitViewColumnWidth(min: 200, ideal: 240)
                } detail: {
                    detail(overview)
                }
            } else {
                welcome
            }
        }
        .toolbar {
            if model.overview != nil {
                ToolbarItem(placement: .principal) {
                    Picker("View", selection: $model.mode) {
                        ForEach(TimesheetModel.Mode.allCases) { Text($0.rawValue).tag($0) }
                    }
                    .pickerStyle(.segmented)
                    .help("Days or accounts (g in the TUI)")
                }
                ToolbarItem {
                    Button("Reload", systemImage: "arrow.clockwise") { model.reload() }
                        .help("Read the file again")
                }
            }
            if let overview = model.overview {
                ToolbarItem {
                    LiveBadge(live: overview.live) { model.stopLive() }
                }
                ToolbarItem {
                    Button("Switch Project", systemImage: "arrow.triangle.swap") { model.switchProject() }
                        .help("Stop the live entry and start a new one now (⇧⌘N, p in the TUI)")
                }
                ToolbarItem {
                    Button("New Entry", systemImage: "plus") { model.add() }
                        .help("New entry today (⌘N)")
                }
            }
            ToolbarItem {
                Button("Open…", systemImage: "folder") { choosingFile = true }
            }
        }
        .sheet(item: $model.form) { form in
            if let names = model.overview?.names {
                EntryFormView(
                    form: form,
                    names: names,
                    suggest: { model.suggestions(account: $0, query: $1) },
                    onSave: { model.save($0) },
                    onDelete: { model.delete($0) },
                    onCancel: { model.closeForm() }
                )
            }
        }
        .confirmationDialog(
            "Delete this entry?",
            isPresented: Binding(get: { model.pendingDelete != nil }, set: { if !$0 { model.pendingDelete = nil } })
        ) {
            Button("Delete", role: .destructive) {
                if let key = model.pendingDelete { model.delete(key) }
                model.pendingDelete = nil
            }
        } message: {
            Text("It is removed from the file right away.")
        }
        .fileImporter(isPresented: $choosingFile, allowedContentTypes: [.yaml, .plainText]) { result in
            if case .success(let url) = result {
                model.open(path: url.path)
            }
        }
        .navigationTitle(model.overview.map { URL(fileURLWithPath: $0.path).lastPathComponent } ?? "rtime")
        .navigationSubtitle(model.overview?.path ?? "")
    }

    private func detail(_ overview: Overview) -> some View {
        VStack(spacing: 0) {
            if let error = model.error {
                Banner(text: error, color: .red) { model.error = nil }
            }
            if let notice = model.notice {
                Banner(text: notice, color: .blue) { model.notice = nil }
            }
            SummaryBar(overview: overview) { model.resetFilters() }
            Divider()
            switch model.mode {
            case .days:
                DayTable(
                    days: overview.days,
                    onEdit: { model.edit($0) },
                    onAdd: { model.add(on: $0) },
                    onDelete: { model.pendingDelete = $0 },
                    onToggleLive: { key, live in live ? model.stopLive() : model.startLive(key) }
                )
            case .accounts:
                AccountTable(accounts: overview.accounts) { model.showAccount($0) }
            }
            if !overview.warnings.isEmpty {
                Divider()
                Warnings(warnings: overview.warnings)
            }
        }
    }

    private var welcome: some View {
        ContentUnavailableView {
            Label("No timesheet open", systemImage: "clock")
        } description: {
            Text(model.error ?? "Open a timesheet YAML file to get started.")
        } actions: {
            Button("Open…") { choosingFile = true }
                .buttonStyle(.borderedProminent)
        }
    }
}

/// The entry being tracked, with its running time and a Stop button.
struct LiveBadge: View {
    let live: LiveEntry?
    let onStop: () -> Void

    var body: some View {
        if let live {
            HStack(spacing: 6) {
                Circle().fill(.green).frame(width: 8, height: 8)
                Text(live.project.isEmpty ? "(no project)" : live.project).lineLimit(1)
                Text(formatHm(live.minutes)).monospacedDigit().foregroundStyle(.secondary)
                Button("Stop", systemImage: "stop.fill", action: onStop)
                    .labelStyle(.iconOnly)
                    .buttonStyle(.borderless)
                    .help("Stop tracking (⌘.)")
            }
            .padding(.horizontal, 8)
            .help("Live since \(live.start)\(live.description.isEmpty ? "" : " · " + live.description)")
        }
    }
}

/// Totals over what the filters show, and a way out when they hide something.
struct SummaryBar: View {
    let overview: Overview
    let onReset: () -> Void

    var body: some View {
        HStack(spacing: 18) {
            total("Total", overview.totalMinutes)
            total("Billable", overview.billableMinutes)
            total("Non-billable", overview.totalMinutes - overview.billableMinutes)
            Spacer()
            if overview.filters.hidden > 0 {
                Text("Filtered · \(overview.filters.hidden) hidden")
                    .font(.callout)
                    .padding(.horizontal, 8)
                    .padding(.vertical, 2)
                    .background(.purple.opacity(0.15), in: Capsule())
                    .foregroundStyle(.purple)
                Button("Reset", action: onReset)
                    .buttonStyle(.link)
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
    }

    private func total(_ title: String, _ minutes: Int64) -> some View {
        HStack(spacing: 4) {
            Text(title).foregroundStyle(.secondary)
            Text(formatHm(minutes)).fontWeight(.semibold).monospacedDigit()
        }
    }
}

struct Warnings: View {
    let warnings: [String]
    @State private var expanded = false

    var body: some View {
        DisclosureGroup(isExpanded: $expanded) {
            ScrollView {
                VStack(alignment: .leading, spacing: 2) {
                    ForEach(warnings, id: \.self) { Text($0).textSelection(.enabled) }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .frame(maxHeight: 120)
        } label: {
            Label("\(warnings.count) overlap\(warnings.count == 1 ? "" : "s")", systemImage: "exclamationmark.triangle")
                .foregroundStyle(.orange)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 6)
    }
}

struct Banner: View {
    let text: String
    let color: Color
    let onDismiss: () -> Void

    var body: some View {
        HStack {
            Text(text).textSelection(.enabled)
            Spacer()
            Button("Dismiss", action: onDismiss).buttonStyle(.link)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 6)
        .background(color.opacity(0.15))
    }
}
