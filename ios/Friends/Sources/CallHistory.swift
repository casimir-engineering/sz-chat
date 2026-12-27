import CryptoKit
import Foundation
import Security

/// One call this phone made or was offered, or that a chat has a line about.
struct PastCall: Codable, Identifiable, Equatable {
    let id: String
    let peer: String
    var name: String
    let group: Bool
    let outgoing: Bool
    /// Milliseconds since 1970.
    let at: Int
    /// Nil when nobody was on the line, or when iOS ended the app during the call: then only `answered` is known.
    var seconds: Int?
    var missed = false
    var video = false
    var answered = false
    /// Another device of the person's took it.
    var elsewhere = false
    /// Ended here without the person having done anything.
    var untouched = false
    /// The line about it in the chat. A missed call's line has an ID of its own.
    var line: String?
    /// Taken off the list. It is still known, so that its line in the chat doesn't bring it back.
    var removed: Bool?

    var chat: String { group ? "group:" + peer : peer }
    var date: Date { Date(timeIntervalSince1970:Double(at) / 1000) }

    var label: String {
        if missed { return "Missed" }
        if elsewhere { return "Answered on another device" }
        if seconds == nil && !answered { return outgoing ? "Not answered" : "Declined" }
        let way = outgoing ? "Outgoing" : "Incoming"
        guard let seconds else { return way + (video ? " video call" : " call") }
        return way + (video ? " video call" : "") + ", " + Self.length(seconds)
    }

    static func length(_ seconds: Int) -> String {
        if seconds < 60 { return "\(seconds) s" }
        if seconds < 3600 { return "\(seconds / 60) min" }
        return "\(seconds / 3600) h \(seconds % 3600 / 60) min"
    }
}

/// The calls of this profile, newest first. The list stays on this phone. Main thread only.
///
/// What happened here is written down at once. The lines in the chats add what this phone can't know: that another device
/// took or declined a call, and calls that never rang here. So a library that knows more makes the list better by itself.
final class CallHistory: ObservableObject {
    static let shared = CallHistory()
    private static let most = 200
    /// Two devices note the beginning of the same call within this time.
    private static let near = 90_000

    private struct Saved: Codable {
        var calls: [PastCall] = []
        /// Lines of calls up to here were taken off the list, and don't come back from the chats.
        var clearedAt = 0
    }

    @Published private var calls: [PastCall] = []
    var shown: [PastCall] { calls.filter { $0.removed != true } }
    private var clearedAt = 0
    private var account = ""
    private var store: CallStore?

    private init() {}

    /// As soon as the profile is known. A call can come in before that, or before the phone was unlocked for the first time.
    func open() {
        let now = Friends.shared.folderAccount
        guard !now.isEmpty, now != account || store == nil else { return }
        if now != account && !account.isEmpty { calls = []; clearedAt = 0; store = nil }
        account = now
        guard let next = try? CallStore(account:now), let saved = try? next.read(Saved.self) ?? Saved() else { return }
        store = next
        next.dropOthers()
        let early = calls
        clearedAt = max(clearedAt,saved.clearedAt)
        calls = Self.sorted(early + saved.calls.filter { old in !early.contains { $0.id == old.id } })
        if !early.isEmpty { save() }
    }

    private static func sorted(_ all: [PastCall]) -> [PastCall] {
        Array(all.sorted { $0.at > $1.at }.prefix(most))
    }

    private func save() {
        try? store?.write(Saved(calls:calls,clearedAt:clearedAt))
    }

    private func change(_ id: String, _ edit: (inout PastCall) -> Void) {
        guard let place = calls.firstIndex(where:{ $0.id == id }) else { return }
        var next = calls[place]
        edit(&next)
        guard next != calls[place] else { return }
        let settled = calls[place].missed && !next.missed
        calls[place] = next
        save()
        if settled { MissedCalls.withdraw([id]) }
    }

    // MARK: What happens on this phone

    /// Until it is answered or declined, a call that comes in is a missed one, also if iOS ends the app meanwhile.
    func began(_ call: CallState, video: Bool = false) {
        open()
        guard !call.id.isEmpty, !calls.contains(where:{ $0.id == call.id }) else { return }
        let incoming = call.state == .incoming
        calls = Self.sorted([PastCall(id:call.id,peer:call.conference ? call.group : call.conversation,name:call.name,
                                      group:call.conference,outgoing:!incoming,at:Int(Date().timeIntervalSince1970 * 1000),
                                      missed:incoming,video:video)] + calls)
        save()
        // Calling them back answers a call missed before.
        if !incoming { returned(call.conference ? "group:" + call.group : call.conversation) }
    }

    func answered(_ call: CallState) {
        change(call.id) { $0.answered = true; $0.missed = false }
        returned(call.conference ? "group:" + call.group : call.conversation)
    }

    /// The person opened the chat, where the call has its line.
    func looked(at chat: String) { returned(chat) }

    private func returned(_ chat: String) {
        MissedCalls.withdraw(calls.filter { $0.missed && $0.chat == chat }.map(\.id))
    }

    /// The person hung up. However else the ringing ends, it stays a missed call.
    func declined(_ id: String) { change(id) { $0.missed = false } }

    func elsewhere(_ id: String, taken: Bool) { change(id) { $0.missed = false; $0.elsewhere = taken } }

    /// One of the two showed a picture. Only then was it a video call, and the chat says the same.
    func pictures(_ id: String) { change(id) { $0.video = true } }

    /// - Parameter answering: the person had tapped Answer, so they know of the call.
    func ended(_ call: CallState, since: Date, answering: Bool) {
        change(call.id) { past in
            if !call.name.isEmpty { past.name = call.name }
            if past.answered { past.seconds = max(0,Int(Date().timeIntervalSince(since))) }
            past.untouched = past.missed
        }
        if !answering, let past = calls.first(where:{ $0.id == call.id }), past.missed { MissedCalls.tell(past) }
    }

    // MARK: What the chats say

    /// A chat came with its newest messages.
    func learn(_ chat: JSON) {
        let peer = chat.text("conversation_id")
        guard !peer.isEmpty, GroupChat.rawID(peer) == nil, !LinkedChat.isRef(peer) else { return }
        let lines = chat.rows("items").filter { $0.text("event") == "call" && !$0.object("call").isEmpty }
        open()
        // Before the saved list is there, a call that was removed from it could come back.
        guard store != nil else { return }
        let name = chat.object("header").text("title")
        var next = calls
        for line in lines { Self.learn(line,peer:peer,name:name,after:clearedAt,in:&next) }
        // The line of a call that rang only elsewhere goes when a device took it after all.
        let times = chat.rows("items").compactMap { ($0["timestamp_ms"] as? NSNumber)?.intValue }.filter { $0 > 0 }
        if !chat.flag("has_later"), let first = times.min() {
            let there = Set(lines.map { $0.text("item_id") })
            next.removeAll { $0.missed && $0.id == $0.line && $0.peer == peer && $0.at > first && !there.contains($0.id) }
        }
        guard next != calls else { return }
        let settled = calls.filter { old in old.missed && next.first { $0.id == old.id }?.missed != true }.map(\.id)
        calls = Self.sorted(next)
        save()
        MissedCalls.withdraw(settled)
    }

    private static func learn(_ line: JSON, peer: String, name: String, after cleared: Int, in calls: inout [PastCall]) {
        let id = line.text("item_id"), call = line.object("call")
        let at = (line["timestamp_ms"] as? NSNumber)?.intValue ?? 0
        let outgoing = call.flag("outgoing"), state = call.text("state")
        guard !id.isEmpty, at > 0, ["talked","no_answer","declined","missed"].contains(state) else { return }
        let missed = state == "missed"
        let place = calls.firstIndex { $0.id == id || $0.line == id } ?? {
            // Only the line of a missed call has an ID of its own. It belongs to the call that rang here at that time.
            guard missed else { return nil }
            return calls.indices.filter {
                let past = calls[$0]
                return !past.group && past.peer == peer && past.missed && past.line == nil && abs(past.at - at) < near
            }.min { abs(calls[$0].at - at) < abs(calls[$1].at - at) }
        }()
        guard let place else {
            guard at > cleared else { return }
            calls.append(PastCall(id:id,peer:peer,name:name,group:false,outgoing:outgoing,at:at,
                                  seconds:state == "talked" ? (call["seconds"] as? NSNumber)?.intValue ?? 0 : nil,
                                  missed:missed,video:call.flag("video"),answered:state == "talked",line:id))
            return
        }
        var past = calls[place]
        past.line = id
        if call.flag("video") { past.video = true }
        if state == "talked", !past.answered {
            past.missed = false
            past.elsewhere = true
        } else if state == "talked", let seconds = (call["seconds"] as? NSNumber)?.intValue {
            // The same length as in the chat, also when iOS ended the app during the call.
            past.seconds = seconds
        } else if state == "declined", past.missed, !past.untouched {
            // A call this phone let go by itself is written down as declined, but nobody declined it.
            past.missed = false
        }
        calls[place] = past
    }

    // MARK: The list

    func forget(_ id: String) {
        change(id) { $0.removed = true }
        MissedCalls.withdraw([id])
    }

    /// The person is looking at the list.
    func seen() {
        open()
        MissedCalls.withdraw(calls.filter(\.missed).map(\.id))
    }

    func isMissed(_ id: String) -> Bool { calls.first { $0.id == id }?.missed == true
    }

    func clear() {
        clearedAt = Int(Date().timeIntervalSince1970 * 1000)
        let gone = calls.map(\.id)
        calls = []
        save()
        MissedCalls.withdraw(gone)
    }
}

/// Encrypted like the drafts, but with a key of its own: a call can be missed while the phone is locked, and is written down then.
private struct CallStore {
    private static let prefix = "call-history-"
    private let url: URL
    private let key: SymmetricKey
    private let context: Data
    private enum Problem: Error { case locked, sealing }

    init(account: String) throws {
        context = Data(("SZ Chat call history v1 " + account).utf8)
        url = try FileManager.default.url(for:.applicationSupportDirectory,in:.userDomainMask,appropriateFor:nil,create:false)
            .appendingPathComponent("Friends")
            .appendingPathComponent(Self.prefix + SHA256.hash(data:context).map { String(format:"%02x",$0) }.joined())
        let query: [String:Any] = [kSecClass as String:kSecClassGenericPassword, kSecAttrService as String:"app.shenzhen.messenger.local",
                                   kSecAttrAccount as String:"call-history-v1", kSecAttrSynchronizable as String:false]
        var lookup = query
        lookup[kSecReturnData as String] = true
        var result: CFTypeRef?
        switch SecItemCopyMatching(lookup as CFDictionary,&result) {
        case errSecSuccess:
            guard let bytes = result as? Data, bytes.count == 32 else { throw Problem.locked }
            key = SymmetricKey(data:bytes)
        case errSecItemNotFound:
            let fresh = SymmetricKey(size:.bits256)
            var add = query
            add[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
            add[kSecValueData as String] = fresh.withUnsafeBytes { Data($0) }
            guard SecItemAdd(add as CFDictionary,nil) == errSecSuccess else { throw Problem.locked }
            key = fresh
        default: throw Problem.locked
        }
    }

    func read<Value: Decodable>(_ type: Value.Type) throws -> Value? {
        guard FileManager.default.fileExists(atPath:url.path) else { return nil }
        let sealed = try Data(contentsOf:url)
        // A list that can't be read any more is given up, or no call would ever be kept again.
        guard let box = try? AES.GCM.SealedBox(combined:sealed), let bytes = try? AES.GCM.open(box,using:key,authenticating:context) else { return nil }
        return try? JSONDecoder().decode(type,from:bytes)
    }

    func write<Value: Encodable>(_ value: Value) throws {
        guard let sealed = try AES.GCM.seal(JSONEncoder().encode(value),using:key,authenticating:context).combined else { throw Problem.sealing }
        try sealed.write(to:url,options:[.atomic,.completeFileProtectionUntilFirstUserAuthentication])
    }

    /// The list of a profile that was on this phone before.
    func dropOthers() {
        let folder = url.deletingLastPathComponent()
        for name in (try? FileManager.default.contentsOfDirectory(atPath:folder.path)) ?? []
            where name.hasPrefix(Self.prefix) && name != url.lastPathComponent {
            try? FileManager.default.removeItem(at:folder.appendingPathComponent(name))
        }
    }
}
