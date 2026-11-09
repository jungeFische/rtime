import Foundation
import Observation

/// The open timesheet as SwiftUI sees it. All numbers come from rtime-core
/// through the generated `Timesheet` bindings.
@MainActor
@Observable
final class TimesheetModel {
    private(set) var overview: Overview?
    var error: String?

    private var sheet: Timesheet?
    private var watch: Task<Void, Never>?

    private static let lastFileKey = "lastFile"
    private static let pollInterval: Duration = .milliseconds(500)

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

    /// Reload when someone else (an editor, the TUI) changes the file.
    private func startWatching() {
        watch?.cancel()
        watch = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: Self.pollInterval)
                guard let self, let sheet = self.sheet else { return }
                if sheet.pollExternalChange() {
                    self.reload()
                }
            }
        }
    }
}

/// `90` → `1:30`.
func formatHm(_ minutes: Int64) -> String {
    String(format: "%d:%02d", minutes / 60, minutes % 60)
}
