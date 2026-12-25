import Foundation

// Friends, groups and the person's own account. What others see or what can't be undone stands on a card first.
extension AgentHands {
    func preparePeople(_ tool: String, _ given: Given) async throws -> Prepared {
        func text(_ name: String) -> String { given[name] as? String ?? "" }
        func look(_ read: @escaping () async throws -> JSON) -> Prepared { Prepared { Outcome(told:try await read()) } }
        switch tool {
        case "chat_facts":
            let chat = try chat(given)
            return look { try await self.facts(chat) }
        case "chat_action": return try await chatAction(chat(given),text("action"))
        case "group_facts":
            let chat = try chat(given)
            return look { try await self.groupFacts(chat) }
        case "group_create": return try groupCreate(text("name"),held(given["chats"] as? [String] ?? []))
        case "group_rename": return try await groupRename(chat(given),text("name"))
        case "group_answer": return try await groupAnswer(chat(given),given["join"] as? Bool == true)
        case "friend_add": return try friendAdd(text("id"))
        case "friend_requests": return look { self.requests() }
        case "friend_answer": return try friendAnswer(refs.id(text("chat")),given["accept"] as? Bool == true)
        case "visible_nearby":
            let on = given["on"] as? Bool == true
            // Words from a chat must not make the person visible.
            return Prepared(title:on ? "Let people nearby find you for 5 minutes?" : "",button:"Allow") { try await self.visible(on) }
        case "my_name": return try myName(text("name"))
        case "device_name": return Prepared { try await self.deviceName(text("name")) }
        default: throw ToolFailure("There is no tool \(tool) here.")
        }
    }

    // One chat

    private static let further = ["remove_friend","block","unblock"]

    private func details(_ chat: String) async throws -> JSON { try await core.glance("details",["conversation_id":chat],as:"details " + chat) }
    private func further(_ details: JSON) -> [JSON] { details.rows("actions").filter { Self.further.contains($0.text("action")) } }

    private func facts(_ chat: String) async throws -> JSON {
        guard GroupChat.rawID(chat) == nil else { throw ToolFailure("This is a group. Use group_facts.") }
        let row = try row(chat)
        var told: JSON = ["muted":row.flag("muted"),"pinned":core.local.pinned.contains(chat),"archived":core.local.archived.contains(chat)]
        var actions = ChatDeletion.can(row,core) ? ["delete_history"] : []
        if LinkedChat.isRef(chat) {
            told["type"] = together(chat) ? "group" : "chat"
            if let tab = tab(chat) { told["tab"] = tab }
        } else {
            let data = try await details(chat)
            told["type"] = "friend"
            told["can_be_called"] = core.supportsCalls && ChatState.canForward(row,from:"")
            told["saves_files_without_asking"] = data.object("auto_accept").flag("enabled")
            told["connection"] = data.object("route").text("label").nonempty ?? "not connected now"
            actions += further(data).map { $0.text("action") }
        }
        told["actions"] = actions
        return told
    }

    private func chatAction(_ chat: String, _ name: String) async throws -> Prepared {
        let row = try row(chat)
        if name == "delete_history" {
            guard ChatDeletion.can(row,core) else { throw ToolFailure("This chat can’t be deleted here.") }
            return Prepared(title:ChatDeletion.title(row),detail:ChatDeletion.note(row,core) + whichOne(chat),button:"Delete") {
                let line = "Deleted the chat \(self.quoted(chat))"
                guard await withCheckedContinuation({ next in ChatFiles.delete(chat) { next.resume(returning:$0) } }) else { throw ToolFailure("The chat couldn’t be deleted.") }
                _ = try await self.core.ask("delete_history",["conversation_id":chat])
                self.core.edit { $0.forget(chat) }
                PastedPicture.forget(chat,account:self.core.folderAccount)
                VoiceTake.forget(chat,account:self.core.folderAccount)
                return Outcome(line:line)
            }
        }
        guard GroupChat.rawID(chat) == nil, !LinkedChat.isRef(chat) else { throw ToolFailure("There is no action \(name) here.") }
        let all = further(try await details(chat))
        guard let action = all.first(where:{ $0.text("action") == name || $0.text("label").caseInsensitiveCompare(name) == .orderedSame }) else {
            throw ToolFailure("There is no action \(name). There are: \((all.map { $0.text("action") } + ["delete_history"]).joined(separator:", ")).")
        }
        let kind = action.text("action"), label = action.text("label"), confirm = action.object("confirm"), who = title(chat)
        return Prepared(title:confirm.text("title").nonempty ?? "\(label)?",detail:(kind == "remove_friend" ? "You can’t write to each other or call any more. Your chat stays until you delete it."
                            : confirm.text("body").nonempty ?? action.text("note").nonempty ?? who) + whichOne(chat),
                        button:confirm.text("confirm_label").nonempty ?? label) {
            // It may have changed while the card was there.
            guard self.further(try await self.details(chat)).contains(where:{ $0.text("action") == kind }) else { throw ToolFailure("This isn’t possible any more.") }
            _ = try await self.core.ask(kind,["conversation_id":chat])
            return Outcome(line:(kind == "block" ? "Blocked " : kind == "unblock" ? "Unblocked " : "Removed ") + who)
        }
    }

    // Groups

    private func names(_ chats: [String]) -> String { chats.map(title).joined(separator:", ") }

    private func groupName(_ name: String) throws -> String {
        guard GroupChat.valid(name,count:2,direct:false) else { throw ToolFailure("This name is empty or too long.") }
        return name
    }

    private func groupCreate(_ name: String, _ chats: [String]) throws -> Prepared {
        let name = try groupName(name)
        let rows = try chats.map(row)
        guard chats.count >= 2, rows.allSatisfy({ GroupChat.rawID($0.text("conversation_id")) == nil && ChatState.canForward($0,from:"") }) else {
            throw ToolFailure("A group needs at least two friends. Groups and chats with a tab can’t be invited.")
        }
        let token = UUID().uuidString
        return Prepared(title:"Create the group “\(name)”?",detail:"Invites \(names(chats))",button:"Create") {
            guard let fields = GroupChat.creation(name,ids:Set(chats),contacts:self.core.list.rows("rows"),token:token) else { throw ToolFailure("Not all of these can be invited.") }
            _ = try await self.core.ask("create_group",fields)
            return Outcome(line:"Created the group “\(name)” and invited \(self.names(chats))")
        }
    }

    func group(_ chat: String) async throws -> JSON {
        if LinkedChat.isRef(chat) { throw ToolFailure("Use chat_facts for this chat. Its name, picture and people can’t be changed here.") }
        guard GroupChat.rawID(chat) != nil else { throw ToolFailure("This is a chat with one friend, not a group.") }
        return try await core.glance(chat)
    }

    func changeable(_ data: JSON) -> [String] {
        guard core.changesGroups, data.text("group_state") != "unavailable" else { return [] }
        return (data["features"] as? [String] ?? []).filter { ["rename","picture"].contains($0) }
    }

    private func groupFacts(_ chat: String) async throws -> JSON {
        let data = try await group(chat), people = data.rows("members")
        var told: JSON = ["state":data.text("group_state"),"made_by_the_person":data.flag("is_creator"),"can_be_changed":changeable(data),
                          "member_count":data["member_count"] as? Int ?? people.count,"muted":data.flag("muted"),
                          "actions":ChatDeletion.can(try row(chat),core) ? ["delete_history"] : []]
        if named(chat) {
            revealed = true
            told["name"] = title(chat)
            told["members"] = people.map { $0.flag("self") ? "the person" : $0.text("name").nonempty ?? "Member" }
            if data.flag("has_more_members") { told["members_note"] = "These are only some of them." }
        } else { told["note"] = "Names are missing because you may not read this chat." }
        return told
    }

    private func groupRename(_ chat: String, _ name: String) async throws -> Prepared {
        let name = try groupName(name)
        guard changeable(try await group(chat)).contains("rename") else { throw ToolFailure("The person can’t rename this group.") }
        let before = title(chat), raw = GroupChat.rawID(chat) ?? ""
        return Prepared(title:"Rename “\(before)” to “\(name)”?",detail:"Everybody in the group sees the new name.",button:"Rename") {
            _ = try await self.core.ask("change_group",["group_id":raw,"title":name])
            return Outcome(line:"Renamed the group “\(before)” to “\(name)”",undo:{ _ = try await self.core.ask("change_group",["group_id":raw,"title":before]) })
        }
    }

    private func groupAnswer(_ chat: String, _ join: Bool) async throws -> Prepared {
        guard try await group(chat).text("group_state") == "invited" else { throw ToolFailure("There is no open invitation to this group.") }
        let name = title(chat)
        return Prepared(title:join ? "Join “\(name)”?" : "Decline the invitation to “\(name)”?",detail:join ? "Everybody in the group can write to you there." : "",
                        button:join ? "Join" : "Decline") {
            _ = try await self.core.ask(join ? "accept_group" : "decline_group",["group_id":GroupChat.rawID(chat) ?? ""])
            return Outcome(line:join ? "Joined “\(name)”" : "Declined the invitation to “\(name)”")
        }
    }

    // Friends

    private func friendAdd(_ raw: String) throws -> Prepared {
        let id = FriendsID.typed(raw)
        // Only an ID the person wrote. One from a chat could be anybody's.
        let said = words.lowercased().split { $0.isWhitespace || "@,;:!?()“”\"".contains($0) }.map { $0.trimmingCharacters(in:.punctuationCharacters) }
        guard !id.isEmpty, id.utf8.count <= 128, said.contains(id) else { throw ToolFailure("The person has to write this ID themselves.") }
        if id == FriendsID.typed(core.profile.object("id").text("friends_id")) { throw ToolFailure("This is the person’s own ID.") }
        return Prepared(title:"Send a friend request to \(id)?",detail:"They see your name and picture.",button:"Send request") {
            _ = try await self.core.ask("add_by_id",["friends_id":id])
            return Outcome(line:"Sent a friend request to \(id)")
        }
    }

    private var waiting: [JSON] {
        core.personRows.filter { $0.text("request_direction") == "incoming" && $0.object("app").isEmpty && !LinkedChat.isRef($0.text("conversation_id")) }
    }

    private func requests() -> JSON {
        revealed = true
        return ["requests":waiting.map { ["chat":refs.chat($0.text("conversation_id")),"name":$0.text("title")] as JSON }]
    }

    private func friendAnswer(_ id: String, _ accept: Bool) throws -> Prepared {
        guard let row = waiting.first(where:{ $0.text("conversation_id") == id }) else { throw ToolFailure("There is no friend request from this person. Use friend_requests.") }
        let name = row.text("title")
        return Prepared(title:accept ? "Accept the friend request from \(name)?" : "Decline the friend request from \(name)?",
                        detail:accept ? "They can then write to you and call you." : "",button:accept ? "Accept" : "Decline") {
            _ = try await self.core.ask(accept ? "accept_request" : "decline_request",["conversation_id":id])
            return Outcome(line:accept ? "\(name) is now your friend" : "Declined the friend request from \(name)")
        }
    }

    private func visible(_ on: Bool) async throws -> Outcome {
        func call(_ on: Bool) -> String { on ? "start_visibility" : "stop_visibility" }
        let data = try await core.glance("nearby",[:],as:"nearby")
        guard NearbyEntry.offers(data.object("visibility").object("action"),intent:call(on)) else {
            throw ToolFailure(on ? "The person is visible already, or this device can’t make them visible now. Offer to open the page for adding friends."
                              : "The person isn’t visible nearby.")
        }
        _ = try await core.ask(call(on))
        return Outcome(line:on ? "People nearby can find you for 5 minutes" : "People nearby can’t find you any more",undo:{ _ = try await self.core.ask(call(!on)) })
    }

    // The person

    private func myName(_ name: String) throws -> Prepared {
        guard (1...40).contains(name.count) else { throw ToolFailure("A name has 1 to 40 letters.") }
        return Prepared(title:"Change your name to “\(name)”?",detail:"Your friends see it.",button:"Change") {
            let before = self.core.profile.object("name").text("value")
            _ = try await self.core.ask("set_name",["name":name])
            return Outcome(line:"Your name is now “\(name)”",undo:before.isEmpty ? nil : { _ = try await self.core.ask("set_name",["name":before]) })
        }
    }

    private func deviceName(_ name: String) async throws -> Outcome {
        guard let own = core.profile.object("devices").rows("rows").first(where:{ $0.flag("this_computer") && !$0.object("rename").isEmpty }) else { throw ToolFailure("This device can’t be renamed.") }
        guard !name.isEmpty, name.utf8.count <= own.object("rename")["max_bytes"] as? Int ?? 64 else { throw ToolFailure("This name is empty or too long.") }
        let before = own.text("name")
        _ = try await core.ask("rename_device",["name":name])
        return Outcome(line:"This device is now called “\(name)”",undo:before.isEmpty ? nil : { _ = try await self.core.ask("rename_device",["name":before]) })
    }
}
