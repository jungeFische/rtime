import SwiftUI

@main
struct RtimeApp: App {
    @State private var model = TimesheetModel()

    var body: some Scene {
        WindowGroup {
            ContentView(model: model)
                .frame(minWidth: 900, minHeight: 500)
                .task { model.openInitialFile() }
        }
        .commands {
            CommandGroup(replacing: .newItem) {
                Button("New Entry") { model.add() }
                    .keyboardShortcut("n")
                    .disabled(model.overview == nil)
                Button("Switch Project") { model.switchProject() }
                    .keyboardShortcut("n", modifiers: [.command, .shift])
                    .disabled(model.overview == nil)
                Button("Stop Tracking") { model.stopLive() }
                    .keyboardShortcut(".")
                    .disabled(model.overview?.live == nil)
            }
        }
    }
}
