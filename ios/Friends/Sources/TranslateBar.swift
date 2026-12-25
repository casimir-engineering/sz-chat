import SwiftUI

/// What somebody wants translated.
enum TranslateUse: Equatable {
    case messages([String])
    case chat(next: Bool)
}

/// The slim bar at the top of a chat in another language.
struct TranslateBar: View {
    let id: String
    let translate: JSON
    let start: (TranslateUse) -> Void
    @ObservedObject private var own = Translation.shared
    @State private var asking = false
    @State private var others = false

    /// Not where the person said no: to translation, to this bar, or to downloading the language.
    static func shows(_ translate: JSON) -> Bool {
        let language = translate.text("language"), state = Translation.shared.state
        guard Friends.shared.translatesSingle, !language.isEmpty, !translate.flag("hidden"), state.flag("on"), !state.text("engine").isEmpty else { return false }
        return translate.flag("on") || state.text("engine") != "device" || !DeclinedLanguages.has(language)
    }

    var body: some View {
        let on = translate.flag("on")
        let to = own.state.text("to").nonempty ?? "en"
        HStack(spacing:0) {
            Button { if on { Translation.shared.turn(id,on:false) } else { asking = true } } label: {
                Label {
                    Text(verbatim:on ? "Show original messages" : "Translate to \(Translation.name(to))").shown().lineLimit(1)
                } icon: { Image(systemName:"character.bubble").shown() }
                    .font(.subheadline).foregroundStyle(.tint).frame(maxWidth:.infinity,minHeight:44,alignment:.leading).contentShape(Rectangle())
            }.buttonStyle(.plain)
            Menu {
                Button { others = true } label: { Label("Translate to another language",systemImage:"globe").shown() }
                Button { Translation.shared.never(translate.text("language")) } label: {
                    Label("Never translate \(Translation.spoken(translate.text("language")))",systemImage:"nosign").shown()
                }
                Button { Translation.shared.hideBar(id) } label: { Label("Hide this bar in this chat",systemImage:"eye.slash").shown() }
            } label: {
                Image(systemName:"ellipsis").shown().foregroundStyle(.secondary).frame(width:44,height:44).contentShape(Rectangle())
            }.accessibilityLabel("Translation options")
        }
        .padding(.leading).background(.bar).overlay(alignment:.bottom) { Divider() }
        .asksHow($asking) { start(.chat(next:$0)) }
        .coveredSheet(isPresented:$others) {
            NavigationStack {
                LanguageList(name:"Translate to",known:own.state["languages"] as? [String] ?? [],chosen:[to]) { Translation.shared.change(["to":$0]) }
                    .toolbar { ToolbarItem(placement:.cancellationAction) { Button(words:"Cancel") { others = false } } }
            }
        }
    }
}

/// All messages of a chat, or only those still to come.
private struct AsksHow: ViewModifier {
    @Binding var asking: Bool
    let start: (Bool) -> Void
    @ObservedObject private var own = Translation.shared

    func body(content: Content) -> some View {
        content.alert("Translate to \(Translation.name(own.state.text("to").nonempty ?? "en"))",isPresented:$asking) {
            Button("All messages") { start(false) }
            Button("From the next message on") { start(true) }
            Button("Cancel",role:.cancel) {}
        } message: {
            switch own.state.text("engine") {
            case "openrouter": Text("Messages others write here will go to OpenRouter and the company behind the model.")
            case "relay": Text("Messages others write here will be sent to our server, which translates them and doesn’t keep them.")
            default: EmptyView()
            }
        }
    }
}

extension View {
    func asksHow(_ asking: Binding<Bool>, start: @escaping (Bool) -> Void) -> some View { modifier(AsksHow(asking:asking,start:start)) }

    /// Does what is put in `use`, after the questions that are still open: who translates, and a language to download.
    func translates(_ use: Binding<TranslateUse?>, in chat: String, settings: @escaping () -> Void) -> some View {
        modifier(Translates(use:use,chat:chat,settings:settings))
    }
}

private struct Translates: ViewModifier {
    @Binding var use: TranslateUse?
    let chat: String
    let settings: () -> Void
    /// The languages that aren’t on this device.
    private struct Missing { let use: TranslateUse; let languages: [String] }
    @ObservedObject private var own = Translation.shared
    @EnvironmentObject private var core: Friends
    @State private var missing: Missing?
    @State private var server: TranslateUse?
    @State private var pair: LanguagePair?
    @State private var after: Missing?

    private var phone: String { UIDevice.current.userInterfaceIdiom == .pad ? "iPad" : "iPhone" }

    func body(content: Content) -> some View {
        content
            .onChange(of:use) { _,next in
                guard let next else { return }
                use = nil
                begin(next)
            }
            .downloadsLanguages($pair) {}
            .onChange(of:pair) { old,now in
                if let old, now == nil, let waiting = after {
                    after = nil
                    Task { await came(old,waiting) }
                }
            }
            .alert("Send messages to our server?",isPresented:Binding(get:{ server != nil },set:{ if !$0 { server = nil } }),presenting:server) { asked in
                Button("Translate") { agree(asked) }
                Button("Cancel",role:.cancel) {}
            } message: { _ in Text(Translation.server) }
            .alert("\(Translation.spoken(missing?.languages.first ?? "")) isn’t on this \(phone) yet",
                   isPresented:Binding(get:{ missing != nil },set:{ if !$0 { missing = nil } }),presenting:missing) { asked in
                Button("Download \(Translation.spoken(asked.languages[0]))") { download(asked) }
                Button("Use our server") { agree(asked.use) }
                Button("Cancel",role:.cancel) {}
            } message: { _ in
                Text("Once it’s downloaded, messages are translated on this \(phone) and stay on it. Or use our server. " + Translation.server)
            }
    }

    private func begin(_ next: TranslateUse) {
        let engine = own.state.text("engine")
        if engine.isEmpty && !own.offers("device") {
            if own.offers("relay") { server = next } else { settings() }
            return
        }
        switch next {
        case .messages(let items):
            own.message(items,in:chat) { answer in
                let languages = answer["languages"] as? [String] ?? []
                if languages.isEmpty {
                    core.notice = items.count == 1 ? "There’s nothing to translate in this message." : "There’s nothing to translate in these messages."
                } else { Task { await check(next,languages) } }
            }
        case .chat(let later):
            let language = core.visibleChat(chat).object("translate").text("language")
            Task {
                if await check(next,language.isEmpty ? [] : [language]) { own.turn(chat,on:true,next:later) }
            }
        }
    }

    /// False: somebody was asked about a language first.
    @MainActor @discardableResult private func check(_ next: TranslateUse, _ languages: [String]) async -> Bool {
        guard #available(iOS 26, *), ["device",""].contains(own.state.text("engine")) else { return true }
        var absent = [String]()
        for language in languages where await DeviceTranslator.status(from:language,to:own.state.text("to")) == .download { absent.append(language) }
        guard !absent.isEmpty else { return true }
        let found = Missing(use:next,languages:absent)
        if own.offers("relay") { missing = found } else { download(found) }
        return false
    }

    private func download(_ asked: Missing) {
        after = asked
        pair = LanguagePair(from:asked.languages[0],to:own.state.text("to"))
    }

    @MainActor private func came(_ old: LanguagePair, _ waiting: Missing) async {
        guard #available(iOS 26, *) else { return }
        await LanguagesHere.remember(old)
        guard await DeviceTranslator.status(from:old.from,to:old.to) != .download else { return }
        own.set([:]) { if $0 { begin(waiting.use) } }
    }

    private func agree(_ next: TranslateUse) {
        let known = own.state["languages"] as? [String] ?? []
        own.set(["engine":"relay","agreed":true,"on":true,"all":false,"to":own.state.text("to").nonempty ?? Translation.own(known)]) {
            if $0 { begin(next) } else { core.notice = Translation.unchanged }
        }
    }
}
