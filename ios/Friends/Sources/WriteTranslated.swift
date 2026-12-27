import SwiftUI

/// What the person wrote before it was translated in the field: the way back to it.
struct OwnText: Codable, Equatable {
    let text: String
    var mentions: [Mentioned]?
    let to: String
    var uncertain = false
}

/// Puts the text in the field into another language. It never sends anything, and never replaces what was typed meanwhile.
final class WriteTranslated: ObservableObject {
    static let shows = "translatesWriting"

    enum Question { case words, server }
    @Published private(set) var busy = false
    /// Choosing the language to write in.
    @Published var choosing = false
    /// Open before anything goes out.
    @Published var question: Question?
    /// To be downloaded first. The system asks the person.
    @Published var missing: LanguagePair?
    /// Whether the button is there, while the text is about to change with it.
    @Published private(set) var button: Bool?
    /// Chosen on the list, which is still closing.
    var picked: String?

    private let chat: String
    private var round: UUID?
    private var asked = ""
    private var ready = -Double.infinity
    /// The language of the last tap, for when a question comes before it.
    private var to: String?
    private var core: Friends { .shared }
    private var own: Translation { .shared }

    init(_ chat: String) { self.chat = chat }

    /// The linked app wants no translation in its chats.
    var forbidden: Bool { core.leftAlone(chat) }
    func close() {
        stop()
        choosing = false
        picked = nil
        question = nil
        missing = nil
    }

    func start(to: String? = nil, agreed: Bool = false) {
        guard core.ready, !forbidden, let before = core.local.drafts[chat] else { return }
        // Another language is made from the person's own words, not from a translation.
        let said = before.own?.text ?? before.body
        guard !said.trimmingCharacters(in:.whitespacesAndNewlines).isEmpty else { return }
        let round = UUID()
        self.round = round
        self.to = to
        asked = before.body
        busy = true
        own.write(said,in:chat,to:to,agreed:agreed) { [weak self] outcome in
            guard let self, self.round == round else { return }
            stop()
            switch outcome {
            case .done(let answer): put(answer,for:said)
            case .refused(let code, let pair): refused(code,pair)
            }
        }
    }

    /// While the button is there, every now and then.
    func near() {
        let now = ProcessInfo.processInfo.systemUptime
        guard now - ready >= 15 else { return }
        ready = now
        own.near(chat)
    }

    /// Whoever types on keeps what they typed.
    func typed(_ body: String) { if body != asked { stop() } }

    func stop() {
        round = nil
        if busy { busy = false }
        if button != nil { button = nil }
    }

    /// The person's own words again.
    func undo() {
        stop()
        guard let now = core.local.drafts[chat], let own = now.own else { return }
        change(now,to:own.text,mentions:own.mentions,own:nil)
    }

    /// The system's question is over, whatever the answer was.
    func downloaded(_ pair: LanguagePair) {
        guard #available(iOS 26, *) else { return }
        Task { @MainActor in
            await LanguagesHere.remember(pair)
            if await DeviceTranslator.status(from:pair.from,to:pair.to) == .ready { start(to:to) }
        }
    }

    func agree(_ question: Question) {
        guard question == .server else { start(to:to,agreed:true); return }
        choose(["engine":"relay"])
    }

    private func choose(_ who: JSON) {
        let language = own.state.text("to").nonempty ?? Translation.own(own.state["languages"] as? [String] ?? [])
        own.set(who.merging(["agreed":true,"on":true,"all":false,"to":language]) { a,_ in a }) { [weak self] saved in
            guard let self else { return }
            if saved { start(to:to,agreed:true) } else { core.notice = Translation.unchanged }
        }
    }

    private func put(_ answer: JSON, for said: String) {
        guard let now = core.local.drafts[chat], now.body == asked else { return }
        let text = answer.text("text")
        guard !text.trimmingCharacters(in:.whitespacesAndNewlines).isEmpty else { core.notice = Self.failed; return }
        let mentions = now.own == nil ? now.mentions : now.own?.mentions
        change(now,to:text,mentions:mentions,own:OwnText(text:said,mentions:mentions,to:answer.text("to"),uncertain:answer.flag("uncertain")))
    }

    private func change(_ now: Draft, to body: String, mentions: [Mentioned]?, own: OwnText?) {
        let next = Draft(body:body,quote:now.quote,quoteID:now.quoteID,feedback:now.feedback,mentions:mentions,own:own)
        let round = UUID()
        self.round = round
        asked = now.body
        // First the field gets its new width: with both at once it measures its height with the old one.
        button = own == nil
        Task { @MainActor in
            try? await Task.sleep(for:.milliseconds(40))
            // Something was typed or sent meanwhile.
            guard self.round == round else { return }
            if core.local.drafts[chat] == now { core.edit { $0.update(next,in:self.chat) } }
            stop()
        }
    }

    static let failed = "Couldn’t translate this. Try again."

    private func refused(_ code: String, _ pair: LanguagePair?) {
        switch code {
        case "cancelled": break
        case "no_language": choosing = true
        case "not_allowed": question = .words
        case "no_engine":
            if own.state.text("engine").isEmpty && own.offers("device") { choose(["engine":"device"]) }
            else if own.state.text("engine").isEmpty && own.offers("relay") { question = .server }
            else { core.notice = "Choose in Settings, under Translation, who translates." }
        case "language": if let pair { missing = pair } else { core.notice = Self.failed }
        case "same":
            let language = to ?? core.local.drafts[chat]?.own?.to ?? core.visibleChat(chat).object("translate").text("write").nonempty
            core.notice = language.map { "This is already in \(Translation.name($0))." } ?? "This is already in that language."
        case "hidden": core.notice = "Not translated: hidden words couldn’t be kept hidden."
        case "nothing": core.notice = "There’s nothing to translate."
        case "long": core.notice = "This is too long to translate."
        case "busy": core.notice = "Too many translations right now. Try again in a minute."
        case "day": core.notice = "That’s all for today. Free translation works again tomorrow."
        case "credit": core.notice = "Your OpenRouter credit is used up."
        case "key": core.notice = own.key.isEmpty ? "Add your OpenRouter key in Settings, under Translation." : "OpenRouter doesn’t accept your key."
        default: core.notice = Self.failed
        }
    }
}

/// Left of the paperclip, while there are words to translate. A long press chooses the language.
struct WriteTranslatedButton: View {
    @ObservedObject var writer: WriteTranslated
    let draft: Draft
    let translate: JSON
    @ObservedObject private var own = Translation.shared
    @AppStorage(WriteTranslated.shows) private var wanted = true
    @Environment(\.isEnabled) private var enabled

    private var to: String { translate.text("write") }
    private var offered: Bool {
        wanted && !writer.forbidden && own.writes && !translate.isEmpty && (writer.button ?? (draft.own == nil)) && draft.body.contains(where:\.isLetter)
            // Not for somebody who turned translation off.
            && (own.state.text("engine").isEmpty ? own.offers("device") || own.offers("relay") : own.state.flag("on"))
    }

    var body: some View {
        if offered {
            ZStack {
                Image(systemName:"character.bubble").shown().font(.title2).foregroundStyle(.tint).opacity(writer.busy ? 0 : enabled ? 1 : 0.4)
                if writer.busy { ProgressView() }
            }
            .padding(6).contentShape(Rectangle())
            .onAppear(perform:writer.near).onChange(of:draft.body) { _,_ in writer.near() }
            .onTapGesture(perform:begin)
            .onLongPressGesture(minimumDuration:0.4) { if !writer.busy { writer.choosing = true } }
            .accessibilityElement(children:.ignore).accessibilityAddTraits(.isButton)
            .accessibilityLabel(writer.busy ? "Translating" : to.isEmpty ? "Translate" : "Translate to \(Translation.name(to))")
            .accessibilityAction(.default,begin)
            .accessibilityAction(named:"Choose the language") { if !writer.busy { writer.choosing = true } }
        }
    }

    private func begin() {
        guard !writer.busy else { return }
        if to.isEmpty { writer.choosing = true } else { writer.start() }
    }
}

/// Above the field, once its text is a translation: what the person wrote, and the way back to it.
struct OwnWordsRow: View {
    @ObservedObject var writer: WriteTranslated
    let own: OwnText

    var body: some View {
        HStack(spacing:10) {
            ZStack {
                Image(systemName:"character.bubble").shown().font(.title3).foregroundStyle(.tint).opacity(writer.busy ? 0 : 1)
                if writer.busy { ProgressView() }
            }
            VStack(alignment:.leading,spacing:2) {
                let name = Text(verbatim:"Translated to \(Translation.name(own.to))").shown().font(.subheadline.weight(.medium)).multilineTextAlignment(.leading)
                if writer.forbidden { name } else {
                    Button { writer.choosing = true } label: { name }.disabled(writer.busy).accessibilityHint("Choose another language")
                }
                Text(verbatim:own.text).font(.subheadline).lineLimit(2)
                if own.uncertain { Words("Check the numbers and links before you send it.").font(.footnote).foregroundStyle(.red) }
            }.frame(maxWidth:.infinity,alignment:.leading)
            Button(words:"Undo") { writer.undo() }
        }.padding(.horizontal,8)
    }
}

extension View {
    /// The questions before a text in the field is translated.
    func asksWriting(_ writer: WriteTranslated, own: OwnText?, translate: JSON) -> some View { modifier(AsksWriting(writer:writer,own:own,translate:translate)) }
}

private struct AsksWriting: ViewModifier {
    @ObservedObject var writer: WriteTranslated
    let own: OwnText?
    let translate: JSON
    @ObservedObject private var translation = Translation.shared
    @EnvironmentObject private var core: Friends

    func body(content: Content) -> some View {
        content
            .onChange(of:core.ready) { _,ready in if !ready { writer.stop() } }
            .onChange(of:writer.forbidden) { _,now in if now { writer.close() } }
            .coveredSheet(isPresented:$writer.choosing,onDismiss:{
                guard let to = writer.picked else { return }
                writer.picked = nil
                writer.start(to:to)
            }) {
                NavigationStack {
                    LanguageList(name:"Write in",known:translation.state["languages"] as? [String] ?? [],
                                 chosen:Set([own?.to ?? translate.text("write")])) { writer.picked = $0 }
                        .toolbar { ToolbarItem(placement:.cancellationAction) { Button(words:"Cancel") { writer.choosing = false } } }
                }
            }
            .downloadsLanguages($writer.missing) {}
            .onChange(of:writer.missing) { old,now in if let old, now == nil { writer.downloaded(old) } }
            .alert(writer.question == .server ? "Send messages to our server?" : "Translate what you write?",
                   isPresented:Binding(get:{ writer.question != nil },set:{ if !$0 { writer.question = nil } }),presenting:writer.question) { question in
                Button("Translate") { writer.agree(question) }
                Button("Cancel",role:.cancel) {}
            } message: { question in
                if question == .server { Text(Translation.server) }
                else if translation.state.text("engine") == "relay" {
                    Text("What you write goes to our server when you tap the button, encrypted on the way. It translates it for free and doesn’t keep it.")
                } else { Text("What you write goes to OpenRouter and the company behind the model when you tap the button. Your key pays for it.") }
            }
    }
}
