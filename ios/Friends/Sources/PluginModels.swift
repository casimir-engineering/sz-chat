import Foundation

/// App IDs are opaque and scoped to the current profile.
struct LinkedApp: Identifiable, Equatable {
    let id: String
    let peer: String
    let source: String
    let name: String
    let linked: Bool
    let unread: Int
    let count: Int
    let icon: String
    /// The icon is one the person chose.
    let ownIcon: Bool
    /// What the person’s own QR code in that app says: others scan it there to add them. Never shown as text, opened or passed on.
    let code: String
    /// How somebody new can be looked for there. Nil: not from here.
    let adding: ContactWays?
    /// It wants no translation, no voice to text and no Assistant in its chats.
    let leftAlone: Bool

    init?(_ row: JSON) {
        id = row.text("app_id")
        peer = row.text("peer_id")
        source = row.text("source")
        name = row.text("name").isEmpty ? source : row.text("name")
        guard !id.isEmpty, !peer.isEmpty, !source.isEmpty, let enabled = row["linked"] as? Bool else { return nil }
        linked = enabled
        unread = max(0,row["unread"] as? Int ?? 0)
        count = max(0,row["thread_count"] as? Int ?? 0)
        icon = row.text("icon")
        ownIcon = row.flag("own_icon")
        code = row.text("contact_code")
        adding = ContactWays(row.object("add_contact"))
        leftAlone = row["ai"] as? Bool == false
    }

    static func directory(_ reply: JSON) -> [LinkedApp]? {
        guard let rows = reply["apps"] as? [JSON] else { return nil }
        let apps = rows.compactMap(LinkedApp.init)
        guard apps.count == rows.count, Set(apps.map(\.id)).count == rows.count else { return nil }
        return apps
    }
}

/// The code an app shows to be connected. Anything not exactly in this form is refused.
struct AppCode: Equatable {
    let friendsID: String
    let source: String
    let name: String
    let secret: String
    let key: String
    let relay: String?
    let direct: String?
    let endpoint: String?

    init?(_ text: String) {
        let prefix = "szchat://connect?"
        guard text.hasPrefix(prefix) else { return nil }
        var fields = [String:String]()
        for part in text.dropFirst(prefix.count).split(separator:"&",omittingEmptySubsequences:false) {
            let pair = part.split(separator:"=",maxSplits:1,omittingEmptySubsequences:false)
            guard pair.count == 2, let value = String(pair[1]).removingPercentEncoding,
                  fields.updateValue(value,forKey:String(pair[0])) == nil else { return nil }
        }
        guard Set(fields.keys).isSubset(of:["v","id","source","name","code","key","relay","direct","endpoint"]), fields["v"] == "1", let id = fields["id"].flatMap(FriendsID.bundled.code),
              let source = fields["source"], let name = fields["name"], let secret = fields["code"], let key = fields["key"],
              key.range(of:#"\A[A-Za-z0-9._~:=+/-]{16,256}\z"#,options:.regularExpression) != nil,
              fields["relay"].map(Self.isRelay) ?? true, fields["direct"].map(Self.isDirect) ?? true,
              fields["endpoint"].map({ $0.range(of:#"\A[A-Za-z0-9_-]{43}\z"#,options:.regularExpression) != nil })
                ?? (fields["relay"] == nil && fields["direct"] == nil),
              source.range(of:#"\A[A-Za-z0-9][A-Za-z0-9._-]{0,127}\z"#,options:.regularExpression) != nil,
              secret.range(of:#"\A[0-9a-f]{32}\z"#,options:.regularExpression) != nil,
              (1...80).contains(name.unicodeScalars.count),
              !name.trimmingCharacters(in:.whitespacesAndNewlines).isEmpty,
              !name.unicodeScalars.contains(where:{
                  $0.properties.generalCategory == .control || (0x2028...0x202e).contains($0.value) ||
                      (0x2066...0x2069).contains($0.value)
              }) else { return nil }
        friendsID = id
        self.source = source
        self.name = name
        self.secret = secret
        self.key = key
        relay = fields["relay"]
        direct = fields["direct"]
        endpoint = fields["endpoint"]
    }

    private static func isRelay(_ text: String) -> Bool {
        text.count <= 200 && text.hasPrefix("https://") && !text.contains(where:\.isWhitespace) &&
            URL(string:text)?.host()?.isEmpty == false
    }

    private static func isDirect(_ text: String) -> Bool {
        let addresses = text.split(separator:",",omittingEmptySubsequences:false)
        return text.count <= 400 && addresses.count <= 6 && addresses.allSatisfy {
            $0.range(of:#"\A([0-9]{1,3}(\.[0-9]{1,3}){3}|\[[0-9A-Fa-f:.]{2,45}\]):[0-9]{1,5}\z"#,options:.regularExpression) != nil
        }
    }

    var fields: JSON {
        var fields: JSON = ["friends_id":friendsID, "source":source, "name":name, "code":secret, "key":key]
        if let relay { fields["relay"] = relay }
        if let direct { fields["direct"] = direct.components(separatedBy:",") }
        if let endpoint { fields["endpoint"] = endpoint }
        return fields
    }
}

/// What the reader's QR code says. The library reads it again and keeps the key.
struct ChannelCode: Equatable {
    let link: String
    let name: String

    init?(_ text: String) {
        let prefix = "szchat://channel?"
        guard text.utf8.count <= 2048, text.hasPrefix(prefix) else { return nil }
        var fields = [String:String]()
        for part in text.dropFirst(prefix.count).split(separator:"&",omittingEmptySubsequences:false) {
            let pair = part.split(separator:"=",maxSplits:1,omittingEmptySubsequences:false)
            guard pair.count == 2, let value = String(pair[1]).removingPercentEncoding,
                  fields.updateValue(value,forKey:String(pair[0])) == nil else { return nil }
        }
        guard Set(fields.keys) == ["v","host","name","key"], fields["v"] == "1",
              let host = fields["host"].flatMap(URLComponents.init(string:)), host.scheme == "https",
              host.host?.isEmpty == false, host.path.isEmpty, host.query == nil, host.fragment == nil, host.user == nil,
              fields["key"]?.range(of:#"\A[A-Za-z0-9_-]{42}[AEIMQUYcgkosw048]\z"#,options:.regularExpression) != nil,
              let name = fields["name"], (1...64).contains(name.unicodeScalars.count),
              name.trimmingCharacters(in:.whitespacesAndNewlines) == name,
              !name.unicodeScalars.contains(where:{
                  $0.properties.generalCategory == .control || [0x200e,0x200f,0xfeff].contains($0.value) ||
                      (0x2028...0x202e).contains($0.value) || (0x2066...0x2069).contains($0.value)
              }) else { return nil }
        link = text
        self.name = name
    }
}

enum ScanCode: Equatable {
    case app(AppCode), channel(ChannelCode), friend(String), link(URL), unknown(String)

    init(_ text: String) {
        if let app = AppCode(text) { self = .app(app) }
        else if let channel = ChannelCode(text) { self = .channel(channel) }
        else if let id = FriendsID.bundled.code(text) { self = .friend(id) }
        else if !text.contains(where:\.isWhitespace), let url = URL(string:text),
                url.scheme?.lowercased() == "https", url.host()?.isEmpty == false { self = .link(url) }
        else { self = .unknown(text) }
    }
}

struct AppConnection: Identifiable, Equatable {
    enum Status: String { case requested, accepted, connected, refused, expired }
    let source: String
    let name: String
    let status: Status
    var peer = ""
    var app = ""
    /// The same app can come from two computers.
    var id: String { source + "|" + peer }
    var pending: Bool { status == .requested || status == .accepted }
    var ended: Bool { status == .refused || status == .expired }

    init(_ code: AppCode) {
        source = code.source
        name = code.name
        status = .requested
    }

    init?(_ row: JSON) {
        guard !row.text("source").isEmpty, let status = Status(rawValue:row.text("status")) else { return nil }
        source = row.text("source")
        name = row.text("name").isEmpty ? source : row.text("name")
        self.status = status
        peer = row.text("peer_id")
        app = row.text("app_id")
    }
}

/// The labels the library gives ordinary chats: "14:32", "Yesterday", "Thursday", "3 Oct", "3 Oct 2025".
enum ChatTime {
    private static func format(_ date: Date, _ pattern: String) -> String {
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier:"en_US_POSIX")
        formatter.dateFormat = pattern
        return formatter.string(from:date)
    }
    private static func date(_ ms: Int) -> Date { Date(timeIntervalSince1970:Double(ms)/1000) }

    static func clock(_ ms: Int) -> String { ms > 0 ? format(date(ms),"HH:mm") : "" }

    static func day(_ ms: Int, now: Date = Date()) -> String {
        guard ms > 0 else { return "" }
        let calendar = Calendar(identifier:.gregorian)
        let date = date(ms)
        switch calendar.dateComponents([.day],from:calendar.startOfDay(for:date),to:calendar.startOfDay(for:now)).day ?? 0 {
        case 0: return "Today"
        case 1: return "Yesterday"
        case 2...6: return format(date,"EEEE")
        default: return format(date,calendar.isDate(date,equalTo:now,toGranularity:.year) ? "d MMM" : "d MMM yyyy")
        }
    }

    /// In a sentence: “10:30”, “yesterday 10:30”, “Monday 10:30”.
    static func moment(_ ms: Int) -> String {
        let label = day(ms)
        return label == "Today" ? clock(ms) : (label == "Yesterday" ? "yesterday" : label) + " " + clock(ms)
    }

    static func list(_ ms: Int) -> String {
        let label = day(ms)
        return label == "Today" ? clock(ms) : label
    }
}
