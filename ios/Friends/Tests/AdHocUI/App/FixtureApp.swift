import SwiftUI

@main
@MainActor
struct SZAdHocFixtureApp: App {
    @StateObject private var updates: AppUpdates
    @State private var handoffURL = ""

    init() {
        _updates = StateObject(wrappedValue: AppUpdates(fixture: true))
    }

    var body: some Scene {
        WindowGroup {
            NavigationStack {
                List {
                    AppUpdateRow(updates: updates)
                        .accessibilityIdentifier("adhocAppUpdatesRow")
                }
                .navigationTitle("SZ Chat")
            }
            .overlay(alignment: .bottom) {
                if !handoffURL.isEmpty {
                    Text(handoffURL)
                        .accessibilityIdentifier("capturedHandoffURL")
                        .padding(8)
                        .background(.regularMaterial)
                }
            }
            .environment(\.openURL, OpenURLAction { url in
                handoffURL = url.absoluteString
                return .handled
            })
        }
    }
}
