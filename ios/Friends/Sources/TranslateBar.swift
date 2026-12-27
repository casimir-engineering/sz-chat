import SwiftUI

/// What somebody wants translated.
enum TranslateUse: Equatable {
    case messages([String])
    case chat(next: Bool)
    /// What the linked app left without a translation.
    case rest
    /// All chats of the linked app this one is from.
    case all
}

/// The slim bar at the top of a chat in another language.
struct TranslateBar: View {
    let id: String
    let translate: JSON
    let start: (TranslateUse) -> Void
    @ObservedObject private var own = Translation.shared
    @State private var others = false

    /// Not in a chat already in the reader’s language, also when all chats of its app are translated. Nor where the person said no: to translation, to this bar, or to downloading the language.
    static func shows(_ translate: JSON) -> Bool {
        let language = translate.text("language"), state = Translation.shared.state, shown = Translation.shown(translate)
        guard Friends.shared.translatesSingle, translate.flag("given") || !language.isEmpty, !translate.flag("hidden") else { return false }
        if state.text("engine").isEmpty { return shown || Translation.shared.asksFirst }
        guard state.flag("on") else { return false }
        return shown || state.text("engine") != "device" || !DeclinedLanguages.has(language)
    }

    var body: some View {
        let on = Translation.shown(translate), forbidden = Friends.shared.leftAlone(id)
        // Who didn’t want the language on this device isn’t offered it again here.
        let rest = own.leaves(translate) && !(own.state.text("engine") == "device" && DeclinedLanguages.has(translate.text("language")))
        let to = own.state.text("to").nonempty ?? "en"
        HStack(spacing:0) {
            if rest {
                // One below the other where the text is too large for both in a line.
                ViewThatFits(in:.horizontal) {
                    HStack(spacing:0) { first("Translate the rest") { start(.rest) }; original.padding(.horizontal,8) }
                    VStack(alignment:.leading,spacing:0) { first("Translate the rest") { start(.rest) }; original }
                }
            } else {
                first(on ? "Show original messages" : "Translate to \(Translation.name(to))") { if on { own.turn(id,on:false) } else { start(.chat(next:false)) } }
            }
            Menu {
                if !forbidden, own.takesApps, let app = Translation.app(of:id) {
                    let all = own.covers(app)
                    Button { if all { own.all(app,on:false) } else { start(.all) } } label: {
                        Label(all ? "Stop translating all \(app.name) chats" : "Translate all \(app.name) chats",systemImage:"bubble.left.and.bubble.right").shown()
                    }
                }
                if !on && !forbidden && !own.state.text("engine").isEmpty { Button { start(.chat(next:true)) } label: { Label("Translate from the next message on",systemImage:"arrow.forward").shown() } }
                if !forbidden { Button { others = true } label: { Label("Translate to another language",systemImage:"globe").shown() } }
                if let language = translate.text("language").nonempty {
                    Button { Translation.shared.never(language) } label: { Label("Don’t translate \(Translation.spoken(language))",systemImage:"nosign").shown() }
                }
                Button { Translation.shared.hideBar(id) } label: { Label("Hide this bar in this chat",systemImage:"eye.slash").shown() }
            } label: {
                Image(systemName:"ellipsis").shown().foregroundStyle(.secondary).padding(.horizontal,8).frame(minWidth:44,minHeight:44).contentShape(Rectangle())
            }.accessibilityLabel("Translation options")
        }
        .padding(.leading).background(.bar).overlay(alignment:.bottom) { Divider() }
        // Which apps are on can have changed since.
        .onAppear { own.load() }
        .onChange(of:forbidden) { _,now in if now { others = false } }
        .coveredSheet(isPresented:$others) {
            NavigationStack {
                LanguageList(name:"Translate to",known:own.state["languages"] as? [String] ?? [],chosen:[to]) { Translation.shared.change(["to":$0]) }
                    .toolbar { ToolbarItem(placement:.cancellationAction) { Button(words:"Cancel") { others = false } } }
            }
        }
    }

    private func first(_ words: String, action: @escaping () -> Void) -> some View {
        Button(action:action) {
            Label { Text(verbatim:words).shown().lineLimit(2) } icon: { Image(systemName:"character.bubble").shown() }
                .font(.subheadline).foregroundStyle(.tint).multilineTextAlignment(.leading).frame(maxWidth:.infinity,minHeight:44,alignment:.leading).contentShape(Rectangle())
        }.buttonStyle(.plain)
    }

    private var original: some View {
        Button { own.turn(id,on:false) } label: {
            Words("Show original").lineLimit(2).font(.subheadline).foregroundStyle(.tint).multilineTextAlignment(.leading).frame(minHeight:44).contentShape(Rectangle())
        }.buttonStyle(.plain).accessibilityLabel("Show original messages")
    }
}

extension View {
    /// Does what is put in `use`, after the questions that are still open: who translates, a language to download, and whether all chats of a linked app are meant.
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
    @State private var question: AppQuestion?

    private var phone: String { UIDevice.current.userInterfaceIdiom == .pad ? "iPad" : "iPhone" }

    func body(content: Content) -> some View {
        content
            .onChange(of:Friends.shared.leftAlone(chat)) { _,now in
                if now { missing = nil; server = nil; after = nil; pair = nil; question = nil }
            }
            .onChange(of:use) { _,next in
                guard let next else { return }
                use = nil
                begin(next)
            }
            .downloadsLanguages($pair) {}
            .coveredSheet(item:$question) { asked in AsksForApp(asked) { settle(asked.app,by:$0,every:$1) } }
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
        if Friends.shared.leftAlone(chat) {
            // Only what the linked app translated itself comes back.
            guard case .chat = next else { return }
            own.bringBack(chat) { if $0 != true { core.notice = Translation.unchanged } }
            return
        }
        if own.state.text("engine").isEmpty {
            switch next {
            // What the linked app translated itself comes back without anybody.
            case .chat where LinkedChat.isRef(chat):
                own.bringBack(chat) { back in
                    if back == false { choose(next) } else if back == nil { core.notice = Translation.unchanged }
                }
                return
            case .messages where own.offers("device"): break
            default: choose(next); return
            }
        }
        switch next {
        case .messages(let items):
            own.message(items,in:chat) { answer in
                let languages = answer["languages"] as? [String] ?? []
                if languages.isEmpty {
                    core.notice = items.count == 1 ? "There’s nothing to translate in this message." : "There’s nothing to translate in these messages."
                } else { Task { await check(next,languages) } }
            }
        case .chat, .rest, .all:
            let language = core.visibleChat(chat).object("translate").text("language")
            Task {
                guard await check(next,language.isEmpty ? [] : [language]) else { return }
                if next == .chat(next:true) { own.turn(chat,on:true,next:true) } else { ask(all:next == .all) }
            }
        }
    }

    /// Nobody was chosen to translate yet.
    private func choose(_ next: TranslateUse) {
        if own.offers("device") {
            own.set(["engine":"device","on":true,"all":false,"to":language]) { if $0 { begin(next) } else { core.notice = Translation.unchanged } }
        } else if !own.offers("relay") { settings() }
        else if case .messages = next { server = next }
        else if own.takesApps, let from = Translation.app(of:chat) { question = AppQuestion(from) }
        else { server = next }
    }

    private var language: String { own.state.text("to").nonempty ?? Translation.own(own.state["languages"] as? [String] ?? []) }

    /// Once for each linked app and whoever translates, all its chats or only this one. Afterwards a tap is enough.
    private func ask(all: Bool) {
        own.load(failure:{ core.notice = Translation.unchanged }) {
            guard own.takesApps, let from = Translation.app(of:chat), !own.covers(from), all || !own.wasAsked(from) else { own.turn(chat,on:true); return }
            if all && own.wasTold { own.all(from,on:true,for:chat) } else { question = AppQuestion(from) }
        }
    }

    private func settle(_ app: LinkedApp, by way: String, every: Bool) {
        func go() {
            let done = { (worked: Bool) in if worked { own.remember(app) } }
            if every { own.all(app,on:true,for:chat,done:done) } else { own.turn(chat,on:true,done:done) }
        }
        let before = own.state.text("engine")
        guard way != before else { go(); return }
        var fields: JSON = ["engine":way,"agreed":true,"on":true,"to":language]
        // Who had somebody else before keeps the chats that are on.
        if before.isEmpty { fields["all"] = false }
        own.set(fields) { if $0 { go() } else { core.notice = Translation.unchanged } }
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
        own.set(["engine":"relay","agreed":true,"on":true,"all":false,"to":language]) {
            if $0 { begin(next) } else { core.notice = Translation.unchanged }
        }
    }
}
