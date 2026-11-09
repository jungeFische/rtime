import Foundation
import Observation

/// The open timesheet as SwiftUI sees it. All numbers and filter rules come
/// from rtime-core through the generated `Timesheet` bindings; this class only
/// forwards actions and keeps the latest `Overview`.
@MainActor
@Observable
final class TimesheetModel {
    enum Mode: String, CaseIterable, Identifiable {
        case days = "Days"
        case accounts = "Accounts"
        var id: Self { self }
    }

    /// The entry dialog: `key` is nil for a new entry.
    struct EntryForm: Identifiable {
        let id = UUID()
        let key: EntryKey?
        var draft: EntryDraft
        var error: String?
    }

    private(set) var overview: Overview?
    var error: String?
    var notice: String?
    var mode: Mode = .days
    var form: EntryForm?
    /// Entry waiting for the delete confirmation.
    var pendingDelete: EntryKey?
    /// The file changed while the form was open; reload once it closes.
    private var reloadPending = false

    private var sheet: Timesheet?
    private var watch: Task<Void, Never>?

    private static let lastFileKey = "lastFile"
    private static let pollInterval: Duration = .milliseconds(500)

    // MARK: File

    /// `RTIME_FILE`, else the file opened last time.
    func openInitialFile() {
        let env = ProcessInfo.processInfo.environment["RTIME_FILE"].flatMap { $0.isEmpty ? nil : $0 }
        let path = env ?? UserDefaults.standard.string(forKey: Self.lastFileKey)
        if let path, FileManager.default.fileExists(atPath: path) {
            open(path: path)
        }
    }

    func open(path: String) {
        do {
            let sheet = try Timesheet.open(path: path)
            self.sheet = sheet
            overview = sheet.overview()
            error = nil
            notice = nil
            UserDefaults.standard.set(path, forKey: Self.lastFileKey)
            startWatching()
        } catch {
            self.error = "\(error)"
        }
    }

    func reload() {
        guard let sheet else { return }
        do {
            try sheet.reload()
            overview = sheet.overview()
            error = nil
        } catch {
            self.error = "\(error)"
        }
    }

    // MARK: Filters

    func setDateRange(_ range: DateRange) { update { $0.setDateRange(range: range) } }
    func stepPeriod(_ range: DateRange, _ delta: Int32) { update { $0.stepPeriod(range: range, delta: delta) } }
    func setBillable(_ billable: Billable) { update { $0.setBillable(billable: billable) } }
    func showOnly(_ facet: FilterFacet, _ name: String) { update { $0.showOnly(facet: facet, name: name) } }
    func showAll(_ facet: FilterFacet) { update { $0.showAll(facet: facet) } }
    func toggle(_ facet: FilterFacet, _ name: String) { update { $0.toggleValue(facet: facet, name: name) } }
    func resetFilters() { update { $0.resetFilters() } }

    /// Account view → that account's days, like Enter in the TUI.
    func showAccount(_ account: String) {
        update { $0.showOnly(facet: .account, name: account) }
        mode = .days
    }

    // MARK: Entries

    func edit(_ key: EntryKey) {
        guard let sheet else { return }
        do {
            form = EntryForm(key: key, draft: try sheet.entry(key: key))
        } catch {
            self.error = "\(error)"
        }
    }

    /// New entry on `date` (default: today), prefilled like `n` in the TUI.
    func add(on date: String? = nil) {
        guard let sheet, let overview else { return }
        do {
            form = EntryForm(key: nil, draft: try sheet.newEntry(date: date ?? overview.today))
        } catch {
            self.error = "\(error)"
        }
    }

    /// Save the form; it stays open with the message when the core refuses.
    func save(_ draft: EntryDraft) {
        guard let sheet, let current = form else { return }
        do {
            try sheet.saveEntry(key: current.key, draft: draft)
            overview = sheet.overview()
            closeForm()
        } catch {
            form?.draft = draft
            form?.error = "\(error)"
        }
    }

    func delete(_ key: EntryKey) {
        guard let sheet else { return }
        do {
            try sheet.deleteEntry(key: key)
            overview = sheet.overview()
            if form?.key == key { closeForm() }
        } catch {
            if form != nil { form?.error = "\(error)" } else { self.error = "\(error)" }
        }
    }

    func closeForm() {
        form = nil
        if reloadPending {
            reloadPending = false
            reload()
            notice = "Reloaded after an external change."
        }
    }

    private func update(_ change: (Timesheet) -> Void) {
        guard let sheet else { return }
        change(sheet)
        overview = sheet.overview()
    }

    // MARK: Watching

    /// Reload when someone else (an editor, the TUI) changes the file.
    private func startWatching() {
        watch?.cancel()
        watch = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: Self.pollInterval)
                guard let self, let sheet = self.sheet else { return }
                guard sheet.pollExternalChange() else { continue }
                if self.form != nil {
                    // Entry keys in the open form may no longer match the file.
                    self.reloadPending = true
                    self.notice = "The file changed on disk. It reloads when you close the form."
                } else {
                    self.reload()
                    self.notice = "Reloaded after an external change."
                }
            }
        }
    }
}
