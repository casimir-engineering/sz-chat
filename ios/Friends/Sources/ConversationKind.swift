import Foundation

/// Every conversation is opened, listed, searched and written to by its ID. These are the few places where the kind matters.
enum LinkedChat {
    static func isRef(_ id: String) -> Bool { id.hasPrefix("app:") }

    /// The app a chat belongs to, as a row or an open conversation names it.
    static func inApp(_ id: String, _ app: String) -> Bool { id.hasPrefix("app:\(app):") }
}

extension LinkedChat {
    /// Rows that can be muted and marked as read: linked chats, and those with a friend.
    static func quiets(_ row: JSON) -> Bool {
        let id = row.text("conversation_id")
        if isRef(id) { return true }
        return GroupChat.rawID(id) == nil && id != "you" && !id.hasPrefix("request:") && !row.flag("blocked") &&
            row.text("request_direction").isEmpty && row.object("waiting").text("kind") != "request"
    }
}

/// What can be done in one conversation. A control for anything else isn’t shown.
struct ChatFeatures: Equatable {
    let photo: Bool
    let file: Bool
    let voice: Bool
    let quote: Bool
    let members: Bool
    let mention: Bool
    let react: Bool
    /// Messages have a route and hops only between Friends.
    let info: Bool
    let contact: Bool
    /// The title of a chat of two opens the other person's profile.
    let person: Bool
    /// The title of a group whose people aren’t listed opens what else there is.
    let group: Bool
    let deleteMessage: Bool
    var attach: Bool { photo || file }

    init(_ chat: JSON, id: String) {
        let linked = LinkedChat.isRef(id)
        let direct = !linked && GroupChat.rawID(id) == nil
        let offered = Set(chat["features"] as? [String] ?? [])
        photo = linked ? offered.contains("photo") : direct
        file = linked ? offered.contains("file") : direct
        voice = linked ? offered.contains("voice") : direct
        quote = !linked || offered.contains("quote")
        members = linked ? offered.contains("members") && chat.flag("group") : !direct
        mention = linked && offered.contains("mention") && chat.flag("group")
        react = offered.contains("react")
        info = !linked
        contact = direct && id != "you" && !id.hasPrefix("request:")
        person = linked && !chat.flag("group")
        group = linked && chat.flag("group") && chat["features"] != nil
        deleteMessage = linked || (contact && chat.object("request").isEmpty)
    }
}
