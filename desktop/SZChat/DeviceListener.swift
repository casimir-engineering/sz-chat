import AVFoundation
import Foundation
import Speech

/// Writes down what a voice message says, on this device (PROTOCOL.md § Voice messages as text). One file for the
/// iPhone and the Mac. Nothing is played, nothing leaves the device, and a language is only ever fetched by `fetch`,
/// after the person asked for it.
@available(iOS 26, macOS 26, *)
actor DeviceListener {
    struct Heard: Sendable {
        let text: String
        /// The library's code: "en", "zh-Hans".
        let language: String
    }

    /// What this device can write down, in the library's codes.
    struct Languages: Sendable {
        let installed: [String]
        let supported: [String]
        /// Those this app asked for. The others are here for the system or another app.
        let removable: [String]
    }

    enum Failure: Error { case missingLanguage }

    static let shared = DeviceListener()
    static var offered: Bool { SpeechTranscriber.isAvailable }

    // An actor lets a second call in while the first waits: they take turns here.
    private var last: Task<Void, Never>?

    func languages() async -> Languages {
        let installed = await SpeechTranscriber.installedLocales.map(Self.code)
        let supported = await SpeechTranscriber.supportedLocales.map(Self.code)
        let own = await AssetInventory.reservedLocales.map(Self.code).filter(installed.contains)
        return Languages(installed: Self.ordered(installed), supported: Self.ordered(supported + installed), removable: Self.ordered(own))
    }

    /// The words in `language`, or in the installed one that fits best. `nil` if there are none to be sure of.
    func write(_ file: URL, language: String? = nil) async throws -> Heard? {
        let before = last
        let work = Task { () throws -> Heard? in
            await before?.value
            try Task.checkCancellation()
            return try await Self.best(file, language)
        }
        last = Task { _ = try? await work.value }
        return try await withTaskCancellationHandler { try await work.value } onCancel: { work.cancel() }
    }

    /// Downloads a language. The system doesn't ask, so the app has to before it calls this.
    func fetch(_ language: String) async throws {
        guard let locale = await Self.locale(language, in: SpeechTranscriber.supportedLocales) else { throw Failure.missingLanguage }
        try await AssetInventory.assetInstallationRequest(supporting: [Self.transcriber(locale)])?.downloadAndInstall()
    }

    /// This app needs a language no more. The system deletes it later, unless something else on the device uses it.
    func remove(_ language: String) async -> Bool {
        var gone = false
        for locale in await AssetInventory.reservedLocales where Self.code(locale) == language {
            if await AssetInventory.release(reservedLocale: locale) { gone = true }
        }
        return gone
    }

    private static func best(_ file: URL, _ language: String?) async throws -> Heard? {
        let installed = await SpeechTranscriber.installedLocales
        let tries = language.map { [$0] } ?? Array(ordered(installed.map(code)).prefix(4))
        var best: (heard: Heard, sure: Double)?
        for code in tries {
            guard let locale = await locale(code, in: installed) else { throw Failure.missingLanguage }
            let (text, sure) = try await listen(file, locale)
            if !text.isEmpty, sure > best?.sure ?? -1 { best = (Heard(text: text, language: code), sure) }
            if sure > 0.9 { break }
        }
        // In a wrong language it writes something too, but isn't sure of it: 0.04 to 0.41, against 0.85 and more.
        guard let best, language != nil || best.sure >= 0.6 else { return nil }
        return best.heard
    }

    private static func transcriber(_ locale: Locale) -> SpeechTranscriber {
        SpeechTranscriber(locale: locale, transcriptionOptions: [], reportingOptions: [], attributeOptions: [.transcriptionConfidence])
    }

    private static func listen(_ file: URL, _ locale: Locale) async throws -> (String, Double) {
        let transcriber = transcriber(locale)
        let analyzer = SpeechAnalyzer(modules: [transcriber])
        async let parts: [AttributedString] = transcriber.results.reduce(into: []) { $0.append($1.text) }
        if let end = try await analyzer.analyzeSequence(from: AVAudioFile(forReading: file)) {
            try await analyzer.finalizeAndFinish(through: end)
        } else {
            await analyzer.cancelAndFinishNow()
        }
        var text = "", sum = 0.0, count = 0.0
        for part in try await parts {
            text += String(part.characters)
            for run in part.runs {
                guard let sure = run.transcriptionConfidence else { continue }
                let length = Double(part[run.range].characters.count)
                sum += sure * length
                count += length
            }
        }
        return (text.trimmingCharacters(in: .whitespacesAndNewlines), count > 0 ? sum / count : 0)
    }

    private static func code(_ locale: Locale) -> String {
        let language = locale.language
        let name = language.languageCode?.identifier ?? ""
        guard ["zh", "yue", "cmn"].contains(name) else { return name }
        return language.script == .hanTraditional || ["TW", "HK", "MO"].contains(locale.region?.identifier ?? "") ? "zh-Hant" : "zh-Hans"
    }

    /// The person's own region of a language if there is one, and Mandarin before Cantonese.
    private static func locale(_ code: String, in all: [Locale]) async -> Locale? {
        let usual = ["zh-Hans": "CN", "zh-Hant": "TW", "en": "US", "fr": "FR", "de": "DE", "es": "ES", "pt": "BR"][code]
        func rank(_ locale: Locale) -> Int {
            let region = locale.region?.identifier
            return (locale.language.languageCode?.identifier == "yue" ? 4 : 0) + (region == Locale.current.region?.identifier ? 0 : region == usual ? 1 : 2)
        }
        return all.filter { self.code($0) == code }.min { rank($0) < rank($1) }
    }

    /// One of each, the person's own first, then those most often spoken here.
    private static func ordered(_ codes: [String]) -> [String] {
        let first = Locale.preferredLanguages.map { code(Locale(identifier: $0)) } + ["zh-Hans", "en", "fr"]
        return Set(codes).sorted { (first.firstIndex(of: $0) ?? first.count, $0) < (first.firstIndex(of: $1) ?? first.count, $1) }
    }
}
