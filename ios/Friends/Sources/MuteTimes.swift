import SwiftUI

/// Chats that are muted for a time. The library ends it, on all of the person's devices.
final class MuteTimes {
    static let shared = MuteTimes()
    /// Up to version 49 the app kept the ends itself. Those still in its file are handed to the library once.
    private var old = [String:Date]()
    private var account = ""
    /// Asked already, or the person just chose something else: not again before this time.
    private var waits = [String:Date]()

    private var file: URL? {
        guard !account.isEmpty else { return nil }
        let safe = Data(account.utf8).map { String(format:"%02x",$0) }.joined()
        return PrivateMedia.root.appendingPathComponent("mute-ends-" + safe.suffix(64))
    }

    /// With every new list.
    func notice() {
        let core = Friends.shared
        guard !core.folderAccount.isEmpty else { return }
        if account != core.folderAccount {
            account = core.folderAccount
            waits = [:]
            old = file.flatMap { try? Data(contentsOf:$0) }.flatMap { try? JSONDecoder().decode([String:Date].self,from:$0) } ?? [:]
        }
        guard !old.isEmpty else { return }
        for row in core.list.rows("rows") + core.groupRows {
            let id = row.text("conversation_id")
            guard let end = old[id], row["muted"] is Bool, (waits[id] ?? .distantPast) <= Date() else { continue }
            // Unmuted by hand since, or the library knows an end.
            // Muted only by its folder counts as unmuted by hand.
            guard row.flag(core.mutesFolders ? "muted_itself" : "muted"), Self.end(row) == nil else { forget(id); continue }
            hold(id)
            let own = account
            let later = end > Date()
            // One that is over does what its folders do.
            core.mute(id,later,until:later ? end : nil,withFolder:!later && core.mutesFolders,showResultMessage:false,failure:{ _ in }) { [weak self] _ in
                if let self, self.account == own { self.forget(id) }
            }
        }
    }

    /// The library answers within 20 seconds, or not at all if it stopped. What is still in the file then is tried again.
    private func hold(_ id: String) {
        guard old[id] != nil else { return }
        waits[id] = Date().addingTimeInterval(30)
        DispatchQueue.main.asyncAfter(deadline:.now() + 31) { [weak self] in self?.notice() }
    }

    private func forget(_ id: String) {
        guard old.removeValue(forKey:id) != nil, let file else { return }
        if old.isEmpty { try? FileManager.default.removeItem(at:file) }
        else { try? JSONEncoder().encode(old).write(to:file,options:[.atomic,.completeFileProtectionUntilFirstUserAuthentication]) }
    }

    /// When the chat is heard again. Nil for one that is not muted, or for good.
    static func end(_ chat: JSON) -> Date? {
        guard chat.flag("muted"), let time = (chat["muted_until_ms"] as? NSNumber)?.doubleValue, time > 0 else { return nil }
        return Date(timeIntervalSince1970:time / 1000)
    }

    /// Without `until`, for good.
    func mute(_ id: String, until: Date?, failure: @escaping () -> Void = { Friends.shared.notice = "Couldn’t mute this chat. Try again." },
              done: @escaping () -> Void = {}) {
        let own = Friends.shared.folderAccount
        if account == own { hold(id) }
        Friends.shared.mute(id,true,until:until,showResultMessage:false,failure:{ _ in failure() }) { [weak self] _ in
            if let self, self.account == own { self.forget(id) }
            done()
        }
    }

    func unmute(_ id: String, failure: @escaping () -> Void = { Friends.shared.notice = "Couldn’t unmute this chat. Try again." },
                done: @escaping () -> Void = {}) {
        let own = Friends.shared.folderAccount
        if account == own { hold(id) }
        Friends.shared.mute(id,false,showResultMessage:false,failure:{ _ in failure() }) { [weak self] _ in
            if let self, self.account == own { self.forget(id) }
            done()
        }
    }

    /// The chat no longer always notifies, but is quiet while its folder is.
    func follow(_ id: String, failure: @escaping () -> Void = { Friends.shared.notice = "Couldn’t mute this chat. Try again." },
                done: @escaping () -> Void = {}) {
        Friends.shared.mute(id,false,withFolder:true,showResultMessage:false,failure:{ _ in failure() }) { _ in done() }
    }

    /// "Until 14:32", "Until tomorrow, 08:00".
    static func words(_ until: Date) -> String {
        let time = until.formatted(date:.omitted,time:.shortened)
        if Calendar.current.isDateInToday(until) { return "Until \(time)" }
        if Calendar.current.isDateInTomorrow(until) { return "Until tomorrow, \(time)" }
        return "Until \(until.formatted(.dateTime.weekday(.wide))), \(time)"
    }

    private static var morning: Date {
        let calendar = Calendar.current
        let day = calendar.date(byAdding:.day,value:1,to:Date()) ?? Date().addingTimeInterval(86_400)
        return calendar.date(bySettingHour:8,minute:0,second:0,of:day) ?? day
    }

    /// For how long. The buttons fit a menu and a question.
    /// `folder`: the muted one a chat can be muted with again.
    @ViewBuilder static func choices(folder: ChatFolder? = nil, follow: @escaping () -> Void = {}, _ choose: @escaping (Date?) -> Void) -> some View {
        let morning = morning
        if let folder { Button(action:follow) { Text(verbatim:"With “\(folder.name)”") } }
        Button { choose(Date().addingTimeInterval(3600)) } label: { Text("For 1 hour").shown() }
        Button { choose(Date().addingTimeInterval(8 * 3600)) } label: { Text("For 8 hours").shown() }
        Button { choose(morning) } label: { Text(verbatim:words(morning)).shown() }
        Button { choose(nil) } label: { Text("Always").shown() }
    }
}

/// The switch on the page of a person or chat. Turning it on asks for how long.
struct MuteChat: View {
    let id: String
    /// What the list says, until the chat itself is there.
    var before: JSON = [:]
    @EnvironmentObject private var core: Friends
    @State private var wanted: Bool?
    @State private var failed = false
    @State private var asking = false
    /// Said once after unmuting.
    @State private var told: String?

    /// The chat that is open can be another one.
    private var chat: JSON { before.isEmpty || core.chat.text("conversation_id") == id ? core.chat : before }

    var body: some View {
        let chat = chat
        let muted = chat.flag("muted")
        Section {
            Toggle(isOn:Binding(get:{ wanted ?? muted },set:{ if $0 { asking = true } else { change(false) } })) {
                VStack(alignment:.leading,spacing:2) {
                    Words("Mute notifications")
                    if wanted ?? muted, let folder = core.onlyMuted(with:chat) {
                        Text(verbatim:FolderMute.with(folder)).font(.subheadline).foregroundStyle(.secondary)
                    } else if !(wanted ?? muted), core.alwaysNotifies(despite:chat) != nil {
                        Words("Always notifies").font(.subheadline).foregroundStyle(.secondary)
                    } else if wanted ?? muted, let end = MuteTimes.end(chat) {
                        Text(verbatim:MuteTimes.words(end)).shown().font(.subheadline).foregroundStyle(.secondary)
                    }
                }
            }.disabled(wanted != nil)
                .onChange(of:muted) { _,now in wanted = nil; if now { told = nil } }
        } footer: {
            if failed { Words("Couldn’t change this. Try again.").foregroundStyle(.red) }
            else if let told, !muted { Text(verbatim:told) }
        }
        .alert("Mute notifications",isPresented:$asking) {
            MuteTimes.choices(folder:core.alwaysNotifies(despite:chat),follow:{ change(true,follow:true) }) { change(true,until:$0) }
            Button("Cancel",role:.cancel) {}
        }
    }

    private func change(_ value: Bool, until: Date? = nil, follow: Bool = false) {
        let words = value ? nil : FolderMute.words([core.mutingFolder(chat)].compactMap { $0 },chats:1)
        wanted = value
        failed = false
        let refused = { wanted = nil; failed = true }
        let done = { if chat.flag("muted") == value { wanted = nil }; told = words }
        if follow { MuteTimes.shared.follow(id,failure:refused,done:done) }
        else if value { MuteTimes.shared.mute(id,until:until,failure:refused,done:done) } else { MuteTimes.shared.unmute(id,failure:refused,done:done) }
    }
}
