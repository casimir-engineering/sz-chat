import Network
import SwiftUI
import Translation

/// Downloads somebody said no to. Messages don’t offer those again; the message menu and Settings do.
enum DeclinedLanguages {
    private static let place = "declinedLanguages"
    static func has(_ language: String) -> Bool { (UserDefaults.standard.stringArray(forKey:place) ?? []).contains(language) }
    @MainActor static func set(_ language: String, _ declined: Bool) {
        var all = Set(UserDefaults.standard.stringArray(forKey:place) ?? [])
        if declined { all.insert(language) } else { all.remove(language) }
        UserDefaults.standard.set(all.sorted(),forKey:place)
        Translation.shared.objectWillChange.send()
    }
}

enum Connection {
    /// It may cost the person something.
    static func costly() async -> Bool {
        for await path in NWPathMonitor() { return path.isExpensive }
        return false
    }
}

/// Languages this device has for translating messages and for the text of voice messages.
@available(iOS 26, *)
struct LanguagesHere: View {
    @EnvironmentObject private var core: Friends
    @ObservedObject private var own = Translation.shared
    /// Nil until they were looked up.
    @State private var states: [String:DeviceTranslator.Status]?
    @State private var speech: DeviceListener.Languages?
    @State private var pair: LanguagePair?
    @State private var wanted: String?
    @State private var removing: String?
    @State private var costly = false
    @State private var getting: String?
    @State private var fetching: Task<Void, Never>?
    @State private var problem: String?
    @State private var query = ""

    private var pad: Bool { UIDevice.current.userInterfaceIdiom == .pad }
    private var known: [String] { own.state["languages"] as? [String] ?? [] }
    private var to: String { own.state.text("to").nonempty ?? Translation.own(known) }

    private var translated: [String] { known.filter { states?[$0] == .ready || states?[$0] == .download } }
    private var speaks: Bool { DeviceListener.offered && core.supportsVoiceText }

    private func found(_ languages: [String]) -> [String] { languages.filter { PickMatch.matches(query,Translation.name($0)) } }

    var body: some View {
        List {
            let texts = found(translated), voices = found(speech?.supported ?? [])
            if states != nil { PickSearch(query:$query,count:max(translated.count,speech?.supported.count ?? 0)) }
            if !query.isEmpty && texts.isEmpty && voices.isEmpty && (!speaks || speech != nil) { NothingFound() }
            if states != nil && translated.isEmpty && !speaks {
                Section { Words("There are no languages to download for this device.") }
            }
            if states == nil || !texts.isEmpty { Section {
                if states == nil { ProgressView().frame(maxWidth:.infinity) }
                ForEach(texts,id:\.self) { language in
                    HStack {
                        Text(verbatim:Translation.name(language))
                        Spacer()
                        if states?[language] == .ready { Words("On this device").foregroundStyle(.secondary) }
                        else { Button(words:"Download") { pair = LanguagePair(from:language,to:to) }.buttonStyle(.borderless) }
                    }
                }
            } header: { Text(verbatim:"Translating into \(Translation.name(to))").shown() } footer: {
                if pad { Words("To delete one, open iPad Settings, then Apps, Translate and Downloaded Languages.") }
                else { Words("To delete one, open iPhone Settings, then Apps, Translate and Downloaded Languages.") }
            } }
            if speaks && (query.isEmpty || !voices.isEmpty) {
                Section {
                    if let speech {
                        ForEach(voices,id:\.self) { language in row(language,speech) }
                    } else { ProgressView().frame(maxWidth:.infinity) }
                } header: { Words("Text of voice messages") } footer: {
                    Words("The languages without Delete are used by your device or another app.")
                }
            }
        }
        .screen("Languages on this device").navigationBarTitleDisplayMode(.inline)
        .downloadsLanguages($pair) { Task { await look() } }
        .onChange(of:pair) { old,now in if let old, now == nil { Task { await Self.remember(old) } } }
        .task(id:known) { if known.isEmpty { own.load() } else { await look() } }
        .onDisappear { fetching?.cancel() }
        .alert("Download \(Translation.name(wanted ?? ""))?",isPresented:Binding(get:{ wanted != nil },set:{ if !$0 { wanted = nil } }),presenting:wanted) { language in
            Button("Download") { fetch(language) }
            Button("Not now",role:.cancel) {}
        } message: { _ in Text(VoiceText.download(costly)) }
        .alert("Delete \(Translation.name(removing ?? ""))?",isPresented:Binding(get:{ removing != nil },set:{ if !$0 { removing = nil } }),presenting:removing) { language in
            Button("Delete",role:.destructive) { remove(language) }
            Button("Cancel",role:.cancel) {}
        } message: { _ in Text("To see the text of voice messages in this language again, you’ll have to download it again.") }
        .alert(problem ?? "",isPresented:Binding(get:{ problem != nil },set:{ if !$0 { problem = nil } })) { Button("OK") {} }
    }

    @ViewBuilder private func row(_ language: String, _ speech: DeviceListener.Languages) -> some View {
        HStack {
            Text(verbatim:Translation.name(language))
            Spacer()
            if getting == language {
                ProgressView()
                Button(words:"Cancel") { fetching?.cancel(); getting = nil }.buttonStyle(.borderless)
            } else if speech.removable.contains(language) {
                Button(words:"Delete",role:.destructive) { removing = language }.buttonStyle(.borderless)
            } else if speech.installed.contains(language) { Words("On this device").foregroundStyle(.secondary) }
            else {
                Button(words:"Download") {
                    Task { costly = await Connection.costly(); wanted = language }
                }.buttonStyle(.borderless).disabled(getting != nil)
            }
        }
    }

    private func look() async {
        var found = [String:DeviceTranslator.Status]()
        for language in known where language != to { found[language] = await DeviceTranslator.status(from:language,to:to) }
        states = found
        if DeviceListener.offered { speech = await DeviceListener.shared.languages() }
    }

    private func fetch(_ language: String) {
        getting = language
        fetching = Task {
            do { try await DeviceListener.shared.fetch(language) }
            catch { if !Task.isCancelled { problem = "Couldn’t download \(Translation.name(language)). Try again." } }
            guard !Task.isCancelled else { return }
            getting = nil
            await look()
        }
    }

    private func remove(_ language: String) {
        Task {
            if await !DeviceListener.shared.remove(language) { problem = "Couldn’t delete \(Translation.name(language)). Try again." }
            await look()
        }
    }

    /// The person was asked: a language that is still missing was declined.
    static func remember(_ pair: LanguagePair) async {
        DeclinedLanguages.set(pair.from,await DeviceTranslator.status(from:pair.from,to:pair.to) == .download)
    }
}
