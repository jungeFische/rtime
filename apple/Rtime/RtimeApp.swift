import SwiftUI

@main
struct RtimeApp: App {
    @State private var model = TimesheetModel()

    var body: some Scene {
        WindowGroup {
            ContentView(model: model)
                .frame(minWidth: 640, minHeight: 420)
                .task { model.openInitialFile() }
        }
    }
}
