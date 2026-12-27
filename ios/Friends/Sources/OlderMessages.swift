import Foundation

/// Bringing the messages a linked app has on its phone. Its computer tells how far it is, and all devices of the person say the same.
struct OlderImport: Equatable {
    enum Phase: String { case none, checking, waiting, running, quiet, ended, interrupted, expired, reading, done }
    enum Way: String { case wifi, hotspot, other = "other_phone" }
    enum Reason: String {
        case phoneNetwork = "phone_network", computerNetwork = "computer_network", computerSlept = "computer_slept"
        case computerVPN = "computer_vpn", full, person = "by_person"
    }

    let app: String
    let name: String
    /// One run, from a tap on Start to its end.
    let id: String
    let phase: Phase
    let reason: Reason?
    let way: Way
    /// It brings one short chat, to see that it works.
    let first: Bool
    /// The chat it was started for.
    let chat: String
    let received: Int
    /// What is free on the computer. Only while a page asks.
    let room: Int?
    let filled: Int
    /// More of the chats that came is still being read over there.
    let goesOn: Bool
    let answered: Bool
    /// The start that didn’t begin.
    let refused: String
    /// Its page was closed on this device, or the offer was put off.
    let seen: Bool
    let canStart: Bool
    /// The person chooses the first chat here, not in the other app.
    let needsChat: Bool
    let contactsLoading: Bool
    let contactsSince: Int
    let server: Bool
    let ways: [Way]
    /// The app on this phone.
    let door: URL?
    /// Its own words: what to do in it, what to look at when nothing shows up there, and how its page on the computer is opened.
    let steps: [String]
    let help: [String]
    let page: String

    init?(_ row: JSON) {
        guard !row.text("app_id").isEmpty else { return nil }
        func number(_ key: String) -> Int? { (row[key] as? NSNumber).map { max(0,$0.intValue) } }
        func lines(_ key: String) -> [String] { (row[key] as? [String] ?? []).filter { !$0.isEmpty } }
        app = row.text("app_id")
        name = row.text("app_name")
        id = row.text("id")
        phase = Phase(rawValue:row.text("state")) ?? .none
        reason = Reason(rawValue:row.text("reason"))
        way = Way(rawValue:row.text("way")) ?? .wifi
        first = row.flag("first")
        chat = row.text("conversation_id")
        received = number("received_bytes") ?? 0
        room = number("room_bytes")
        filled = number("chats_filled") ?? 0
        goesOn = ((row.object("older")["chats_open"] as? NSNumber)?.intValue ?? 0) > 0
        answered = row.flag("answered")
        refused = row.object("refused").text("id")
        seen = row.flag("seen")
        canStart = row.flag("can_start")
        needsChat = row.flag("needs_chat")
        contactsLoading = row.text("contacts") == "loading"
        contactsSince = number("contacts_since_ms") ?? 0
        server = row.text("place") == "server"
        ways = lines("ways").compactMap(Way.init)
        door = Need.door(row.text("open"))
        steps = lines("steps")
        help = lines("help")
        page = row.text("page")
    }

    /// One short chat comes first. Once that is done, or the others were begun, it is about the others.
    var nextIsFirst: Bool { first && phase != .done }
    /// There is something to look at, or to answer.
    var open: Bool { phase != .none && !seen }
    var place: String { server ? "your server" : "your computer" }
    var Place: String { server ? "Your server" : "Your computer" }

    static func size(_ bytes: Int) -> String {
        bytes < 1_000_000_000 ? "\(bytes / 1_000_000) MB" :
            bytes < 10_000_000_000 ? String(format:bytes % 1_000_000_000 < 100_000_000 ? "%.0f GB" : "%.1f GB",locale:Locale(identifier:"en_US_POSIX"),floor(Double(bytes) / 1e8) / 10) : "\(bytes / 1_000_000_000) GB"
    }
}

/// One thing that has to be right before it starts, in the order of the list.
struct OlderCheck: Equatable, Identifiable {
    enum State: String { case ok, looking, missing }
    let id: String
    let state: State
    let free: Int
    let needed: Int
    /// What the code for the other phone opens.
    let page: String

    init?(_ row: JSON) {
        guard let state = State(rawValue:row.text("state")), !row.text("check").isEmpty else { return nil }
        id = row.text("check")
        self.state = state
        free = (row["free_bytes"] as? NSNumber)?.intValue ?? 0
        needed = (row["needed_bytes"] as? NSNumber)?.intValue ?? 0
        page = row.text("other_phone_page")
    }
}

/// Where the page begins: with an app, or with an empty chat, which is then brought first.
struct OlderStart: Identifiable, Equatable {
    let app: String
    var chat = ""
    var id: String { app + "|" + chat }
}

/// The runs that copy from this very phone. The others were begun on another device.
enum OlderRuns {
    private static let key = "olderMessagesFromHere"
    static func begin(_ run: String) {
        UserDefaults.standard.set(Array(((UserDefaults.standard.stringArray(forKey:key) ?? []) + [run]).suffix(20)),forKey:key)
    }
    static func isHere(_ run: String) -> Bool { !run.isEmpty && (UserDefaults.standard.stringArray(forKey:key) ?? []).contains(run) }
}

extension Friends {
    /// Nil where the app doesn’t offer it.
    func older(_ app: String) -> OlderImport? {
        guard ready, !app.isEmpty else { return nil }
        return list.rows("history_import").first { $0.text("app_id") == app }.flatMap(OlderImport.init)
    }

    func seenOlder(_ app: String, _ run: String = "") {
        call("import_seen",run.isEmpty ? ["app_id":app] : ["app_id":app,"import_id":run],showResultMessage:false,failure:{ _ in }) { _ in }
    }
}
