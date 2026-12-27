import SwiftUI

extension Friends {
    /// Whether the linked app of a chat wants no translation, no voice to text and no Assistant there. Its own translations are still shown.
    /// `row`: what the list says of it, which is here before the apps are asked for again.
    func leftAlone(_ chat: String, row: JSON = [:]) -> Bool {
        guard LinkedChat.isRef(chat) else { return false }
        let open = self.chat.text("conversation_id") == chat ? self.chat : previews[chat] ?? [:]
        return row.object("app")["ai"] as? Bool == false || open.object("app")["ai"] as? Bool == false || apps.contains { $0.leftAlone && LinkedChat.inApp(chat,$0.id) }
    }

    /// The same for many at once, also by what the list says now.
    func leftAlone(of chats: [String]) -> Set<String> {
        let marked = Set(list.rows("rows").filter { $0.object("app")["ai"] as? Bool == false }.map { $0.text("conversation_id") })
        return Set(chats.filter { marked.contains($0) || leftAlone($0) })
    }
}

/// All chats of a linked app in the reader's language, or only one: asked once for each app and whoever translates.
extension Translation {
    /// Nobody was chosen to translate yet, and the library knows that this app asks first.
    var asksFirst: Bool { state.text("engine").isEmpty && state.flag("first") }
    /// Whether all chats of a linked app can be turned on at once.
    var takesApps: Bool {
        guard state["apps"] != nil, !state.flag("all") else { return false }
        return state.text("engine").isEmpty ? asksFirst && offers("relay") : state.flag("on")
    }
    func covers(_ app: LinkedApp) -> Bool { (state["apps"] as? [String] ?? []).contains(app.id) }

    /// Also where only the linked app's own translations are shown.
    static func shown(_ translate: JSON) -> Bool { translate.flag("on") || translate.flag("given") }

    /// The linked app translated only some of the messages here, and somebody can do the others.
    func leaves(_ translate: JSON) -> Bool {
        guard translate.flag("rest"), translate.flag("given"), !translate.flag("on") else { return false }
        return state.text("engine").isEmpty ? offers("device") || offers("relay") : state.flag("on")
    }

    static func app(of chat: String) -> LinkedApp? {
        guard LinkedChat.isRef(chat) else { return nil }
        return Friends.shared.apps.first { $0.linked && LinkedChat.inApp(chat,$0.id) }
    }

    /// Shows the translations the linked app sends along. False: it has none here, and somebody has to be asked. Nil: it didn’t work.
    func bringBack(_ chat: String, done: @escaping (Bool?) -> Void) {
        Friends.shared.call("translate_chat",["conversation_id":chat,"on":true],showResultMessage:false,
                            failure:{ done($0.text("code") == "not_allowed" ? false : nil) }) { _ in done(true) }
    }

    /// `done` hears whether it worked. With `chat`, that one is translated afterwards even if it was turned off before.
    func all(_ app: LinkedApp, on: Bool, for chat: String? = nil, done: @escaping (Bool) -> Void = { _ in }) {
        var fields: JSON = ["app":app.id,"on":on]
        if on && state.text("engine") != "device" { fields["agreed"] = true }
        Friends.shared.call("translate_app",fields,showResultMessage:false,failure:{ _ in
            Friends.shared.notice = Self.unchanged
            done(false)
        }) { _ in
            self.load()
            guard on, let chat else { done(true); return }
            Task { @MainActor in
                let now = try? await Friends.shared.glance("conversation_preview",["conversation_id":chat],as:chat)
                if now?.object("translate").flag("on") == true { done(true) } else { self.turn(chat,on:true,done:done) }
            }
        }
    }

    // MARK: What was answered, on this device

    private static let place = "translationAnswers"
    private func answer(_ what: String) -> String { [Friends.shared.folderAccount,state.text("engine"),what].joined(separator:"/") }
    private func has(_ what: String) -> Bool { (UserDefaults.standard.stringArray(forKey:Self.place) ?? []).contains(answer(what)) }

    func wasAsked(_ app: LinkedApp) -> Bool { has("app/" + app.id) }
    /// Whether the person agreed in this question to where the messages go.
    var wasTold: Bool { has("told") }
    func remember(_ app: LinkedApp) {
        let all = Set(UserDefaults.standard.stringArray(forKey:Self.place) ?? []).union([answer("told"),answer("app/" + app.id)])
        UserDefaults.standard.set(all.sorted(),forKey:Self.place)
    }
}

/// All chats of the app, or only this one? The answer translates.
struct AppQuestion: Identifiable {
    let app: LinkedApp
    /// Who can translate, the free one first.
    let ways: [String]
    /// Who does now, or would.
    let engine: String
    /// The person agreed to that before.
    let told: Bool
    var id: String { app.id }

    init(_ app: LinkedApp) {
        let own = Translation.shared
        self.app = app
        engine = own.state.text("engine").nonempty ?? "relay"
        told = own.wasTold
        // The chats that are on stay on only then.
        ways = !told && engine == "openrouter" && own.state.flag("keeps") && own.offers("relay") ? ["relay",engine] : [engine]
    }
}

struct AsksForApp: View {
    let question: AppQuestion
    /// Who translates, and whether all chats are meant.
    let answered: (String, Bool) -> Void
    @Environment(\.dismiss) private var dismiss
    @ObservedObject private var own = Translation.shared
    @State private var way: String

    init(_ question: AppQuestion, answered: @escaping (String, Bool) -> Void) {
        self.question = question
        self.answered = answered
        _way = State(initialValue:question.engine)
    }

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment:.leading,spacing:14) {
                    if question.ways.count > 1 {
                        ForEach(question.ways,id:\.self) { each in
                            Button { way = each } label: {
                                HStack(spacing:12) {
                                    Image(systemName:way == each ? "checkmark.circle.fill" : "circle").shown().foregroundStyle(.tint)
                                    VStack(alignment:.leading,spacing:3) {
                                        if each == "relay" { Words("Free") } else { Words("OpenRouter, with your key") }
                                        goes(each).font(.footnote).foregroundStyle(.secondary)
                                    }
                                    Spacer(minLength:0)
                                }.multilineTextAlignment(.leading).contentShape(Rectangle())
                            }.buttonStyle(.plain).accessibilityAddTraits(way == each ? .isSelected : [])
                        }
                        if way != question.engine { Words("Your other translated chats change to it too.") }
                    } else if !question.told { goes(way) }
                    // Only our server translates before a message is on screen.
                    if way == "relay" { Words("New messages arrive translated, older ones when you scroll to them.") }
                    else { Words("Messages are translated as you read them.") }
                    VStack(spacing:8) {
                        Button { answer(true) } label: { Text("All \(question.app.name) chats").frame(maxWidth:.infinity) }.buttonStyle(.borderedProminent)
                        Button { answer(false) } label: { Words("Only this chat").frame(maxWidth:.infinity) }.buttonStyle(.bordered)
                    }.controlSize(.large).padding(.top,6)
                }.frame(maxWidth:.infinity,alignment:.leading).padding()
            }
            .screen("Translate chats",title:"Translate to \(Translation.name(own.state.text("to").nonempty ?? "en"))").navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement:.cancellationAction) { Button(words:"Cancel") { dismiss() } } }
        }.presentationDetents([.medium,.large])
    }

    @ViewBuilder private func goes(_ engine: String) -> some View {
        switch engine {
        case "relay": Words("What others write goes to our server, which translates it and doesn’t keep it.")
        case "openrouter": Words("What others write goes to OpenRouter and the company behind the model. Your key pays for it.")
        default: EmptyView()
        }
    }

    private func answer(_ every: Bool) {
        dismiss()
        answered(way,every)
    }
}
