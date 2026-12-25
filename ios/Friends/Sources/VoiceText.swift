import SwiftUI

/// What voice messages say, as text. This iPhone writes it when the person asks; the library keeps it with the message.
@MainActor final class VoiceText: ObservableObject {
    enum Stage { case writing, getting, nothing, failed, noLanguage }

    static let shared = VoiceText()
    /// How it is going, by message. A finished text comes with the message itself.
    @Published private(set) var stages = [String:Stage]()
    private var fetches = [String:Task<Void, Never>]()

    nonisolated static var offered: Bool { if #available(iOS 26, *) { return DeviceListener.offered } else { return false } }
    nonisolated static var capabilities: [String] { offered ? ["voice.text.v1"] : [] }

    /// What to know before a language is downloaded.
    @MainActor static func download(_ costly: Bool) -> String {
        "Your \(UIDevice.current.userInterfaceIdiom == .pad ? "iPad" : "iPhone") downloads this language from Apple once. It can take several hundred megabytes. "
            + (costly ? "You aren’t on Wi-Fi now, so this uses your mobile data. " : "")
            + "After that, you can see the text of voice messages in it, also without the internet."
    }

    /// What it says, once somebody asked. Only ever shown and copied here: a reply or a forward doesn't take it along.
    nonisolated static func words(_ item: JSON) -> String? { item.object("transcript").text("text").nonempty }

    @available(iOS 26, *)
    func write(_ item: String, in chat: String, file: String, language: String? = nil) {
        guard stages[item] != .writing, stages[item] != .getting else { return }
        stages[item] = .writing
        Task {
            do {
                guard let heard = try await DeviceListener.shared.write(URL(fileURLWithPath:file),language:language) else {
                    stages[item] = .nothing
                    return
                }
                keep(heard.text,language:heard.language,item,in:chat)
            } catch { stages[item] = .failed }
        }
    }

    /// Only after the person agreed to the download.
    @available(iOS 26, *)
    func fetch(_ language: String, for item: String, in chat: String, file: String) {
        guard stages[item] != .writing, stages[item] != .getting else { return }
        stages[item] = .getting
        fetches[item] = Task {
            do {
                try await DeviceListener.shared.fetch(language)
                try Task.checkCancellation()
                stages[item] = nil
                write(item,in:chat,file:file,language:language)
            } catch { stages[item] = Task.isCancelled ? nil : .noLanguage }
            fetches[item] = nil
        }
    }

    func stop(_ item: String) {
        fetches[item]?.cancel()
        stages[item] = nil
    }

    func hide(_ item: String, in chat: String) { keep("",language:"",item,in:chat) }

    private func keep(_ text: String, language: String, _ item: String, in chat: String) {
        Friends.shared.call("voice_text",["conversation_id":chat,"item_id":item,"text":text,"language":language],showResultMessage:false,
                            failure:{ _ in self.stages[item] = text.isEmpty ? nil : .failed }) { _ in self.stages[item] = nil }
    }
}

/// Under a voice message: its text, how that is going, and what to know about it.
struct VoiceWords: View {
    let item: JSON
    let chat: String
    let path: String?
    let original: Bool
    let translation: ((TranslationLine.Tap) -> Void)?
    @ObservedObject private var own = VoiceText.shared
    @EnvironmentObject private var core: Friends
    @State private var known: [String] = []
    @State private var here: [String] = []
    @State private var choosing = false
    @State private var wanted: String?
    @State private var costly = false

    private var id: String { item.text("item_id") }

    var body: some View {
        if #available(iOS 26, *), core.supportsVoiceText, let path {
            VStack(alignment:.leading,spacing:4) {
                if let said = VoiceText.words(item) {
                    let translated = Translation.words(item)
                    let both = item.object("translation").flag("uncertain")
                    if translated == nil || original || both { Text(MessageLinks.text(said)) }
                    if let translated, both || !original {
                        if both { Divider() }
                        Text(MessageLinks.text(translated))
                    }
                    TranslationLine(translation:item.object("translation"),original:original) { translation?($0) }
                }
                line(path)
            }
            .confirmationDialog("Which language is spoken?",isPresented:$choosing,titleVisibility:.visible) {
                ForEach(known,id:\.self) { language in
                    Button(here.contains(language) ? Translation.name(language) : "\(Translation.name(language)) (download)") {
                        if here.contains(language) { own.write(id,in:chat,file:path,language:language) }
                        else { Task { costly = await Connection.costly(); wanted = language } }
                    }
                }
            }
            .alert("Download \(Translation.name(wanted ?? ""))?",isPresented:Binding(get:{ wanted != nil },set:{ if !$0 { wanted = nil } }),presenting:wanted) { language in
                Button("Download") { own.fetch(language,for:id,in:chat,file:path) }
                Button("Not now",role:.cancel) {}
            } message: { _ in
                Text(VoiceText.download(costly))
            }
        }
    }

    @available(iOS 26, *)
    @ViewBuilder private func line(_ path: String) -> some View {
        // They stand below each other when there is no room for all of them.
        ViewThatFits(in:.horizontal) {
            HStack(spacing:14) { parts(path) }
            VStack(alignment:.leading,spacing:0) { parts(path) }
        }.font(.caption).foregroundStyle(.secondary)
    }

    @available(iOS 26, *)
    @ViewBuilder private func parts(_ path: String) -> some View {
        switch own.stages[id] {
        case .writing: Words("Writing the text…").padding(.vertical,3)
        case .getting:
            Words("Getting the language…").padding(.vertical,3)
            tap("Cancel") { own.stop(id) }
        case .nothing:
            Words("No words found").padding(.vertical,3)
            tap("Other language") { choose() }
        case .failed:
            Words("Couldn’t write the text").padding(.vertical,3)
            tap("Try again") { show(path) }
        case .noLanguage:
            Words("Language not downloaded").padding(.vertical,3)
            tap("Try again") { choose() }
        case nil:
            if VoiceText.words(item) == nil { tap("Show text") { show(path) } } else {
                Words("Written automatically, may contain mistakes").padding(.vertical,3)
                tap("Hide text") { own.hide(id,in:chat) }
                tap("Other language") { choose() }
            }
        }
    }

    private func tap(_ words: StaticString, _ action: @escaping () -> Void) -> some View {
        Button(action:action) { Words(words).foregroundStyle(.tint).padding(.vertical,3).contentShape(Rectangle()) }.buttonStyle(.plain)
    }

    @available(iOS 26, *)
    private func show(_ path: String) {
        Task {
            if await DeviceListener.shared.languages().installed.isEmpty { choose() } else { own.write(id,in:chat,file:path) }
        }
    }

    @available(iOS 26, *)
    private func choose() {
        Task {
            let languages = await DeviceListener.shared.languages()
            known = languages.supported
            here = languages.installed
            choosing = true
        }
    }
}
