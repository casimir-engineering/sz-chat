import SwiftUI

/// What friends learn about this person, each a switch. Nothing goes to anybody before the person has chosen.
struct FriendsPrivacy: View {
    static let kinds = ["read","typing","last_seen"]
    @EnvironmentObject private var core: Friends
    /// What was switched here and isn’t saved yet.
    @State private var wanted: [String:Bool] = [:]
    private var all: JSON { core.settings.object("privacy") }

    var body: some View {
        Form {
            ForEach(Self.kinds,id:\.self) { kind in
                let one = all.object(kind)
                Section {
                    Toggle(isOn:Binding(get:{ wanted[kind] ?? one.flag("on") },set:{ choose(kind,$0) })) { Text(verbatim:one.text("label")).shown() }
                        .findable(one.text("label"))
                } footer: { Text(verbatim:one.text("note")).shown() }
            }
            Section {} footer: { Text(verbatim:all.text("note")).shown() }
        }
        .disabled(!core.ready)
        .leadsToRow()
        .navigationTitle(Text(verbatim:all.text("label"))).navigationBarTitleDisplayMode(.inline)
        // The first time all three are one answer, given by leaving this page.
        .onDisappear {
            guard !all.isEmpty, !all.flag("asked") else { return }
            Self.save(Dictionary(uniqueKeysWithValues:Self.kinds.map { ($0,wanted[$0] ?? false) }))
        }
    }

    private func choose(_ kind: String, _ on: Bool) {
        wanted[kind] = on
        guard all.flag("asked") else { return }
        Self.save([kind:on]) { _ in wanted[kind] = nil }
    }

    static func save(_ choice: [String:Bool], done: ((Bool) -> Void)? = nil) {
        Friends.shared.call("set_privacy",choice,showResultMessage:false,failure:{ _ in
            done?(false)
            Friends.shared.notice = "Couldn’t save this. Try again."
        }) { _ in
            var next = Friends.shared.settings.object("privacy")
            for (kind,on) in choice {
                var one = next.object(kind)
                one["on"] = on
                next[kind] = one
            }
            next["asked"] = true
            Friends.shared.settings["privacy"] = next
            done?(true)
        }
    }
}

/// Asks once, on the list of chats, what friends may see. Only a button is an answer.
struct AsksPrivacy: ViewModifier {
    /// Whether the list is what the person looks at.
    let here: Bool
    /// Whether the question is on the screen, until it is really gone. A message that opened while it closes would close with it.
    @Binding var open: Bool
    @EnvironmentObject private var core: Friends
    @State private var answered = false
    @State private var choosing = false
    private var question: JSON { core.list.object("privacy_question") }
    private var asks: Bool { here && core.ready && core.notice == nil && !core.scanning && !answered && !question.isEmpty && !core.settings.object("privacy").isEmpty }

    func body(content: Content) -> some View {
        content
            .alert(Text(verbatim:""),isPresented:Binding(get:{ asks },set:{ _ in })) {
                Button { answer(true) } label: { Text(verbatim:question.text("allow")) }
                Button { answered = true; choosing = true } label: { Text(verbatim:question.text("choose")) }
                Button(role:.cancel) { answer(false) } label: { Text(verbatim:question.text("not_now")) }
            } message: { Text(verbatim:question.text("text")) }
            .task(id:asks) {
                if asks { open = true; return }
                guard open else { return }
                for _ in 0..<40 {
                    guard (try? await Task.sleep(for:.milliseconds(50))) != nil else { return }
                    if !Self.closing { break }
                }
                open = false
            }
            .coveredSheet(isPresented:$choosing) {
                NavigationStack {
                    FriendsPrivacy().toolbar {
                        ToolbarItem(placement:.confirmationAction) { Button(words:"Done") { choosing = false } }
                    }
                }
            }
    }

    private static var closing: Bool {
        UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.flatMap(\.windows).contains { window in
            var top = window.rootViewController
            while let next = top?.presentedViewController {
                if next is UIAlertController { return true }
                top = next
            }
            return false
        }
    }

    private func answer(_ on: Bool) {
        answered = true
        FriendsPrivacy.save(Dictionary(uniqueKeysWithValues:FriendsPrivacy.kinds.map { ($0,on) })) { if !$0 { answered = false } }
    }
}

/// Tells a friend that something is being written or recorded for them, again every few seconds while it goes on.
@MainActor final class TypingNotice: ObservableObject {
    private var last = "none"
    private var at = Date.distantPast
    private var recording: Task<Void, Never>?

    func wrote(_ text: String, to id: String) { tell(text.isEmpty ? "none" : "text",id) }

    func records(_ on: Bool, for id: String) {
        recording?.cancel()
        recording = nil
        guard on else { tell("none",id); return }
        recording = Task { [weak self] in
            while !Task.isCancelled {
                self?.tell("voice",id)
                try? await Task.sleep(for:.seconds(4))
            }
        }
    }

    private func tell(_ what: String, _ id: String) {
        let core = Friends.shared
        guard core.ready, core.settings.object("privacy").object("typing").flag("on"),
              what != last || what != "none" && Date.now.timeIntervalSince(at) >= 3.9 else { return }
        last = what
        at = .now
        core.call("set_typing",["conversation_id":id,"what":what],showResultMessage:false,failure:{ _ in },done:nil)
    }
}
