import SwiftUI

/// Below a linked app: all its chats in the reader's language, later ones too.
struct AppTranslation: View {
    let app: LinkedApp
    @EnvironmentObject private var core: Friends
    @ObservedObject private var own = Translation.shared
    @State private var wanted: Bool?
    @State private var asking = false

    /// Not while translation is off, or on for all chats anyway.
    static func shows(_ app: LinkedApp, _ state: JSON) -> Bool {
        app.linked && !app.leftAlone && state["apps"] != nil && state.flag("on") && !state.text("engine").isEmpty && !state.flag("all")
    }

    var body: some View {
        if Self.shows(app,own.state) {
            let on = (own.state["apps"] as? [String] ?? []).contains(app.id)
            Toggle(words:"Translate all chats",isOn:Binding(get:{ wanted ?? on },set:{ next in
                if next && own.state.text("engine") != "device" { asking = true } else { change(next) }
            }))
            .accessibilityLabel("Translate all \(app.name) chats").padding(.leading,44).listRowSeparator(.hidden,edges:.top)
            .disabled(wanted != nil)
            .findable("Translate all chats",first:app.id == core.apps.first { Self.shows($0,own.state) }?.id)
            // Linking an app again starts without it.
            .onAppear { own.load() }
            .alert("Translate all \(app.name) chats?",isPresented:$asking) {
                Button("Translate") { change(true) }
                Button("Cancel",role:.cancel) {}
            } message: {
                if own.state.text("engine") == "relay" {
                    Text("Messages others write in all your \(app.name) chats, also in new ones, will be sent to our server, which translates them and doesn’t keep them.")
                } else {
                    Text("Messages others write in all your \(app.name) chats, also in new ones, will go to OpenRouter and the company behind the model. Your key pays for it.")
                }
            }
        }
    }

    private func change(_ on: Bool) {
        wanted = on
        var fields: JSON = ["app":app.id,"on":on]
        // It was asked just now.
        if on && own.state.text("engine") != "device" { fields["agreed"] = true }
        core.call("translate_app",fields,showResultMessage:false,failure:{ _ in
            wanted = nil
            core.notice = Translation.unchanged
        }) { _ in own.load(failure:{ wanted = nil }) { wanted = nil } }
    }
}
