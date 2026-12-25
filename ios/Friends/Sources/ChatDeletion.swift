import SwiftUI

/// Asks before these chats go, and then deletes them.
struct ChatDeletion: ViewModifier {
    @Binding var rows: [JSON]
    var done: () -> Void = {}
    @EnvironmentObject private var core: Friends
    @State private var under = false

    /// A request is answered or withdrawn instead.
    static func can(_ row: JSON, _ core: Friends) -> Bool {
        let id = row.text("conversation_id")
        if LinkedChat.outside(id) { return true }
        if GroupChat.rawID(id) != nil { return (row["features"] as? [String] ?? []).contains("delete") }
        return core.deletesChats && id != "you" && !id.isEmpty && !id.hasPrefix("request:") && !row.flag("blocked")
            && row.text("request_direction").isEmpty && row.object("waiting").isEmpty
    }

    func body(content: Content) -> some View {
        content.alert(title(rows),isPresented:Binding(get:{ !rows.isEmpty },set:{ if !$0 { rows = [] } }),presenting:rows.isEmpty ? nil : rows) { rows in
            Button("Delete",role:.destructive) { delete(rows) }
            Button("Cancel",role:.cancel) {}
        } message: { Text(verbatim:note($0)) }
            .onChange(of:core.ready) { _,ready in
                // No answers come any more, so which ones are gone isn’t known.
                guard !ready, under else { return }
                under = false
                if core.notice == nil { core.notice = "Couldn’t finish deleting. Check your chats and try again." }
                done()
            }
    }

    private func delete(_ rows: [JSON]) {
        var left = rows.count, failed = 0
        under = true
        var said: String?
        func ended() {
            left -= 1
            guard left == 0 else { return }
            under = false
            if failed < rows.count { done() }
            guard failed > 0 else { return }
            core.notice = rows.count == 1 ? said ?? "Couldn’t delete this chat. Try again."
                : failed == 1 ? "Couldn’t delete one chat. Try again." : "Couldn’t delete \(failed) chats. Try again."
        }
        for row in rows {
            let id = row.text("conversation_id")
            let channel = ChannelChat.isRef(id)
            core.call(channel ? "channel_remove" : "delete_history",channel ? ["channel_id":ChannelChat.raw(id)] : ["conversation_id":id],
                      showResultMessage:false,failure:{ error in
                failed += 1
                if ["not_allowed","stale","group_needs_update"].contains(error.text("code")) { said = error.text("message").nonempty }
                ended()
            }) { _ in
                core.edit { $0.forget(id) }
                PastedPicture.forget(id,account:core.folderAccount)
                VoiceTake.forget(id,account:core.folderAccount)
                ended()
            }
        }
    }

    private func isGroup(_ row: JSON) -> Bool { GroupChat.rawID(row.text("conversation_id")) != nil || row.flag("group") }

    private func title(_ rows: [JSON]) -> String {
        guard let row = rows.first else { return "" }
        if rows.count > 1 { return "Delete \(rows.count) chats?" }
        return isGroup(row) ? "Delete the chat “\(row.text("title"))”?" : "Delete your chat with \(row.text("title"))?"
    }

    private func note(_ rows: [JSON]) -> String {
        if rows.count == 1, let row = rows.first { return note(row) }
        let channels = rows.filter { ChannelChat.isRef($0.text("conversation_id")) }.count
        let chats = rows.filter { !ChannelChat.isRef($0.text("conversation_id")) }
        let friends = chats.contains { !LinkedChat.isRef($0.text("conversation_id")) && !isGroup($0) }
        let groups = chats.contains { GroupChat.rawID($0.text("conversation_id")) != nil && $0.text("group_state") == "active" }
        var parts = [String]()
        if !chats.isEmpty {
            parts.append("The messages are deleted on your devices. The others keep their copies." +
                (friends ? " Anything still waiting to go to a friend won’t be sent." : ""))
            parts.append(friends && groups ? "Your friends stay in your contacts, and you stay in the groups."
                : friends ? "Your friends stay in your contacts." : groups ? "You stay in the groups."
                : "They come back when somebody writes.")
        }
        if channels > 0 { parts.append(channels == 1 ? "The channel is removed from your chats." : "The channels are removed from your chats.") }
        return parts.joined(separator:"\n\n")
    }

    private func note(_ row: JSON) -> String {
        let id = row.text("conversation_id")
        if LinkedChat.isRef(id) {
            return core.deletesChats ? "The messages are deleted on your devices. The others keep their copies.\n\nIt comes back when somebody writes."
                : "The messages are deleted on this device. It stays in \(row.object("app").text("name")) and comes back here when somebody writes."
        }
        if GroupChat.rawID(id) != nil {
            let member = core.deletesChats && row.text("group_state") == "active"
            return "The messages are deleted on your devices. The others keep their copies." +
                (member ? "\n\nYou stay in the group, and the chat comes back when somebody writes." : "")
        }
        let name = row.text("title")
        return "The messages are deleted on your devices. \(name) keeps their copy, and anything you sent that is still waiting to go won’t be sent.\n\n\(name) stays in your contacts."
    }
}
