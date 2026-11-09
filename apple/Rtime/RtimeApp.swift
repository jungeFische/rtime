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
    }
}
