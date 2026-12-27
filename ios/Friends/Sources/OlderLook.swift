import SwiftUI

/// Asks the computer every 2 seconds while a page needs it, and starts a run once for each tap.
@MainActor final class OlderLook: ObservableObject {
    @Published private(set) var checks: [OlderCheck] = []
    @Published private(set) var ready = false
    /// The amounts of the moment. The list has them only when something else changes.
    @Published private(set) var now: OlderImport?
    @Published private(set) var starting = false
    @Published var problem: String?
    let phone = PhoneNetwork()

    struct Question: Equatable {
        let app: String
        let chat: String
        /// Nil: only how far it is.
        let way: OlderImport.Way?
        let first: Bool
    }

    /// Before another look: nothing of the last one may stand there as if it still held.
    func reset() {
        checks = []
        ready = false
        problem = nil
    }

    func ask(_ question: Question, core: Friends, active: @escaping () -> Bool) async {
        if question.way != nil {
            phone.start(asks:question.way != .other)
            // What iOS says first is known at once, before the first question goes out.
            for _ in 0..<10 where phone.wifi == nil { try? await Task.sleep(for:.milliseconds(50)) }
        }
        while !Task.isCancelled {
            var fields: JSON = ["app_id":question.app]
            if !question.chat.isEmpty { fields["conversation_id"] = question.chat }
            if let way = question.way {
                var check: JSON = way == .other ? [:] : phone.facts(active:active())
                check["way"] = way.rawValue
                check["first"] = question.first
                fields["check"] = check
            }
            let reply = await answer(fields,core:core)
            guard !Task.isCancelled else { return }
            if let reply {
                let next = reply.rows("checks").compactMap(OlderCheck.init), row = OlderImport(reply.object("row").isEmpty ? reply : reply.object("row"))
                if checks != next { checks = next }
                if ready != reply.flag("ready") { ready = reply.flag("ready") }
                if now != row { now = row }
            }
            try? await Task.sleep(for:.seconds(2))
        }
    }

    /// Nil after 12 seconds: an answer can get lost when the connection to the library starts anew.
    private func answer(_ fields: JSON, core: Friends) async -> JSON? {
        await withCheckedContinuation { (done: CheckedContinuation<JSON?,Never>) in
            var waiting: CheckedContinuation<JSON?,Never>? = done
            func say(_ reply: JSON?) {
                waiting?.resume(returning:reply)
                waiting = nil
            }
            core.call("import_state",fields,showResultMessage:false,failure:{ _ in say(nil) }) { say($0) }
            Task { @MainActor in
                try? await Task.sleep(for:.seconds(12))
                say(nil)
            }
        }
    }

    /// The answer to a start that was under way no longer comes. True if there was one.
    func lost() -> Bool {
        defer { starting = false }
        return starting
    }

    /// `busy`: another run goes on already.
    func start(_ question: Question, core: Friends, busy: @escaping () -> Void, begun: @escaping (String) -> Void) {
        guard !starting, let way = question.way else { return }
        starting = true
        problem = nil
        var fields: JSON = ["app_id":question.app,"way":way.rawValue,"first":question.first]
        if !question.chat.isEmpty { fields["conversation_id"] = question.chat }
        core.call("import_start",fields,showResultMessage:false,failure:{ [weak self] error in
            self?.starting = false
            switch error.text("code") {
            case "busy": busy()
            // The checks say what is missing.
            case "not_ready": break
            default: self?.problem = "Couldn’t start. Try again."
            }
        }) { [weak self] reply in
            self?.starting = false
            if way != .other { OlderRuns.begin(reply.text("id")) }
            begun(reply.text("id"))
        }
    }
}
