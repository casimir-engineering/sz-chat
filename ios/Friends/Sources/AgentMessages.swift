import Foundation

// Sending, and what can be done with a single message. All of it reaches other people or can't be undone, so each time the
// person sees a card with the exact words first, also for chats of linked apps.
extension AgentHands {
    func prepareMessage(_ tool: String, _ given: Given) async throws -> Prepared {
        func text(_ name: String) -> String { given[name] as? String ?? "" }
        switch tool {
        case "write_message": return try await write(try chat(given),text("text"),answers:given["answers"] as? String)
        case "message_forward": return try await forward(text("message"),to:try held([text("to")])[0])
        case "message_react": return try await react(text("message"),text("emoji"))
        case "message_edit": return try await edit(text("message"),text("text"))
        case "message_delete": return try await delete(text("message"))
        case "message_action": return try await act(text("message"),text("action"))
        default: throw ToolFailure("There is no tool \(tool) here.")
        }
    }

    // The message itself

    private struct Found { let chat: String, item: JSON, page: JSON; var features: ChatFeatures { ChatFeatures(page,id:chat) } }

    private func find(_ ref: String) async throws -> Found {
        let (chat,id) = try refs.item(ref)
        _ = try row(chat)
        let page = try await core.glance(chat)
        guard let item = page.rows("items").first(where:{ $0.text("item_id") == id }) else {
            throw ToolFailure("This message isn’t among the latest of its chat, so nothing can be done with it from here. Offer to open the chat.")
        }
        return Found(chat:chat,item:item,page:page)
    }

    private func said(_ item: JSON, _ most: Int = 300) -> String { short(MessageWords.preview(MessageContent(item).title).nonempty ?? "a file",most) }

    /// The chat as the person knows it, with the tab it is in.
    private func place(_ chat: String) -> String {
        title(chat) + (tab(chat).map { " in \($0)" } ?? "")
    }

    /// What `read_chat` lists for a message, with how it is called.
    private static let commands = ["retry_item":"item_id","cancel_message":"message_id","accept_offer":"transfer_id","decline_offer":"transfer_id",
                                   "cancel_transfer":"transfer_id","fetch_from_device":"transfer_id","fetch_from_friend":"transfer_id","recall_message":"item_id"]
    static func actions(_ item: JSON) -> [JSON] {
        item.rows("actions").filter { action in
            guard let key = commands[action.text("action")] else { return false }
            return !item.text(key == "message_id" ? "item_id" : key).isEmpty
        }
    }

    // Sending

    private func sendable(_ text: String) throws {
        guard !text.trimmingCharacters(in:.whitespacesAndNewlines).isEmpty else { throw ToolFailure("The message is empty.") }
        guard text.utf8.count <= 4096 else { throw ToolFailure("The message is too long.") }
        try keyless(text)
    }

    /// `page`: the chat as it is now.
    private func open(_ chat: String, _ page: JSON) throws {
        guard page.object("composer").flag("enabled") else { throw ToolFailure("Nothing can be sent to this chat now.") }
    }

    private func send(_ chat: String, _ draft: Draft) async throws {
        _ = try row(chat)
        try open(chat,await core.glance(chat))
        let group = GroupChat.rawID(chat)
        var fields: JSON = [group == nil ? "conversation_id" : "group_id":group ?? chat,"text":ChannelChat.isRef(chat) ? draft.body.trimmingCharacters(in:.whitespacesAndNewlines) : draft.outgoing,"client_token":draft.token]
        if group == nil, !draft.quote.isEmpty, let quoted = draft.quoteID { fields["quote_item_id"] = quoted }
        _ = try await core.ask(group == nil ? "send_message" : "send_group_message",fields)
    }

    private func write(_ chat: String, _ text: String, answers: String?) async throws -> Prepared {
        try sendable(text)
        var draft = Draft(body:text)
        let page: JSON
        if let answers {
            let found = try await find(answers)
            guard found.chat == chat else { throw ToolFailure("This message is in another chat.") }
            guard found.features.quote else { throw ToolFailure("A single message can’t be answered in this chat. Send it without answers.") }
            draft.quote = Draft.excerpt(MessageContent(found.item).title)
            draft.quoteID = found.item.text("item_id")
            page = found.page
        } else { page = try await core.glance(chat) }
        try open(chat,page)
        return Prepared(title:"Send to \(place(chat))?",detail:(draft.quote.isEmpty ? "" : "Your answer to “\(short(MessageWords.preview(draft.quote),120))”:\n\n") + text + whichOne(chat),button:"Send") {
            try await self.send(chat,draft)
            return Outcome(line:"Sent to \(self.quoted(chat)): \(self.short(text))")
        }
    }

    private func forward(_ message: String, to chat: String) async throws -> Prepared {
        let found = try await find(message), text = MessageContent(found.item).body
        guard !text.trimmingCharacters(in:.whitespacesAndNewlines).isEmpty else { throw ToolFailure("Only messages with text can be forwarded from here. Offer to open the chat.") }
        try sendable(text)
        try open(chat,await core.glance(chat))
        let draft = Draft(body:text)
        return Prepared(title:"Forward to \(place(chat))?",detail:MessageWords.preview(text) + whichOne(chat),button:"Forward") {
            try await self.send(chat,draft)
            return Outcome(line:"Forwarded to \(self.quoted(chat)): \(self.short(MessageWords.preview(text)))")
        }
    }

    // With one message

    private func react(_ message: String, _ emoji: String) async throws -> Prepared {
        let found = try await find(message)
        guard found.features.canReact(found.item) else { throw ToolFailure("Nobody can react to messages in this chat.") }
        guard emoji.isEmpty || emoji.count == 1 && emoji.unicodeScalars.first.map({ $0.value > 0x2000 && $0.properties.isEmoji }) == true else { throw ToolFailure("Give one emoji, or an empty text to take the reaction back.") }
        if !emoji.isEmpty, let few = found.features.reactions, !few.contains(emoji) { throw ToolFailure("This chat takes only these: " + few.joined(separator:" ")) }
        let words = said(found.item,60)
        let change = Reactions.Change(emoji:emoji,local:found.features.localReactions)
        let scope = change.local ? Reactions.deviceLabel + "\n" : ""
        return Prepared(title:emoji.isEmpty ? "Take back your reaction?" : "React with \(emoji)?",detail:scope + "\(place(found.chat)): \(words)",button:emoji.isEmpty ? "Take back" : "React") {
            var fields = change.fields
            fields["conversation_id"] = found.chat
            fields["item_id"] = found.item.text("item_id")
            _ = try await self.core.ask("react",fields)
            if change.local { return Outcome(line:emoji.isEmpty ? "Removed the reaction on this device." : "Reacted only on this device.") }
            return Outcome(line:emoji.isEmpty ? "Took back your reaction in \(self.quoted(found.chat))" : "\(emoji) on “\(words)” in \(self.quoted(found.chat))")
        }
    }

    private func edit(_ message: String, _ text: String) async throws -> Prepared {
        let found = try await find(message)
        try sendable(text)
        guard found.item.rows("actions").contains(where:{ $0.text("action") == "edit_message" }) else { throw ToolFailure("This message can’t be changed any more.") }
        let now = MessageContent(found.item).body
        // It would write what stands for them into the message.
        guard told(now,found.item.text("item_id")) == now else { throw ToolFailure("This message has hidden words that you don’t see, so you can’t change it. Offer to open the chat.") }
        return Prepared(title:"Change this message to \(place(found.chat))?",detail:["Now: \(short(MessageWords.preview(now),300))","New: \(text)",MessageMenu.edit(found.item).text("body")].filter { !$0.isEmpty }.joined(separator:"\n\n"),button:"Change") {
            _ = try await self.core.ask("edit_message",["conversation_id":found.chat,"item_id":found.item.text("item_id"),"text":text])
            return Outcome(line:"Changed a message to \(self.quoted(found.chat)): \(self.short(text))")
        }
    }

    private func delete(_ message: String) async throws -> Prepared {
        let found = try await find(message)
        guard GroupChat.rawID(found.chat) == nil else { throw ToolFailure("In a group a message can only be taken back, where read_chat lists it.") }
        guard found.features.deleteMessage else { throw ToolFailure("This message can’t be deleted now.") }
        return Prepared(title:"Delete this message from this device?",detail:"\(place(found.chat)): \(said(found.item))\n\nOthers in the chat keep it.",button:"Delete") {
            _ = try await self.core.ask("delete_message_here",["conversation_id":found.chat,"item_id":found.item.text("item_id")])
            return Outcome(line:"Deleted a message from \(self.quoted(found.chat)) on this device")
        }
    }

    private func act(_ message: String, _ name: String) async throws -> Prepared {
        let found = try await find(message), all = Self.actions(found.item)
        guard let action = all.first(where:{ $0.text("action") == name || $0.text("label").caseInsensitiveCompare(name) == .orderedSame }) else {
            throw ToolFailure("There is no action \(name). There are: \(all.map { $0.text("action") }.joined(separator:", ").nonempty ?? "none").")
        }
        let call = action.text("action"), everybody = call == "recall_message"
        let label = action.text("label").nonempty ?? (everybody ? "Delete for everyone" : "Do it")
        let more = everybody ? MessageMenu.recall(found.item).text("body") : ""
        return Prepared(title:"\(label)?",detail:["\(place(found.chat)): \(said(found.item))",more].filter { !$0.isEmpty }.joined(separator:"\n\n"),button:label) {
            // It may have gone on while the card was there.
            let now = try await self.core.glance(found.chat).rows("items").first { $0.text("item_id") == found.item.text("item_id") }
            guard let now, Self.actions(now).contains(where:{ $0.text("action") == call }) else { throw ToolFailure("This isn’t possible any more.") }
            let key = Self.commands[call] ?? "item_id"
            var fields: JSON = [key:now.text(key == "message_id" ? "item_id" : key)]
            if everybody { fields["conversation_id"] = found.chat }
            _ = try await self.core.ask(call,fields)
            return Outcome(line:"\(everybody ? "Deleted for everyone" : label): \(self.said(found.item,60))")
        }
    }
}
