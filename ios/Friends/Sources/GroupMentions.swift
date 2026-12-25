import SwiftUI

/// Who can be mentioned in one of the person’s own groups. Only a very large one has more members than come with it.
final class GroupPeople: ObservableObject {
    @Published private var rest = [JSON]()
    private var loading = false

    func load(_ chat: JSON, core: Friends) {
        guard !loading, chat.flag("has_more_members"), let group = GroupChat.rawID(chat.text("conversation_id")) else { return }
        loading = true
        page(group,from:chat.rows("members").count,[],core)
    }

    private func page(_ group: String, from offset: Int, _ found: [JSON], _ core: Friends) {
        core.call("group_members",["group_id":group,"offset":offset],showResultMessage:false,failure:{ [weak self] _ in self?.loading = false }) { [weak self] reply in
            guard let self else { return }
            let next = reply.rows("members")
            let all = found + next
            if reply.flag("has_more_members") && !next.isEmpty { page(group,from:offset + next.count,all,core); return }
            rest = all
            loading = false
        }
    }

    /// As the list of names shows them. `mark` is how somebody who is no friend stands above their messages.
    func people(_ chat: JSON, contacts: [JSON]) -> [JSON] {
        let faces = Dictionary(contacts.map { ($0.text("conversation_id"),$0.object("avatar")) },uniquingKeysWith:{ first,_ in first })
        var seen = Set<String>()
        return (chat.rows("members") + rest).compactMap { member in
            let id = member.text("conversation_id"), alias = member.text("alias")
            guard !member.flag("self"), !member.flag("left"), member.flag("joined"), !id.isEmpty, seen.insert(id).inserted else { return nil }
            let name = alias.nonempty ?? member.text("name")
            return ["id":id,"name":name,"mark":alias.isEmpty ? "" : member.text("name"),
                    "avatar":faces[id] ?? ["initials":String(name.prefix(1)).uppercased()]]
        }
    }
}
