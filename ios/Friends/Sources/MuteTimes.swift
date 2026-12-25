import Combine
import SwiftUI
import UIKit

/// Chats that are muted for a time. The library only knows muted or not, so the device that muted a chat also ends it:
/// at once while the app runs, otherwise as soon as iOS lets it run again.
final class MuteTimes: ObservableObject {
    static let shared = MuteTimes()
    @Published private(set) var ends = [String:Date]()
    private var account = ""
    /// Those the list has shown as muted. One that is there without it was unmuted by hand, here or on another device.
    private var seen = Set<String>()
    private var ending = Set<String>()
    private var timer: DispatchWorkItem?
    private var watching = false
    private var ready: AnyCancellable?

    /// Read while the phone is locked too, when a message wakes the app. It holds no names.
    private var file: URL? {
        guard !account.isEmpty else { return nil }
        let safe = Data(account.utf8).map { String(format:"%02x",$0) }.joined()
        return PrivateMedia.root.appendingPathComponent("mute-ends-" + safe.suffix(64))
    }

    func watch() {
        guard !watching else { return }
        watching = true
        NotificationCenter.default.addObserver(forName:UIApplication.didBecomeActiveNotification,object:nil,queue:.main) { [weak self] _ in self?.arm() }
        // What was under way when the library stopped gets no answer.
        ready = Friends.shared.$ready.removeDuplicates().receive(on:DispatchQueue.main).sink { [weak self] on in
            self?.ending = []
            if on { self?.arm() }
        }
    }

    /// With every new list.
    func notice() {
        let core = Friends.shared
        guard !core.folderAccount.isEmpty else { return }
        if account != core.folderAccount { open(core.folderAccount) }
        guard !ends.isEmpty else { return }
        var gone = Set<String>()
        for row in core.list.rows("rows") + core.groupRows {
            let id = row.text("conversation_id")
            guard ends[id] != nil, row["muted"] is Bool else { continue }
            if row.flag("muted") { seen.insert(id) } else if seen.contains(id) { gone.insert(id) }
        }
        if !gone.isEmpty { keep(ends.filter { !gone.contains($0.key) }) } else { arm() }
    }

    private func open(_ next: String) {
        account = next
        ending = []
        ends = file.flatMap { try? Data(contentsOf:$0) }.flatMap { try? JSONDecoder().decode([String:Date].self,from:$0) } ?? [:]
        seen = Set(ends.keys)
    }

    private func keep(_ next: [String:Date]) {
        ends = next
        seen.formIntersection(next.keys)
        if let file {
            if next.isEmpty { try? FileManager.default.removeItem(at:file) }
            else { try? JSONEncoder().encode(next).write(to:file,options:[.atomic,.completeFileProtectionUntilFirstUserAuthentication]) }
        }
        arm()
        #if SZ_ADHOC
        Task { @MainActor in AppUpdates.shared.schedule() }
        #endif
    }

    /// The next one that ends.
    var first: Date? { ends.values.min() }

    private func arm() {
        timer?.cancel()
        timer = nil
        guard let first else { return }
        let left = first.timeIntervalSinceNow
        if left <= 0 { end(); return }
        // Looks at the clock now and then: it can be changed, and waiting stands still while the phone sleeps.
        let next = DispatchWorkItem { [weak self] in self?.arm() }
        timer = next
        DispatchQueue.main.asyncAfter(deadline:.now() + min(max(left,0.2),60),execute:next)
    }

    private func end() {
        let core = Friends.shared
        guard core.ready, core.folderAccount == account else { return }
        for id in ends.filter({ $0.value <= Date() }).keys where ending.insert(id).inserted {
            let own = account
            core.mute(id,false,showResultMessage:false,failure:{ [weak self] _ in
                DispatchQueue.main.asyncAfter(deadline:.now() + 30) {
                    guard let self, self.account == own else { return }
                    self.ending.remove(id)
                    self.arm()
                }
            }) { [weak self] _ in
                guard let self, self.account == own else { return }
                self.ending.remove(id)
                // Muted again meanwhile.
                if let end = self.ends[id], end <= Date() { self.keep(self.ends.filter { $0.key != id }) }
            }
        }
        // Also those that end while the others are under way.
        if let later = ends.values.filter({ $0 > Date() }).min() {
            let next = DispatchWorkItem { [weak self] in self?.arm() }
            timer = next
            DispatchQueue.main.asyncAfter(deadline:.now() + min(later.timeIntervalSinceNow + 0.2,60),execute:next)
        }
    }

    /// iOS let the app run for a moment. Ends what is over, as far as the time allows.
    @MainActor func wake() async {
        guard let first, first <= Date() else { return }
        for _ in 0..<40 {
            arm()
            guard let first = self.first, first <= Date() else { return }
            try? await Task.sleep(for:.milliseconds(500))
        }
    }

    /// Without `until`, for good.
    func mute(_ id: String, until: Date?, failure: @escaping () -> Void = { Friends.shared.notice = "Couldn’t mute this chat. Try again." },
              done: @escaping () -> Void = {}) {
        let own = Friends.shared.folderAccount
        Friends.shared.mute(id,true,showResultMessage:false,failure:{ _ in failure() }) { [weak self] _ in
            if let self, self.account == own {
                var next = self.ends
                next[id] = until
                self.keep(next)
            }
            done()
        }
    }

    func unmute(_ id: String, failure: @escaping () -> Void = { Friends.shared.notice = "Couldn’t unmute this chat. Try again." },
                done: @escaping () -> Void = {}) {
        Friends.shared.mute(id,false,showResultMessage:false,failure:{ _ in failure() }) { [weak self] _ in
            if let self, self.ends[id] != nil { self.keep(self.ends.filter { $0.key != id }) }
            done()
        }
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
    @ViewBuilder static func choices(_ choose: @escaping (Date?) -> Void) -> some View {
        let morning = morning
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
    var before = false
    @EnvironmentObject private var core: Friends
    @ObservedObject private var times = MuteTimes.shared
    @State private var wanted: Bool?
    @State private var failed = false
    @State private var asking = false

    var body: some View {
        let muted = core.chat.isEmpty ? before : core.chat.flag("muted")
        Section {
            Toggle(isOn:Binding(get:{ wanted ?? muted },set:{ if $0 { asking = true } else { change(false) } })) {
                VStack(alignment:.leading,spacing:2) {
                    Words("Mute notifications")
                    if wanted ?? muted, let end = times.ends[id] {
                        Text(verbatim:MuteTimes.words(end)).shown().font(.subheadline).foregroundStyle(.secondary)
                    }
                }
            }.disabled(wanted != nil)
                .onChange(of:muted) { _,_ in wanted = nil }
        } footer: {
            if failed { Words("Couldn’t change this. Try again.").foregroundStyle(.red) }
        }
        .alert("Mute notifications",isPresented:$asking) {
            MuteTimes.choices { change(true,until:$0) }
            Button("Cancel",role:.cancel) {}
        }
    }

    private func change(_ value: Bool, until: Date? = nil) {
        wanted = value
        failed = false
        let refused = { wanted = nil; failed = true }
        let done = { if core.chat.flag("muted") == value { wanted = nil } }
        if value { times.mute(id,until:until,failure:refused,done:done) } else { times.unmute(id,failure:refused,done:done) }
    }
}
