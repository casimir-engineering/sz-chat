import Security
import SwiftUI

/// Messages in the reader's language. The library decides what to translate and keeps the results; the app says what is
/// on screen, has the work done by the device or with the person's own key, and draws what comes back.
final class Translation: ObservableObject {
    static let shared = Translation()
    /// What the library knows of the settings; empty until it said so.
    @Published private(set) var state: JSON = [:]
    /// The OpenRouter key. It leaves this device only in requests to OpenRouter.
    @Published private(set) var key = ""
    /// There may be a key, but the Keychain doesn’t give it now.
    @Published private(set) var keyClosed = false
    static let closed = "Your saved key can’t be opened right now."
    /// Another number when messages that could not be translated may work now.
    @Published private(set) var revision = 0
    private var device: AnyObject?
    private var core: Friends { .shared }
    /// Seconds until it is asked for again when that failed.
    private var pause = 2.0
    private var asksAgain = false

    static var onDevice: Bool { if #available(iOS 26, *) { return true } else { return false } }
    static var capabilities: [String] { ["translate.v1", "translate.v2", "translate.relay"] + (onDevice ? ["translate.device"] : []) }

    func reset() {
        state = [:]
        key = ""
        pause = 2
    }

    func load(failure: @escaping () -> Void = {}, done: @escaping () -> Void = {}) {
        readKey()
        core.call("translate_state",[:],showResultMessage:false,failure:{ _ in self.askAgain(); failure() }) {
            self.state = $0
            self.pause = 2
            self.begin()
            done()
        }
    }

    /// Without the state no chat shows its bar or button, so one failed try mustn’t last until the next connection.
    private func askAgain() {
        guard !asksAgain, core.ready, state.isEmpty else { return }
        asksAgain = true
        DispatchQueue.main.asyncAfter(deadline:.now() + pause) {
            self.asksAgain = false
            guard self.core.ready, self.core.supportsTranslation, self.state.isEmpty else { return }
            self.load()
        }
        pause = min(pause * 2,60)
    }

    /// What this device does by itself needs no question, and translates nothing before somebody taps.
    private func begin() {
        guard core.translatesSingle else { return }
        var fields: JSON = [:]
        // Said once: it asks who translates before anybody does. Until then a linked app's own translations stay away.
        if state["first"] as? Bool == false { fields["first"] = true }
        // Said once as well: until the person turns it off, only messages with Chinese characters are translated.
        if state["chinese"] is NSNull { fields["chinese"] = true }
        let chosen = state.text("engine").nonempty != nil
        if state.text("to").isEmpty && (!fields.isEmpty || !chosen) { fields["to"] = Self.own(state["languages"] as? [String] ?? []) }
        if !chosen && offers("device") { set(fields.merging(["engine":"device","on":true,"all":false]) { a,_ in a }) }
        else if fields["first"] != nil || fields["chinese"] != nil { core.call("translate_set",fields,showResultMessage:false,failure:{ _ in }) { self.state = $0 } }
    }

    /// Whether the library can leave messages without Chinese characters as they are, and translate what is being written.
    var writes: Bool { core.translatesSingle && state["chinese"] != nil }

    func offers(_ engine: String) -> Bool { (state["engines"] as? [String] ?? []).contains(engine) }

    func set(_ fields: JSON, done: @escaping (Bool) -> Void = { _ in }) {
        // Where it couldn't be said at the start, because whoever was chosen isn't there.
        let first: JSON = state["chinese"] is NSNull ? ["chinese":true] : [:]
        core.call("translate_set",fields.merging(first) { a,_ in a },showResultMessage:false,failure:{ _ in done(false) }) {
            self.state = $0
            self.revision += 1
            done(true)
        }
    }

    static let unchanged = "Couldn’t change this. Try again."
    static let server = "The messages you translate and the chats you turn on, including what others wrote to you, go to our server, encrypted on the way. It translates them for free and doesn’t keep them."

    /// Says so where it doesn’t work.
    func change(_ fields: JSON) { set(fields) { if !$0 { self.core.notice = Self.unchanged } } }
    func never(_ language: String) { change(["never":(state["never"] as? [String] ?? []).filter { $0 != language } + [language]]) }

    func turn(_ chat: String, on: Bool, next: Bool = false, done: @escaping (Bool) -> Void = { _ in }) {
        chatSet(chat,["on":on].merging(next ? ["from":"next"] : [:]) { a,_ in a },done:done)
    }
    func hideBar(_ chat: String) { chatSet(chat,["hide":true]) }
    private func chatSet(_ chat: String, _ fields: JSON, done: @escaping (Bool) -> Void = { _ in }) {
        core.call("translate_chat",fields.merging(["conversation_id":GroupChat.rawID(chat) ?? chat]) { a,_ in a },showResultMessage:false,
                  failure:{ _ in self.core.notice = Self.unchanged; done(false) }) { _ in done(true) }
    }

    // MARK: Work

    /// These very messages, because somebody asked.
    func message(_ items: [String], in chat: String, answered: @escaping (JSON) -> Void) {
        core.call("translate_message",["conversation_id":GroupChat.rawID(chat) ?? chat,"item_ids":items],showResultMessage:false,
                  failure:{ _ in self.core.notice = "Couldn’t translate this. Try again." }) { answer in
            answered(answer)
            self.work(answer)
        }
    }

    enum Written {
        case done(JSON)
        /// With the languages that are missing on this device.
        case refused(String, LanguagePair?)
    }

    /// What somebody is writing in a chat, because they tapped. [to]: in this language, there from now on.
    func write(_ text: String, in chat: String, to: String?, agreed: Bool, answered: @escaping (Written) -> Void) {
        var fields: JSON = ["conversation_id":GroupChat.rawID(chat) ?? chat,"text":text]
        if let to { fields["to"] = to }
        if agreed { fields["agreed"] = true }
        core.call("translate_draft",fields,showResultMessage:false,failure:{ answered(.refused($0.text("code"),nil)) }) { reply in
            let job = reply.object("job")
            guard !job.isEmpty else { answered(.done(reply)); return }
            Task { @MainActor in
                let result = await self.answer(job)
                guard self.core.ready else { return }
                let from = result.text("from"), to = job.text("to")
                let pair = from.isEmpty || to.isEmpty ? nil : LanguagePair(from:from,to:to)
                self.core.call("translate_result",result,showResultMessage:false,failure:{ answered(.refused($0.text("code"),pair)) }) { answered(.done($0)) }
            }
        }
    }

    /// Somebody writes what they may want translated: the library gets ready, so that they wait less.
    func near(_ chat: String) {
        guard core.ready, core.offered.contains("translate.near") else { return }
        core.call("translate_draft_near",["conversation_id":GroupChat.rawID(chat) ?? chat],showResultMessage:false,failure:{ _ in }) { _ in }
    }

    func visible(_ items: [String], in chat: String) { ask("translate_visible",["item_ids":items],chat) }
    func retry(_ item: String, in chat: String) { ask("translate_retry",["item_id":item],chat) }

    /// The person was asked about languages to download. Everything that waited for them is tried again.
    func downloaded(retrying item: String, in chat: String) {
        set([:]) { if $0 { self.retry(item,in:chat) } }
    }

    private func ask(_ call: String, _ fields: JSON, _ chat: String) {
        guard core.ready else { return }
        let fields = fields.merging(["conversation_id":GroupChat.rawID(chat) ?? chat]) { a,_ in a }
        core.call(call,fields,showResultMessage:false,failure:{ _ in },done:work)
    }

    private func work(_ reply: JSON) {
        let job = reply.object("job")
        guard !job.isEmpty else { return }
        Task { @MainActor in
            // The same work once more, after the connection failed.
            if let wait = job["after"] as? Int, wait > 0 { try? await Task.sleep(for:.seconds(min(wait,60))) }
            let result = await answer(job)
            guard core.ready else { return }
            core.call("translate_result",result,showResultMessage:false,failure:{ _ in },done:work)
        }
    }

    @MainActor private func answer(_ job: JSON) async -> JSON {
        var result: JSON = ["job":job["job"] ?? 0]
        switch job.text("engine") {
        case "device":
            guard #available(iOS 26, *) else { break }
            let translator = device as? DeviceTranslator ?? DeviceTranslator()
            device = translator
            return await translator.answer(job)
        case "openrouter":
            if key.isEmpty { readKey() }
            guard !key.isEmpty else { result["error"] = keyClosed ? "offline" : "key"; return result }
            do { result["content"] = try await AssistantNetwork.send(body:job.object("body"),key:key) }
            catch let problem as AssistantNetwork.Failure {
                switch problem {
                case .invalidKey: result["error"] = "key"
                case .credit: result["error"] = "credit"
                case .busy(let wait):
                    result["error"] = "busy"
                    result["retry_after"] = wait
                case .offline: result["error"] = "offline"
                case .refused, .malformed, .tooLarge, .forbidden, .invalidReply: result["error"] = "failed"
                }
            } catch { result["error"] = "offline" }
            return result
        default: break
        }
        result["error"] = "failed"
        return result
    }

    // MARK: Key

    static func valid(_ key: String) -> Bool { (1...512).contains(key.utf8.count) && key.utf8.allSatisfy { (33...126).contains($0) } }

    private var query: [String:Any] {
        [kSecClass as String:kSecClassGenericPassword,
         kSecAttrService as String:"app.shenzhen.messenger.translation",
         kSecAttrAccount as String:core.folderAccount,
         kSecAttrSynchronizable as String:false]
    }

    func readKey() {
        guard !core.folderAccount.isEmpty else { return }
        var found: CFTypeRef?
        let status = SecItemCopyMatching(query.merging([kSecReturnData as String:true]) { a,_ in a } as CFDictionary,&found)
        let closed = status != errSecSuccess && status != errSecItemNotFound
        if keyClosed != closed { keyClosed = closed }
        // One that was read before still works.
        guard !closed else { return }
        let next = (found as? Data).map { String(decoding:$0,as:UTF8.self) } ?? ""
        if key != next { key = next }
    }

    /// An empty one forgets it.
    func keep(_ next: String) -> Bool {
        guard !core.folderAccount.isEmpty else { return false }
        var status = SecItemDelete(query as CFDictionary)
        guard status == errSecSuccess || status == errSecItemNotFound else { return false }
        if !next.isEmpty {
            let own: [String:Any] = [kSecValueData as String:Data(next.utf8),
                                     kSecAttrAccessible as String:kSecAttrAccessibleWhenUnlockedThisDeviceOnly]
            status = SecItemAdd(query.merging(own) { a,_ in a } as CFDictionary,nil)
        }
        readKey()
        set([:])
        return key == next
    }

    // MARK: Words

    /// The translation of a message, without the quote above it.
    static func words(_ item: JSON) -> String? { parts(item)?.words.nonempty }

    /// The translation of the quote that came with a message.
    static func quote(_ item: JSON) -> String? { parts(item)?.quote.nonempty }

    private static func parts(_ item: JSON) -> (quote: String, words: String)? {
        let ready = item.object("translation")
        guard ready.text("state") == "ready" else { return nil }
        let text = ready.text("text")
        let own = item.text("kind") == "transfer" ? Draft.caption(item.text("caption")) : Draft.parse(item.text("text"))
        // What was hidden stays hidden, also where the translation lost the signs around it.
        let whole = MessageWords.keep(text,like:own.body,quote:own.quote)
        guard !own.quote.isEmpty else { return ("",whole) }
        // Whoever translates may lose the space after the sign, and the quote can get longer.
        let lines = text.components(separatedBy:"\n")
        let quoted = lines.prefix { $0.hasPrefix(">") || $0.hasPrefix("＞") }
        let words = lines.dropFirst(quoted.count).joined(separator:"\n").trimmingCharacters(in:.whitespacesAndNewlines)
        guard !quoted.isEmpty, !words.isEmpty || own.body.isEmpty else { return ("",whole) }
        return (MessageWords.keep(quoted.map { $0.dropFirst().trimmingCharacters(in:.whitespaces) }.joined(separator:"\n"),like:own.quote,cut:true),
                MessageWords.keep(words,like:own.body))
    }

    /// Another number when a message starts to say that its translation takes long, which makes it higher.
    @Published private(set) var slow = 0
    func isSlow() { slow += 1 }

    /// Long messages are translated only when the person asks.
    static func onRequest(_ item: JSON) -> Bool {
        guard item.text("direction") == "in", item.object("translation").isEmpty, item.object("card").isEmpty else { return false }
        return (4001...8000).contains(item.text(item.text("kind") == "transfer" ? "caption" : "text").unicodeScalars.count)
    }

    /// Whether there is something in a message that the menu can offer to translate.
    static func can(_ item: JSON) -> Bool {
        guard !item.text("item_id").isEmpty, item.object("partial").isEmpty, ComingPicture.kind(item) == nil || !MessageContent(item).body.isEmpty, !["ready","waiting"].contains(item.object("translation").text("state")) else { return false }
        let words: String
        switch item.text("kind") {
        case "message": words = item.object("card").isEmpty && item.object("sticker").isEmpty ? item.text("text") : ""
        case "transfer": words = Draft.caption(item.text("caption")).body.nonempty ?? VoiceText.words(item) ?? ""
        default: words = ""
        }
        return words.unicodeScalars.count <= 8000 && words.contains(where:\.isLetter)
    }

    /// The language this device doesn’t have for a message.
    static func missing(_ item: JSON) -> String? {
        let translation = item.object("translation")
        return translation.text("state") == "failed" && translation.text("reason") == "language" ? translation.text("from").nonempty : nil
    }

    static func name(_ language: String) -> String {
        switch language {
        case "zh-Hans": return "Chinese (Simplified)"
        case "zh-Hant": return "Chinese (Traditional)"
        default: return spoken(language)
        }
    }

    static func spoken(_ language: String) -> String {
        Locale(identifier:"en").localizedString(forLanguageCode:String(language.prefix { $0 != "-" })) ?? language
    }

    /// The first language of this iPhone that can be translated into.
    static func own(_ known: [String]) -> String {
        for each in Locale.preferredLanguages {
            let language = Locale.Language(identifier:each)
            guard let code = language.languageCode?.identifier else { continue }
            let full = code == "zh" ? (language.script?.identifier == "Hant" ? "zh-Hant" : "zh-Hans") : code
            if known.contains(full) { return full }
        }
        return "en"
    }
}

/// Which messages are on screen, and where. The library hears of it once the list has come to rest.
final class SeenMessages {
    struct Reading: Equatable {
        let chat: String
        let engine: String
        let revision: Int
        let words: [String:String]

        /// Nil while nothing is to be translated.
        init?(_ data: JSON, id: String, active: Bool, revision: Int) {
            let translate = data.object("translate")
            guard active, translate.flag("on") else { return nil }
            chat = id
            engine = translate.text("engine")
            self.revision = revision
            words = Dictionary(data.rows("items").map { ($0.text("item_id"),$0.text("text") + $0.text("caption") + (VoiceText.words($0) ?? "")) }) { a,_ in a }
        }
    }

    var reading: Reading? {
        didSet {
            guard reading != oldValue else { return }
            if reading == nil, let told {
                self.told = nil
                Translation.shared.visible([],in:told.chat)
            }
            wait()
        }
    }
    private struct Told: Equatable {
        let chat: String
        let engine: String
        let revision: Int
        let shown: [String:String]
    }
    private var told: Told?
    private var frames = [String:CGRect]()
    private var moved = Date.distantPast
    private var waiting = false

    func place(_ item: String, _ frame: CGRect?) {
        frames[item] = frame
        moved = Date()
        wait()
    }

    private func wait() {
        guard !waiting, reading != nil else { return }
        waiting = true
        DispatchQueue.main.asyncAfter(deadline:.now() + .milliseconds(200)) { [weak self] in
            guard let self else { return }
            waiting = false
            if Date().timeIntervalSince(moved) < 0.18 { wait() } else { tell() }
        }
    }

    private func tell() {
        guard let reading else { return }
        let lowest = frames.filter { reading.words[$0.key] != nil }.sorted { $0.value.maxY > $1.value.maxY }.prefix(40).map(\.key)
        guard !lowest.isEmpty else { return }
        let next = Told(chat:reading.chat,engine:reading.engine,revision:reading.revision,
                        shown:Dictionary(uniqueKeysWithValues:lowest.map { ($0,reading.words[$0] ?? "") }))
        guard next != told else { return }
        told = next
        Translation.shared.visible(lowest,in:reading.chat)
    }

    /// The lowest message that is wholly on screen, before others change their height. Nil while the list is moving.
    func hold(in height: CGFloat) -> (item: String, bottom: CGFloat)? {
        guard Date().timeIntervalSince(moved) > 0.15 else { return nil }
        return frames.filter { $0.value.maxY <= height }.max { $0.value.maxY < $1.value.maxY }.map { ($0.key,$0.value.maxY) }
    }

    /// Puts its lower edge back where it was.
    func keep(_ held: (item: String, bottom: CGFloat), in height: CGFloat, scroll: (String,UnitPoint) -> Void) {
        guard let now = frames[held.item], abs(now.maxY - held.bottom) > 1, abs(height - now.height) > 1 else { return }
        scroll(held.item,UnitPoint(x:0.5,y:(held.bottom - now.height) / (height - now.height)))
    }
}

/// The small line under a translated message, or one that couldn't be.
struct TranslationLine: View {
    enum Tap { case switched, retry, settings, download(String) }
    let translation: JSON
    let original: Bool
    /// Only what went wrong or takes long.
    let quiet: Bool
    let tap: (Tap) -> Void
    @ObservedObject private var own = Translation.shared

    init(translation: JSON, original: Bool, quiet: Bool = false, tap: @escaping (Tap) -> Void) {
        self.translation = translation
        self.original = original
        self.quiet = quiet
        self.tap = tap
    }

    private var line: (text: String, action: String, tap: Tap?)? {
        let language = Translation.spoken(translation.text("from"))
        switch translation.text("state") {
        case "ready" where quiet: return nil
        case "ready":
            let from = "Translated automatically from \(language)"
            if translation.flag("uncertain") { return (from,"",nil) }
            return original ? ("","Show translation",.switched) : (from,"Show original",.switched)
        case "failed":
            switch translation.text("reason") {
            case "language" where DeclinedLanguages.has(translation.text("from")): return nil
            case "language": return ("Not translated","Download \(language)",.download(translation.text("from")))
            case "key": return (own.key.isEmpty ? "Add your OpenRouter key to translate" : "OpenRouter doesn’t accept your key","Settings",.settings)
            case "credit": return ("Your OpenRouter credit is used up","",nil)
            case "day": return ("That’s all for today. Free translation works again tomorrow.","",nil)
            case "long": return ("This message is too long to translate.","",nil)
            case "busy": return ("Too many translations right now. Try again in a minute.","",nil)
            default: return ("Couldn’t translate","Try again",.retry)
            }
        case "waiting" where translation.flag("asked"): return ("Translating…","",nil)
        default: return nil
        }
    }

    var body: some View {
        if let line {
            let action = Text(verbatim:line.action).foregroundColor(.accentColor)
            let text = line.action.isEmpty ? Text(verbatim:line.text) : line.text.isEmpty ? action
                : Text(verbatim:line.text + " · ") + action
            let small = text.font(.caption).foregroundStyle(.secondary).multilineTextAlignment(.leading)
            if let tapped = line.tap {
                Button { tap(tapped) } label: { small.padding(.vertical,3).contentShape(Rectangle()) }.buttonStyle(.plain).keepsTaps()
            } else { small.padding(.vertical,3) }
        }
    }
}

/// In what a chat's title opens, while translation is on.
struct TranslateChat: View {
    let id: String
    @EnvironmentObject private var core: Friends
    @ObservedObject private var own = Translation.shared
    @State private var wanted: Bool?
    @State private var failed = false
    @State private var use: TranslateUse?

    var body: some View {
        let translate = core.visibleChat(id).object("translate")
        let nobody = core.translatesSingle && own.state.text("engine").isEmpty, forbidden = Friends.shared.leftAlone(id)
        if !translate.isEmpty && (!core.translatesSingle || forbidden || (nobody ? translate.flag("given") || own.asksFirst && (own.offers("relay") || LinkedChat.isRef(id) && !translate.text("language").isEmpty) : own.state.flag("on"))) {
            let on = Translation.shown(translate), rest = own.leaves(translate)
            Section {
                if rest { Button(words:"Translate the rest") { use = .rest } }
                Toggle(words:"Translate this chat",isOn:Binding(get:{ wanted ?? on },set:{ next in
                    if next && nobody { use = .chat(next:false) } else { change(next) }
                })).disabled(wanted != nil)
                    .translates($use,in:id) { core.notice = "Choose who translates in Settings → Translation." }
                    .onChange(of:on) { _,_ in wanted = nil }
            } footer: {
                VStack(alignment:.leading,spacing:6) {
                    // Nothing goes anywhere where only the linked app's own translations are shown.
                    switch forbidden || on && !rest && !translate.flag("on") ? "" : translate.text("engine") {
                    case "openrouter":
                        if rest { Words("If you translate the rest, messages others write here go to OpenRouter and the company behind the model.") }
                        else if on { Words("Messages others write here go to OpenRouter and the company behind the model.") }
                        else { Words("Messages others write here will go to OpenRouter and the company behind the model.") }
                    case "relay":
                        if rest { Words("If you translate the rest, messages others write here are sent to our server, which translates them and doesn’t keep them.") }
                        else if on { Words("Messages others write here are sent to our server, which translates them and doesn’t keep them.") }
                        else { Words("Messages others write here will be sent to our server, which translates them and doesn’t keep them.") }
                    default: EmptyView()
                    }
                    if failed { Words("Couldn’t change this. Try again.").foregroundStyle(.red) }
                }
            }
        }
    }

    private func change(_ on: Bool) {
        wanted = on
        failed = false
        core.call("translate_chat",["conversation_id":GroupChat.rawID(id) ?? id,"on":on],showResultMessage:false,failure:{ _ in
            wanted = nil
            failed = true
        }) { _ in Translation.shared.load() }
    }
}

struct TranslationSettings: View {
    /// What is asked before messages leave the device.
    private struct Question {
        let engine: String
        var model = ""
        var turnsOn = false
        var all = false
    }
    @EnvironmentObject private var core: Friends
    @ObservedObject private var own = Translation.shared
    @State private var failed = false
    @State private var busy = false
    @State private var problem: String?
    @State private var question: Question?
    @State private var chosenModel = ""
    @AppStorage(WriteTranslated.shows) private var writing = true

    private var state: JSON { own.state }
    private var on: Bool { state.flag("on") }
    private var engine: String { state.text("engine") }
    private var engines: [String] { ["device","relay","openrouter"].filter(own.offers) }
    private var known: [String] { state["languages"] as? [String] ?? [] }
    private var never: [String] { state["never"] as? [String] ?? [] }
    private var to: String { state.text("to").nonempty ?? Translation.own(known) }

    var body: some View {
        Form {
            if state.isEmpty {
                if failed {
                    Section {
                        Words("Couldn’t load these settings.")
                        Button(words:"Try again") { load() }
                    }
                } else { ProgressView().frame(maxWidth:.infinity) }
            } else {
                Section {
                    if core.translatesSingle { Toggle(words:"Translate chats",isOn:Binding(get:{ on || question?.turnsOn == true },set:turn)).findable("Translate chats") }
                    else { Toggle(words:"Translate messages",isOn:Binding(get:{ on || question?.turnsOn == true },set:turn)).findable("Translate messages") }
                } footer: {
                    if core.translatesSingle { Words("A chat in another language gets a bar at the top to translate it. You can always see the original.") }
                    else { Words("Messages in other languages appear in yours. You can always see the original.") }
                }
                if on && core.translatesSingle {
                    Section {
                        Toggle(words:"Translate all chats",isOn:Binding(get:{ state.flag("all") || question?.all == true },set:{ all in
                            if all && engine != "device" { question = Question(engine:engine,model:state.text("model"),all:true) } else { set(["all":all]) }
                        })).findable("Translate all chats")
                    } footer: { Words("Without a tap in each chat. You can turn a chat off in its info.") }
                }
                if on { choices }
                if #available(iOS 26, *) {
                    Section { NavigationLink(words:"Languages on this device") { LanguagesHere() }.findable("Languages on this device") } footer: {
                        Words("A language is only downloaded when you choose it.")
                    }
                }
            }
        }
        .disabled(busy)
        .leadsToRow()
        .screen("Translation").navigationBarTitleDisplayMode(.inline)
        .onAppear {
            load()
            // On the way back from the list of models.
            if !chosenModel.isEmpty, chosenModel != state.text("model") { question = Question(engine:"openrouter",model:chosenModel) }
            chosenModel = ""
        }
        .alert(question?.all == true ? "Translate all chats?" : question?.engine == "relay" ? "Send messages to our server?" : "Send messages to OpenRouter?",
               isPresented:Binding(get:{ question != nil },set:{ if !$0 { question = nil } }),presenting:question) { asked in
            Button(asked.all ? "Translate all" : asked.engine == "relay" ? "Use our server" : "Use OpenRouter") { agree(asked) }
            Button("Cancel",role:.cancel) {}
        } message: { asked in
            if asked.all && asked.engine == "relay" {
                Text("What others write to you in all your chats will be sent to our server, which translates it and doesn’t keep it. You can turn a chat off in its info.")
            } else if asked.all {
                Text("OpenRouter and the company behind \(modelName(asked.model)) receive what others write to you in all your chats. Your key pays for it. You can turn a chat off in its info.")
            } else if asked.engine == "relay" {
                Text(Translation.server)
            } else {
                Text("In the chats you turn on, OpenRouter and the company behind \(modelName(asked.model)) receive the messages it translates, including what others wrote to you. We ask them not to keep any.")
            }
        }
        .alert("Translation",isPresented:Binding(get:{ problem != nil },set:{ if !$0 { problem = nil } })) {
            Button("OK") { problem = nil }
        } message: { Text(problem ?? "") }
    }

    @ViewBuilder private var choices: some View {
        Section {
            NavigationLink {
                LanguageList(name:"My language",known:known,chosen:[to]) { set(["to":$0]) }
            } label: { LabeledContent { Text(verbatim:Translation.name(to)) } label: { Words("My language") } }.findable("My language")
            NavigationLink {
                LanguageList(name:"Never translate",known:known.filter { $0 != to },chosen:Set(never),many:true) { language in
                    set(["never":known.filter { ($0 == language) != never.contains($0) }])
                }
            } label: {
                VStack(alignment:.leading,spacing:3) {
                    Words("Never translate")
                    if never.isEmpty { Words("Languages you read yourself.").font(.footnote).foregroundStyle(.secondary) }
                    else {
                        Text(verbatim:never.map(Translation.name).formatted(.list(type:.and).locale(Locale(identifier:"en"))))
                            .font(.footnote).foregroundStyle(.secondary)
                    }
                }
            }.findable("Never translate")
        }
        if own.writes {
            // Whoever reads Chinese gets the others translated.
            if !to.hasPrefix("zh") {
                Section {
                    Toggle(words:"Only translate messages with Chinese characters",isOn:Binding(get:{ state.flag("chinese") },set:{ set(["chinese":$0]) }))
                        .findable("Only translate messages with Chinese characters")
                } footer: { Words("Messages in other languages stay as they are. You can still translate one from its menu.") }
            }
            Section { Toggle(words:"Translate button when writing",isOn:$writing).findable("Translate button when writing") } footer: {
                Words("Left of the paperclip. It puts your message into the other person’s language. You see it before you send it.")
            }
        }
        Section {
            ForEach(engines,id:\.self) { each in
                Button { if each != engine { choose(each) } } label: {
                    HStack {
                        VStack(alignment:.leading,spacing:3) {
                            title(each).foregroundStyle(.primary)
                            note(each).font(.footnote).foregroundStyle(.secondary)
                        }
                        Spacer()
                        if each == engine { Image(systemName:"checkmark").shown().foregroundStyle(.tint) }
                    }.contentShape(Rectangle())
                }.buttonStyle(.plain).accessibilityAddTraits(each == engine ? .isSelected : []).findable("Translated by",first:each == engines.first)
            }
        } header: { Words("Translated by") } footer: {
            if !core.translatesSingle && engine != "device" && (state["chats"] as? Int ?? 0) == 0 {
                Words("To translate a chat, tap its name at the top and turn on “Translate this chat”.")
            }
        }
        if engine == "openrouter" {
            Section {
                NavigationLink {
                    ModelPicker(model:Binding(get:{ chosenModel.nonempty ?? state.text("model") },set:{ chosenModel = $0 }))
                } label: {
                    LabeledContent { Text(verbatim:modelName(state.text("model"))) } label: { Words("Model") }
                }.findable("Model")
            } header: { Words("OpenRouter") }
            RouterKey()
        }
    }

    @ViewBuilder private func title(_ engine: String) -> some View {
        switch engine {
        case "device": if UIDevice.current.userInterfaceIdiom == .pad { Words("This iPad") } else { Words("This iPhone") }
        case "relay": Words("SZ Chat")
        default: Words("OpenRouter")
        }
    }

    @ViewBuilder private func note(_ engine: String) -> some View {
        switch engine {
        case "device": Words("Messages stay on your device.")
        case "relay": Words("Free. Messages are sent to our server, which translates them and doesn’t keep them.")
        default: Words("You choose the model and pay with your own key. Messages go to OpenRouter and the company behind the model.")
        }
    }

    private func modelName(_ model: String) -> String { RouterModels.shared.models?.first { $0.id == model }?.name ?? model }

    private func load() {
        failed = false
        own.load { failed = true }
    }

    private func set(_ fields: JSON) {
        busy = true
        own.set(fields) { saved in
            busy = false
            if !saved { problem = "Couldn’t save this. Try again." }
        }
    }

    private func turn(_ next: Bool) {
        guard next else { set(["on":false]); return }
        if engines.contains(engine) { set(["on":true,"to":to]) }
        else if let first = engines.first { choose(first,turnsOn:true) }
    }

    private func choose(_ next: String, turnsOn: Bool = false) {
        guard next == "device" else {
            question = Question(engine:next,model:next == "openrouter" ? state.text("model").nonempty ?? AssistantSession.defaultModel : "",
                                turnsOn:turnsOn)
            return
        }
        var fields: JSON = ["engine":next]
        if turnsOn { fields["on"] = true; fields["to"] = to }
        set(fields)
    }

    private func agree(_ asked: Question) {
        if asked.all { set(["all":true,"agreed":true]); return }
        var fields: JSON = ["engine":asked.engine,"agreed":true]
        if !asked.model.isEmpty { fields["model"] = asked.model }
        if asked.turnsOn { fields["on"] = true; fields["to"] = to }
        set(fields)
    }
}

/// The one OpenRouter key, for everything that needs it.
struct RouterKey: View {
    @ObservedObject private var own = Translation.shared
    @State private var typed = ""
    @State private var problem: String?
    @State private var forgetting = false

    var body: some View {
        Section {
            if own.key.isEmpty && own.keyClosed {
                Text(Translation.closed).findable("OpenRouter key")
                Button(words:"Try again") { own.readKey() }
            } else if own.key.isEmpty {
                SecureField(ScreenCover.own("OpenRouter key"),text:$typed).textContentType(.oneTimeCode).textInputAutocapitalization(.never).autocorrectionDisabled()
                    .submitLabel(.done).onSubmit(save).findable("OpenRouter key")
                    .onDisappear { if Translation.valid(typed.trimmingCharacters(in:.whitespacesAndNewlines)) { save() } }
                if !typed.isEmpty { Button(words:"Save key",action:save) }
            } else {
                LabeledContent { Words("Saved") } label: { Words("OpenRouter key") }.findable("OpenRouter key")
                Button(words:"Forget key",role:.destructive) { forgetting = true }
                    .alert("Forget your OpenRouter key?",isPresented:$forgetting) {
                        Button("Forget key",role:.destructive) { problem = own.keep("") ? nil : "Couldn’t forget the key. Try again." }
                        Button("Cancel",role:.cancel) {}
                    } message: { Text("The assistant, translations with OpenRouter and generated pictures stop working on this device until you enter a key again.") }
            }
            if let problem { Text(problem).foregroundStyle(.red) }
        } footer: {
            if own.key.isEmpty && own.keyClosed { EmptyView() }
            else if own.key.isEmpty {
                Words("Create a key at openrouter.ai/keys. It’s saved only on this device. The assistant, translations and pictures you find or generate use its credit.")
            } else { Words("Your key is saved only on this device. The assistant, translations and pictures you find or generate use its credit.") }
        }
        .onAppear { if own.key.isEmpty { own.readKey() } }
    }

    private func save() {
        let key = typed.trimmingCharacters(in:.whitespacesAndNewlines)
        guard Translation.valid(key) else { problem = "That isn’t an OpenRouter key. Copy it again from openrouter.ai/keys."; return }
        if own.keep(key) { typed = ""; problem = nil } else { problem = "Couldn’t save the key. Try again." }
    }
}

struct LanguageList: View {
    let name: StaticString
    let known: [String]
    var chosen: Set<String>
    var many = false
    let choose: (String) -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var query = ""

    var body: some View {
        List {
            PickSearch(query:$query,count:known.count)
            let shown = known.filter { PickMatch.matches(query,Translation.name($0)) }
            if shown.isEmpty { NothingFound() }
            ForEach(shown,id:\.self) { language in
                Button {
                    choose(language)
                    if !many { dismiss() }
                } label: {
                    HStack {
                        Text(verbatim:Translation.name(language)).shown().foregroundStyle(.primary)
                        Spacer()
                        if chosen.contains(language) { Image(systemName:"checkmark").foregroundStyle(.tint) }
                    }.contentShape(Rectangle())
                }.buttonStyle(.plain).accessibilityAddTraits(chosen.contains(language) ? .isSelected : [])
            }
        }
        .screen(name).navigationBarTitleDisplayMode(.inline)
    }
}
