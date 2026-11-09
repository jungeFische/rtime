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

    private(set) var overview: Overview?
    var error: String?
    var notice: String?
    var mode: Mode = .days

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
    func stepPeriod(_ delta: Int32) { update { $0.stepPeriod(delta: delta) } }
    func setBillable(_ billable: Billable) { update { $0.setBillable(billable: billable) } }
    func toggle(_ facet: FilterFacet, _ name: String) { update { $0.toggleValue(facet: facet, name: name) } }
    func isolate(_ facet: FilterFacet, _ name: String) { update { $0.isolateValue(facet: facet, name: name) } }
    func resetFilters() { update { $0.resetFilters() } }

    /// Account view → that account's days, like Enter in the TUI.
    func showAccount(_ account: String) {
        update { $0.showAccount(account: account) }
        mode = .days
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
                if sheet.pollExternalChange() {
                    self.reload()
                    self.notice = "Reloaded after an external change."
                }
            }
        }
    }
}
