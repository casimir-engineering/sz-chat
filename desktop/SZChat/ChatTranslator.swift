import AppKit
import SwiftUI

@objc(SZTranslator)
@MainActor public final class ChatTranslator: NSObject {
    private static var kept: Any?

    @objc public static var offered: Bool {
        if #available(macOS 26.0, *) { return true }
        return false
    }

    @objc(answer:done:) public static func answer(_ job: Data, done: @escaping (Data) -> Void) {
        let fields = (try? JSONSerialization.jsonObject(with: job)) as? [String: Any] ?? [:]
        let give = { (result: [String: Any]) in
            done((try? JSONSerialization.data(withJSONObject: result)) ?? Data())
        }
        guard #available(macOS 26.0, *) else {
            return give(["job": fields["job"] ?? 0, "error": "failed"])
        }
        let translator = kept as? DeviceTranslator ?? DeviceTranslator()
        kept = translator
        Task { give(await translator.answer(fields)) }
    }

    /// Those of `from` that can be translated without downloading anything.
    @objc(ready:to:done:) public static func ready(_ from: [String], to: String, done: @escaping ([String]) -> Void) {
        guard #available(macOS 26.0, *) else { return done([]) }
        Task {
            var here = [String]()
            for language in from where await DeviceTranslator.status(from: language, to: to) == .ready { here.append(language) }
            done(here)
        }
    }

    /// The question belongs to a view, so an empty one stands in the window until it is answered.
    @objc(download:to:over:done:)
    public static func download(_ from: String, to: String, over window: NSView, done: @escaping () -> Void) {
        weak var holder: NSView?
        let view = NSHostingView(rootView: LanguageQuestion(wanted: LanguagePair(from: from, to: to)) {
            // Not from inside the view’s own update.
            DispatchQueue.main.async {
                holder?.removeFromSuperview()
                done()
            }
        })
        holder = view
        view.frame = NSRect(x: 0, y: 0, width: 1, height: 1)
        window.addSubview(view)
    }
}

private struct LanguageQuestion: View {
    @State var wanted: LanguagePair?
    var done: () -> Void

    var body: some View {
        Color.clear.downloadsLanguages($wanted, finished: done)
    }
}
