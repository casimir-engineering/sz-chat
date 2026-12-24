import Foundation

/// Every conversation is opened, listed, searched and written to by its ID. These are the few places where the kind matters.
enum LinkedChat {
    static func isRef(_ id: String) -> Bool { id.hasPrefix("app:") }

    /// The app a chat belongs to, as a row or an open conversation names it.
    static func inApp(_ id: String, _ app: String) -> Bool { id.hasPrefix("app:\(app):") }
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
        react = linked && offered.contains("react")
        info = !linked
        contact = direct && id != "you" && !id.hasPrefix("request:")
        deleteMessage = linked
    }
}
