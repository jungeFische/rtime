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
            }
        }
    }
}
