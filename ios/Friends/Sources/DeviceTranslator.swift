// Translation by the system itself, on this device (sz-translate/PROTOCOL.md § Engines, `device`). The same file in the
// iPhone and the Mac app. The library decides what is translated and keeps the results; this answers its jobs.
//
//   hello            name "translate.device" beside "translate.v1" when `DeviceTranslator.offered`
//   a job            let result = await translator.answer(job); send translate_result with it; its answer may hold the next job
//   Under a message  `.downloadsLanguages($wanted)` on the chat's screen shows Apple's own question, after a tap on Download
import NaturalLanguage
import SwiftUI
import Translation

@available(iOS 26.0, macOS 26.0, *)
@MainActor
final class DeviceTranslator {
    enum Status { case ready, download, unavailable }

    private var sessions: [String: TranslationSession] = [:]
    private var idle: Task<Void, Never>?

    /// The fields of `translate_result` for a job of the library: `job`, and `text` with `from`, or `error`.
    func answer(_ job: [String: Any]) async -> [String: Any] {
        var result: [String: Any] = ["job": job["job"] ?? 0]
        guard let text = job["text"] as? String, let guess = job["from"] as? String, let to = job["to"] as? String else {
            result["error"] = "failed"
            return result
        }
        let from = Self.language(of: text, guess: guess)
        if Self.base(from) == Self.base(to) {
            result["error"] = "same"
            return result
        }
        result["from"] = from
        do {
            result["text"] = try await session(from, to).translate(text).targetText
        } catch let error as TranslationError where TranslationError.notInstalled ~= error {
            sessions[from + ">" + to] = nil
            result["error"] = "language"
        } catch {
            sessions[from + ">" + to] = nil
            result["error"] = await Self.status(from: from, to: to) == .download ? "language" : "failed"
        }
        rest()
        return result
    }

    static func status(from: String, to: String) async -> Status {
        switch await LanguageAvailability().status(from: Locale.Language(identifier: from), to: Locale.Language(identifier: to)) {
        case .installed: .ready
        case .supported: .download
        default: .unavailable
        }
    }

    private func session(_ from: String, _ to: String) -> TranslationSession {
        if let kept = sessions[from + ">" + to] { return kept }
        let made = TranslationSession(installedSource: Locale.Language(identifier: from), target: Locale.Language(identifier: to))
        sessions[from + ">" + to] = made
        return made
    }

    /// The system's models leave memory a minute after the last message.
    private func rest() {
        idle?.cancel()
        idle = Task { [weak self] in
            try? await Task.sleep(for: .seconds(60))
            if !Task.isCancelled { self?.sessions.removeAll() }
        }
    }

    /// The library goes by script and common words; for Latin letters the system knows better, when it is sure.
    private static func language(of text: String, guess: String) -> String {
        guard !["zh", "ja", "ko", "ru", "ar", "th", "hi"].contains(base(guess)) else { return guess }
        let words = text.replacingOccurrences(of: "⟦[0-9]+⟧", with: " ", options: .regularExpression)
        let recognizer = NLLanguageRecognizer()
        recognizer.languageConstraints = [.english, .french, .german, .spanish, .italian, .portuguese, .dutch, .vietnamese]
        recognizer.processString(words)
        guard let best = recognizer.languageHypotheses(withMaximum: 1).first, best.value > 0.8 else { return guess }
        return best.key.rawValue
    }

    private static func base(_ language: String) -> Substring {
        language.prefix { $0 != "-" }
    }
}

/// Two languages to have on this device.
struct LanguagePair: Equatable {
    var from: String
    var to: String
}

/// Set `wanted` and the system asks the person, on this screen, whether to download what is missing; it is nil again when
/// that is over, however it ended. Ask only when the person taps to download a language under a message.
struct DownloadsLanguages: ViewModifier {
    @Binding var wanted: LanguagePair?
    var finished: () -> Void

    func body(content: Content) -> some View {
        if #available(iOS 18.0, macOS 15.0, *) {
            content.translationTask(wanted.map {
                TranslationSession.Configuration(source: Locale.Language(identifier: $0.from),
                                                 target: Locale.Language(identifier: $0.to))
            }) { session in
                guard wanted != nil else { return }
                try? await session.prepareTranslation()
                await MainActor.run {
                    wanted = nil
                    finished()
                }
            }
        } else {
            content
        }
    }
}

extension View {
    func downloadsLanguages(_ wanted: Binding<LanguagePair?>, finished: @escaping () -> Void = {}) -> some View {
        modifier(DownloadsLanguages(wanted: wanted, finished: finished))
    }
}
