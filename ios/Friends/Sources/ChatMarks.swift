import SwiftUI

// What this device keeps of the chat list itself: the order of the pins and the chats marked as unread.

extension ChatState {
    /// Pinned ones in the person’s order. Those that were pinned before there was one follow in the order given.
    func arranged(_ ids: [String]) -> [String] {
        let rank = Dictionary((pinOrder ?? []).enumerated().map { ($0.element,$0.offset) }) { first,_ in first }
        return ids.enumerated().sorted { a,b in
            let x = rank[a.element] ?? .max, y = rank[b.element] ?? .max
            return x == y ? a.offset < b.offset : x < y
        }.map(\.element)
    }

    mutating func pin(_ id: String, _ on: Bool) {
        guard pinned.contains(id) != on else { return }
        if on {
            archived.remove(id)
            pinned.insert(id)
            pinOrder = [id] + (pinOrder ?? []).filter { $0 != id }
        } else {
            pinned.remove(id)
            pinOrder?.removeAll { $0 == id }
        }
    }

    /// `now` are the pins of one list in their new order. The others keep their places between them.
    mutating func movePins(_ now: [String]) {
        let moved = Set(now)
        let known = arranged((pinOrder ?? []).filter(pinned.contains))
        var next = now[...]
        var order = known.map { moved.contains($0) ? next.popFirst() ?? $0 : $0 }
        order += next
        pinOrder = order
    }

    mutating func archive(_ id: String, _ on: Bool) { if archived.contains(id) != on { toggleArchive(id) } }

    func markedUnread(_ id: String) -> Bool { unread?.contains(id) == true }

    mutating func markUnread(_ id: String, _ on: Bool) {
        var all = unread ?? []
        if on { all.insert(id) } else { all.remove(id) }
        unread = all.isEmpty ? nil : all
    }
}

extension Friends {
    /// Its messages are on screen, or were marked as read.
    func unmark(_ id: String) { if local.markedUnread(id) { edit { $0.markUnread(id,false) } } }

    func markRead(_ row: JSON) {
        let id = row.text("conversation_id")
        unmark(id)
        guard (row["unread_count"] as? Int ?? 0) > 0 else { return }
        PrivateNotifications.shared.clear(id)
        if let group = GroupChat.rawID(id) {
            let last = row.text("latest_history_id")
            guard !last.isEmpty else { return }
            call("mark_group_read",["group_id":group,"through_history_id":last],showResultMessage:false,failure:{ _ in
                self.notice = "Couldn’t mark this chat as read. Try again."
            },done:nil)
        } else { call("mark_read",["conversation_id":id]) }
    }

    /// Into the archive or out of it, with the way back.
    func archive(_ ids: [String], _ on: Bool) {
        let pinned = ids.filter(local.pinned.contains)
        edit { state in for id in ids { state.archive(id,on) } }
        let one = ids.count == 1
        ListNotes.shared.change = FolderChange(words:on ? (one ? "Chat archived" : "\(ids.count) chats archived")
            : (one ? "Chat taken out of the archive" : "\(ids.count) chats taken out of the archive")) { state in
            for id in ids { state.archive(id,!on) }
            // Where it was among the pins is still known.
            state.pinned.formUnion(pinned)
        }
    }
}
