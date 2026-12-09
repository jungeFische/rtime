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
        /// From Switch Project: the saved entry becomes the live one.
        var startsLive = false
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
    /// How often the live entry's running time is redrawn.
    private static let liveRefresh: Duration = .seconds(15)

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
        let wasLive = overview?.live != nil
        do {
            try sheet.reload()
            overview = sheet.overview()
            error = nil
            if wasLive && overview?.live == nil {
                notice = "Live tracking stopped: the running entry was changed outside the app."
            }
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
            openForm(EntryForm(key: key, draft: try sheet.entry(key: key)))
        } catch {
            self.error = "\(error)"
        }
    }

    /// New entry on `date` (default: today), prefilled like `n` in the TUI.
    func add(on date: String? = nil) {
        guard let sheet, let overview else { return }
        do {
            openForm(EntryForm(key: nil, draft: try sheet.newEntry(date: date ?? overview.today)))
        } catch {
            self.error = "\(error)"
        }
    }

    /// `p` in the TUI: stop the live entry and start a new one after the form.
    func switchProject() {
        guard let sheet else { return }
        do {
            let draft = try sheet.switchProject()
            overview = sheet.overview()
            openForm(EntryForm(key: nil, draft: draft, startsLive: true))
        } catch {
            self.error = "\(error)"
        }
    }

    private func openForm(_ entryForm: EntryForm) {
        if let message = sheet?.refreshFavorites() {
            notice = message
        }
        form = entryForm
    }

    /// Save the form; it stays open with the message when the core refuses.
    func save(_ draft: EntryDraft) {
        guard let sheet, let current = form else { return }
        do {
            if current.startsLive {
                _ = try sheet.saveNewLive(draft: draft)
            } else {
                _ = try sheet.saveEntry(key: current.key, draft: draft)
            }
            overview = sheet.overview()
            closeForm()
        } catch {
            form?.draft = draft
            form?.error = "\(error)"
        }
    }

    /// Descriptions for the form: favorites and recent ones for `account`.
    func suggestions(account: String, query: String) -> [DescriptionSuggestion] {
        sheet?.suggestions(account: account, query: query) ?? []
    }

    // MARK: Live tracking

    func startLive(_ key: EntryKey) { perform { _ = try $0.startLive(key: key) } }
    func stopLive() { perform { try $0.stopLive() } }

    private func perform(_ action: (Timesheet) throws -> Void) {
        guard let sheet else { return }
        do {
            try action(sheet)
            overview = sheet.overview()
        } catch {
            self.error = "\(error)"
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
            notice = "Reloaded after an external change."
            reload()
        }
    }

    private func update(_ change: (Timesheet) -> Void) {
        guard let sheet else { return }
        change(sheet)
        overview = sheet.overview()
    }

    // MARK: Watching

    /// Reload when someone else (an editor, the TUI) changes the file; while an
    /// entry is live, save it once a minute and keep its running time current.
    private func startWatching() {
        watch?.cancel()
        watch = Task { [weak self] in
            var lastRefresh = ContinuousClock.now
            while !Task.isCancelled {
                try? await Task.sleep(for: Self.pollInterval)
                guard let self, let sheet = self.sheet else { return }
                // External changes first: a live save must never write over them
                // (the core refuses anyway while the file differs).
                if sheet.pollExternalChange() {
                    if self.form != nil {
                        // The form edits the version it was opened on.
                        self.reloadPending = true
                        self.notice = "The file changed on disk. It reloads when you close the form."
                    } else {
                        self.notice = "Reloaded after an external change."
                        self.reload()
                    }
                    continue
                }
                if self.reloadPending { continue }
                // A failed live save is shown; the core tries again after the
                // save interval (and a change on disk is reported by the next poll).
                var saved = false
                let liveBefore = self.overview?.live?.key
                do {
                    saved = try sheet.tick()
                } catch {
                    self.error = "\(error)"
                }
                let due = self.overview?.live != nil && ContinuousClock.now - lastRefresh >= Self.liveRefresh
                if saved || due {
                    self.overview = sheet.overview()
                    lastRefresh = .now
                }
                // At midnight the core splits the live entry: a copy for today
                // takes over.
                if saved, let before = liveBefore, let after = self.overview?.live?.key, after != before {
                    self.notice = "Live tracking continues on today from 00:00."
                }
            }
        }
    }
}
