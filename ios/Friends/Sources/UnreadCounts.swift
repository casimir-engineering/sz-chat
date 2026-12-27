import SwiftUI

/// What is new in several chats: in those that notify, and in the muted ones.
struct UnreadCounts {
    var loud = 0, quiet = 0

    /// A chat that is only marked as unread counts as one, where `marks` is on.
    init(_ chats: [JSON] = [], marks: Bool = false) {
        for chat in chats {
            let new = max(0,chat["unread_count"] as? Int ?? 0)
            let count = new == 0 && marks && chat.flag("unread") ? 1 : new
            if chat.flag("muted") { quiet += count } else { loud += count }
        }
    }

    var loudWords: String { loud == 1 ? "1 unread message" : "\(loud) unread messages" }
    var quietWords: String { quiet == 1 ? "1 unread message in a muted chat" : "\(quiet) unread messages in muted chats" }
    var words: [String] { (loud > 0 ? [loudWords] : []) + (quiet > 0 ? [quietWords] : []) }
}

/// Blue for what notifies, gray for what is muted.
struct UnreadBadges: View {
    let counts: UnreadCounts
    var body: some View {
        if counts.loud > 0 || counts.quiet > 0 {
            HStack(spacing:6) {
                UnreadBadge(count:counts.loud,words:counts.loudWords)
                UnreadBadge(count:counts.quiet,quiet:true,words:counts.quietWords)
            }
        }
    }
}

extension Friends {
    /// For an app's tab: its own chats, and the person's own ones in the folders there. Those show nowhere else.
    func unread(in app: LinkedApp) -> UnreadCounts {
        let own = placesFolders ? topFolders(app.id).reduce(into:Set<String>()) { $0.formUnion($1.all) } : []
        // Both numbers from the rows, so that muting moves a chat from one to the other at once. Every unread chat is among them.
        return UnreadCounts((groupRows + chatRows + linkedRows).filter {
            let id = $0.text("conversation_id")
            return (LinkedChat.isRef(id) ? LinkedChat.inApp(id,app.id) : own.contains(id)) && !local.archived.contains(id)
        },marks:false)
    }
}

extension Friends {
    /// For Chats and the app’s icon. Friend requests count, muted and archived chats don’t.
    var unreadNumber: Int {
        (groupRows + chatRows + linkedRows).reduce(0) { sum,row in
            let id = row.text("conversation_id")
            guard !row.flag("muted"), !row.flag("chat_deleted"), !local.archived.contains(id) else { return sum }
            let count = row["unread_count"] as? Int ?? 0
            return sum + (count > 0 ? count : row.flag("unread") || local.markedUnread(id) || row.text("request_direction") == "incoming" ? 1 : 0)
        }
    }
}
