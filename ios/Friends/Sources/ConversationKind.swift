import Foundation

/// Every conversation is opened, listed, searched and written to by its ID. These are the few places where the kind matters.
enum LinkedChat {
    static func isRef(_ id: String) -> Bool { id.hasPrefix("app:") }

    /// The app a chat belongs to, as a row or an open conversation names it.
    static func inApp(_ id: String, _ app: String) -> Bool { id.hasPrefix("app:\(app):") }
}

extension LinkedChat {
    /// Chats that aren’t between friends: those of linked apps, and channels.
    static func outside(_ id: String) -> Bool { isRef(id) || ChannelChat.isRef(id) }

    /// Rows that are marked as read by the ID of their chat: linked chats, channels, and those with a friend. They can also be muted.
    static func quiets(_ row: JSON) -> Bool {
        let id = row.text("conversation_id")
        if outside(id) { return true }
        return GroupChat.rawID(id) == nil && id != "you" && !id.hasPrefix("request:") && !row.flag("blocked") &&
            row.text("request_direction").isEmpty && row.object("waiting").text("kind") != "request"
    }
}

/// What can be done in one conversation. A control for anything else isn’t shown.
struct ChatFeatures: Hashable {
    let photo: Bool
    let file: Bool
    /// The person’s own stickers can be sent. Where they arrive as pictures too.
    let sticker: Bool
    let voice: Bool
    let quote: Bool
    let members: Bool
    let mention: Bool
    let react: Bool
    let localReactions: Bool
    let channel: Bool

    func canReact(_ item: JSON) -> Bool {
        guard react, !item.text("item_id").isEmpty, ["message","transfer"].contains(item.text("kind")) else { return false }
        if channel { return ChannelChat.markable(item) }
        return item["history_id"] == nil || !item.text("history_id").isEmpty
    }
    /// What one can react with. Some apps know only a few. Nil: any emoji.
    let reactions: [String]?
    /// Messages have a route and hops only between Friends.
    let info: Bool
    let contact: Bool
    /// The other side may see that something is being written. The library tells only those who can.
    let typing: Bool
    /// The title of a chat of two opens the other person's profile.
    let person: Bool
    /// The title of a group whose people aren’t listed opens what else there is.
    let group: Bool
    let deleteMessage: Bool
    /// Items can be marked as done.
    let mark: Bool
    /// Bold words and the like arrive as such. Elsewhere the other person would read the signs.
    let styles: Bool
    /// Whether || hides words. Not in a linked app that has styles but nothing hidden: there it is what somebody typed.
    let hides: Bool
    /// Messages can be translated. Some linked apps don’t want that.
    let translates: Bool
    var attach: Bool { photo || file }

    init(_ chat: JSON, id: String) {
        channel = ChannelChat.isRef(id)
        let linked = channel || LinkedChat.isRef(id)
        let direct = !linked && GroupChat.rawID(id) == nil
        let offered = Set(chat["features"] as? [String] ?? [])
        photo = direct || offered.contains("photo")
        file = direct || offered.contains("file")
        sticker = !channel && (direct ? !id.hasPrefix("request:") : offered.contains("photo") || linked && offered.contains("sticker"))
        voice = direct || offered.contains("voice")
        quote = !linked || offered.contains("quote")
        members = linked ? offered.contains("members") && chat.flag("group") : !direct
        mention = !direct && offered.contains("mention") && (!linked || chat.flag("group"))
        let few = (chat["reaction_choices"] as? [String] ?? []).filter { !$0.isEmpty && $0.count <= 4 }
        localReactions = chat.flag("reactions_local")
        reactions = localReactions ? nil : !few.isEmpty ? few : chat.text("reaction_choices") == "any" || !linked ? nil : Reactions.usual
        react = offered.contains("react") || localReactions
        info = !linked
        contact = direct && id != "you" && !id.hasPrefix("request:")
        styles = !linked || channel || offered.contains("format")
        hides = !LinkedChat.isRef(id) || !offered.contains("format") || offered.contains("hide")
        translates = !linked || chat.object("app")["ai"] as? Bool != false
        typing = contact || linked && !channel
        person = linked && !chat.flag("group")
        group = linked && chat.flag("group") && (channel || chat["features"] != nil)
        mark = chat.object("channel").flag("can_mark")
        deleteMessage = linked || (contact && chat.object("request").isEmpty)
    }
}
