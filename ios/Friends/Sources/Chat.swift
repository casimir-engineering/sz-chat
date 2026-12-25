import SwiftUI
import AVFoundation
import PhotosUI
import UniformTypeIdentifiers

struct Actions: View {
    @EnvironmentObject var core: Friends
    let item: JSON
    let key: String
    var without: Set<String> = []

    var body: some View {
        let allowed = ["retry_item", "cancel_message", "accept_offer", "decline_offer", "cancel_transfer", "fetch_from_device", "fetch_from_friend",
                       "accept_request", "decline_request", "cancel_request", "approve_join", "deny_join"]
        let actions = item.rows("actions").filter { allowed.contains($0.text("action")) && !without.contains($0.text("action")) }
        HStack {
            ForEach(actions.indices, id: \.self) { i in
                let action = actions[i]
                Button {
                    switch action.text("action") {
                    case "retry_item": core.call("retry_item", ["item_id": item.text("item_id")])
                    case "cancel_message": core.call("cancel_message", ["message_id": item.text("item_id")])
                    default: core.call(action.text("action"), [key: item.text(key)])
                    }
                } label: { Text(action.text("label")).shown(ifFixed:action.text("label")) }
                .buttonStyle(.bordered)
            }
        }
    }
}

struct Chat: View {
    @EnvironmentObject var core: Friends
    let id: String
    var initialMessage: String? = nil
    @State private var forwarding: ForwardBatch?
    /// Messages picked to copy, forward or delete together. Nil while none are being picked.
    @State private var picks: Set<String>?
    @State private var deleting: [String] = []
    /// How the message begins that is about to be deleted.
    @State private var goes = ""
    @State private var recalling: JSON?
    @State private var editing: (id: String, text: String, mentions: [Mentioned])?
    @StateObject private var roster = ChatMembers()
    @StateObject private var members = GroupPeople()
    @State private var cursor = FieldCursor()
    @State private var info: MessageInfo.Request?
    @State private var atBottom = false
    @Environment(\.scenePhase) private var phase
    private var group: String? { GroupChat.rawID(id) }
    /// The page about this chat, over it.
    @State private var about: ChatDestination?
    @State private var person: PersonRef?
    @State private var confirmGroupCall = false
    @State private var searching = false
    @State private var removedContact = false
    @State private var followingLatest = true
    @State private var settled = false
    /// The list is where it belongs: at its end, or at the message searched for. Shown only then.
    @State private var placed = false
    @State private var scrolled = false
    @State private var fresh = FirstNew()
    /// The end is out of sight, and by more than a glance.
    @State private var nearEnd = true
    @State private var farFromEnd = false
    /// The last message there was when the end was in sight.
    @State private var lastSeen = ""
    @StateObject private var open: OpenChat
    @State private var latestRequest = 0
    @GestureState private var draggingHistory = false
    @FocusState private var focused: Bool
    @Environment(\.accessibilityReduceMotion) private var reduced
    @Environment(\.dismiss) private var dismiss
    @Environment(\.openURL) private var openURL
    private var draft: Draft { core.local.drafts[id] ?? Draft() }

    init(id: String, initialMessage: String? = nil) {
        self.id = id
        self.initialMessage = initialMessage
        _voice = StateObject(wrappedValue:VoiceInput(id))
        _open = StateObject(wrappedValue:OpenChat(id))
    }

    private func revise(body: String? = nil, quote: String? = nil, of item: String? = nil, from sender: FeedbackSender? = nil) {
        let value = Draft(body: body ?? draft.body, quote: quote ?? draft.quote, quoteID: quote == nil ? draft.quoteID : item,
                          feedback: quote == nil ? draft.feedback : sender,
                          mentions: body?.isEmpty == true ? nil : draft.mentions)
        core.edit { $0.update(value, in: id) }
    }
    @State private var choosingFiles = false
    @State private var photos = false
    @State private var picked: [PhotosPickerItem] = []
    @State private var pending: PendingBatch?
    @StateObject private var voice: VoiceInput
    @StateObject private var typing = TypingNotice()
    @State private var importing = false
    @State private var pasted: [PastedPicture] = []
    @State private var sending = false
    /// Messages switched back from their translation.
    @State private var originals = Set<String>()
    @State private var seen = SeenMessages()
    @State private var readTo = ReadTo()
    @ObservedObject private var translation = Translation.shared
    @State private var translationSettings = false
    @State private var languages: LanguagePair?
    @State private var untranslated = ""
    @State private var translate: TranslateUse?
    /// Messages somebody asked to have translated.
    @State private var askedFor = Set<String>()
    /// In a channel: only what isn’t done yet.
    @State private var onlyOpen = false
    @State private var marking: JSON?
    @State private var asked: JSON?
    /// Somebody who sent feedback, to be added as a friend.
    @State private var adding: String?

    var body: some View {
        let data = core.visibleChat(id)
        let header = data.object("header")
        let features = ChatFeatures(data, id: id)
        messageHistory(data, features)
        .overlay { if ChannelChat.isRef(id) { emptyChannel(data) } }
        .background(Wallpaper(chat: true).ignoresSafeArea())
        .safeAreaInset(edge: .top, spacing: 0) {
            VStack(spacing:0) {
                if TranslateBar.shows(data.object("translate")) && picks == nil { TranslateBar(id:id,translate:data.object("translate")) { translate = $0 } }
                if features.mark && picks == nil { ChannelFilter(onlyOpen:Binding(get:{ onlyOpen },set:show)) }
            }
        }
        .safeAreaInset(edge: .bottom) {
            if picks != nil { pickBar(data, features) }
            else if data.flag("has_later") {
                Button { followingLatest = true; core.open(id); latestRequest += 1 } label: {
                    Label("Return to latest",systemImage:"arrow.down.circle.fill").shown().padding(8)
                }.background(.regularMaterial,in:Capsule())
            } else if !data.text("group_notice").isEmpty {
                Label(data.text("group_notice"), systemImage:"info.circle")
                    .font(.callout).multilineTextAlignment(.leading).padding().frame(maxWidth:.infinity).background(.bar)
            } else if data.object("composer").flag("visible") { composer(features) }
        }
        .navigationBarTitleDisplayMode(.inline)
        .screenMark("Chat")
        .scanButton()
        .toolbar {
            ToolbarItemGroup(placement: .topBarTrailing) {
                if features.contact && core.supportsCalls &&
                    core.list.rows("rows").contains(where: { $0.text("conversation_id") == id && ChatState.canForward($0, from:"") }) {
                    Button { DirectCalls.shared.start(id) } label: { Label("Voice call", systemImage:"phone").shown() }
                }
                if group != nil {
                    if core.supportsGroupCalls && GroupChat.canHost(core.chat,id:id) {
                        Button { confirmGroupCall = true } label: { Label("Call group",systemImage:"phone").shown() }
                    }
                }
                if !id.hasPrefix("request:") && (group == nil || (core.supportsGroupSearch && data.text("group_state") == "active")) {
                    Button { searching = true } label: { Label("Search this chat", systemImage: "magnifyingglass").shown() }
                }
            }
            ToolbarItem(placement: .principal) {
                if (features.contact || features.members || features.group || features.person) && !header.text("title").isEmpty {
                    // An icon for it as well would leave no room for a group’s name.
                    Button(action:showInfo) { chatTitle(data).modifier(FeedbackCover()) }
                        .buttonStyle(.plain)
                        .accessibilityHint(ChannelChat.isRef(id) ? "Opens channel info" : features.members || features.group ? "Opens group info" : "Opens contact info")
                } else {
                    chatTitle(data).modifier(FeedbackCover())
                }
            }
        }
        .alert("Call group?",isPresented:$confirmGroupCall) {
            Button("Call group") { DirectCalls.shared.startGroup(id) }
            Button("Cancel",role:.cancel) {}
        } message: {
            if core.supportsGroupMedia {
                Text("Your device mixes voices. Anyone can share video. Members may connect directly to keep talking after you leave.")
            } else {
                Text("Your device mixes voices. Only you can share video. The call ends when you leave.")
            }
        }
        .fileImporter(isPresented: $choosingFiles, allowedContentTypes: [.item], allowsMultipleSelection: true) { result in
            switch result {
            case .success(let urls): core.attach(urls, to: id)
            case .failure: core.notice = "Could not import the selected file."
            }
        }
        .photosPicker(isPresented:$photos, selection:$picked, maxSelectionCount:30, selectionBehavior:.ordered,
                      matching:features.file ? .any(of:[.images,.videos]) : .images, preferredItemEncoding:.current)
        .task(id:picked) {
            guard !picked.isEmpty else { return }
            importing = true
            defer { importing = false; picked = [] }
            var media: [PendingMedia] = []
            for selected in picked {
                if let one = try? await selected.loadTransferable(type:ImportedMedia.self) { media.append(one.pending) }
                guard !Task.isCancelled, core.chat.text("conversation_id") == id else { return }
            }
            guard !media.isEmpty else {
                core.notice = "\(picked.count == 1 ? "It" : "They") couldn’t be opened. Try sending \(picked.count == 1 ? "it" : "them") with Files."
                return
            }
            let missing = picked.count - media.count
            // A sheet asked for while the picker is still closing never appears.
            await ScreenCover.settled()
            guard !Task.isCancelled, core.chat.text("conversation_id") == id else { return }
            pending = PendingBatch(media:media,missing:missing)
        }
        .coveredSheet(item:$pending) { batch in
            if batch.media.count == 1 && batch.missing == 0 {
                PrivatePreview(path:batch.media[0].url.path, pending:batch.media[0], conversation:id)
            } else { PendingBatchSheet(batch:batch,conversation:id) }
        }
        .coveredSheet(item: $info) { MessageInfoSheet(request: $0) }
        .navigationDestination(item:$about) { place in
            InfoPage(place,over:true,members:roster,removed:{ removedContact = true }) { about = nil }
        }
        .navigationDestination(item:$adding) { AddFriend(id:$0) }
        .modifier(MarkDialogs(chat:id,marking:$marking,asked:$asked))
        .coveredSheet(isPresented:$translationSettings) {
            NavigationStack { TranslationSettings().toolbar { Button(words:"Done") { translationSettings = false } } }
        }
        .translates($translate,in:id) { focused = false; translationSettings = true }
        .downloadsLanguages($languages) { translation.downloaded(retrying:untranslated,in:id) }
        .onChange(of:languages) { asked,now in
            if #available(iOS 26, *), let asked, now == nil { Task { await LanguagesHere.remember(asked) } }
        }
        .onChange(of:SeenMessages.Reading(data,id:id,active:phase == .active && core.ready && about == nil,revision:translation.revision),initial:true) { _,now in
            seen.reading = now
        }
        .onChange(of:read,initial:true) { _,now in readTo.chat = now }
        .coveredSheet(item:$person) { PersonSheet(person:$0,message:write) }
        .coveredSheet(item: $forwarding) { ForwardSheet(source: id, batch: $0) }
        .alert(deleting.count > 1 ? "Delete \(deleting.count) messages from this device?" : "Delete this message from this device?",
               isPresented:Binding(get:{ !deleting.isEmpty },set:{ if !$0 { deleting = [] } }),
               presenting:deleting) { items in
            Button("Delete",role:.destructive) { delete(items) }
            Button("Cancel",role:.cancel) {}
        } message: { items in if items.count == 1 && !goes.isEmpty { Text(verbatim:goes) } }
        .alert(recalling.map(MessageMenu.recall)?.text("title") ?? "",
               isPresented:Binding(get:{ recalling != nil },set:{ if !$0 { recalling = nil } }),presenting:recalling) { item in
            let ask = MessageMenu.recall(item)
            Button(ask.text("confirm_label").nonempty ?? "Delete",role:.destructive) { run("recall_message",item.text("item_id")) }
            Button(ask.text("cancel_label").nonempty ?? "Cancel",role:.cancel) {}
        } message: { Text(verbatim:[goes,MessageMenu.recall($0).text("body")].filter { !$0.isEmpty }.joined(separator:"\n\n")) }
        .coveredSheet(isPresented: $searching) { ConversationSearch(id: id) }
        .task(id: visibleUnread(data)) {
            guard let through = visibleUnread(data), let group else { return }
            // Let a jump or sheet transition settle before marking the page seen.
            do { try await Task.sleep(for: .milliseconds(350)) } catch { return }
            guard !Task.isCancelled, visibleUnread(core.chat) == through else { return }
            core.call("mark_group_read", ["group_id": group, "through_history_id": through],
                      showResultMessage: false, failure: { _ in }, done: nil)
        }
        .task(id: newHere) {
            guard newHere > 0 else { return }
            do { try await Task.sleep(for: .milliseconds(350)) } catch { return }
            guard !Task.isCancelled, newHere > 0 else { return }
            core.call("mark_read", ["conversation_id": id], showResultMessage: false, failure: { _ in }, done: nil)
        }
        .onChange(of: core.shows(id)) { _, shown in if !shown && core.appsReady { dismiss() } }
        // A request that was accepted turns into the chat with that person.
        .onChange(of: data.text("open_conversation_id"), initial: true) { _, chat in
            if !chat.isEmpty && chat != id { core.alertDestination.send(chat) }
        }
        .onAppear {
            if removedContact { dismiss() }
            else if !core.cover(id,false,by:open.screen) { core.open(id, at: initialMessage, by: open.screen, since: open.path, open: onlyOpen) }
        }
        .onDisappear {
            seen.reading = nil
            readTo.chat = nil
            // Below its own page the chat stays as it was left.
            if about == nil && adding == nil { core.close(id, by: open.screen) }
            voice.keep()
            VoicePlayer.shared.stop()
        }
    }

    /// Messages counted as new while this chat is on screen, such as those written before a request was accepted.
    private var newHere: Int {
        guard group == nil, about == nil, phase == .active, core.ready, core.chat.text("conversation_id") == id,
              let row = core.list.rows("rows").first(where: { $0.text("conversation_id") == id }), LinkedChat.quiets(row),
              // It tells a friend that all of it was read.
              LinkedChat.outside(id) || !core.tellsSeen || placed && nearEnd else { return 0 }
        return row["unread_count"] as? Int ?? 0
    }

    /// The chat with a friend while it is in front.
    private var read: String? {
        guard core.tellsSeen, core.ready, phase == .active, placed, group == nil, !LinkedChat.outside(id), id != "you",
              !id.hasPrefix("request:"), core.chat.text("conversation_id") == id, about == nil, adding == nil else { return nil }
        return id
    }

    private func pass(_ message: String) {
        let items = core.visibleChat(id).rows("items")
        guard let place = items.lastIndex(where:{ $0.text("item_id") == message }),
              place > items.lastIndex(where:{ $0.text("item_id") == lastSeen }) ?? -1 else { return }
        lastSeen = message
    }

    /// The number beside this chat in the list.
    private func listed() -> Int {
        (core.groupRows + core.list.rows("rows")).first { $0.text("conversation_id") == id }?["unread_count"] as? Int ?? 0
    }

    private func visibleUnread(_ data: JSON) -> String? {
        guard phase == .active, atBottom, !draggingHistory, core.ready, core.supportsMesh,
              !searching, about == nil, person == nil, info == nil, forwarding == nil, !confirmGroupCall else { return nil }
        return GroupChat.readThrough(data, id: id)
    }

    private func showInfo() {
        focused = false
        core.cover(id,true,by:open.screen)
        about = ChatDestination(conversation:id,info:true)
    }

    private func show(open: Bool) {
        guard open != onlyOpen else { return }
        onlyOpen = open
        followingLatest = true
        core.open(id,open:open)
        latestRequest += 1
    }

    /// A quoted message can be one that is done.
    private func show(message: String) {
        onlyOpen = false
        core.open(id,at:message)
    }

    private func answer(_ sender: FeedbackSender) {
        guard sender.chat.isEmpty else { write(sender.chat); return }
        focused = false
        core.cover(id,true,by:open.screen)
        adding = sender.friendsID
    }

    /// To the chat with somebody whose profile is open.
    private func write(_ chat: String) {
        person = nil
        guard chat != id else { return }
        Task { await ScreenCover.settled(); core.alertDestination.send(chat) }
    }

    private func run(_ call: String, _ item: String, _ more: JSON = [:]) {
        core.call(call,["conversation_id":id,"item_id":item].merging(more) { _,new in new },showResultMessage:false,failure:{ reply in
            core.notice = reply.text("message").nonempty ?? "That didn’t work. Try again."
        },done:nil)
    }

    private func delete(_ items: [String]) {
        for item in items { run("delete_message_here",item) }
        picks = nil
    }

    private func act(_ action: MessageMenu.Action, _ item: JSON) {
        let key = item.text("item_id")
        let message = MessageContent(item)
        switch action {
        case .info: info = MessageInfo.Request(conversation:id,item:item)
        case .reply:
            editing = nil
            revise(quote:Draft.excerpt(message.title),of:key,from:FeedbackSender(item))
            focused = true
        case .forward: forwarding = ForwardBatch([item])
        case .copy: MessageClipboard.copy([item])
        case .copyTranslation(let words): MessageClipboard.copy(words)
        case .translate:
            if core.translatesSingle { ask([key]) }
            else if let language = Translation.missing(item) {
                untranslated = key
                languages = LanguagePair(from:language,to:translation.state.text("to"))
            } else { translation.retry(key,in:id) }
        case .switched: originals.formSymmetricDifference([key])
        case .copyLink(let address): MessageClipboard.copy(address)
        case .select: focused = false; picks = [key]
        case .save:
            guard let path = message.path else { return }
            MessageClipboard.save(path) { saved in
                core.notice = saved ? "Saved to Photos" : "Couldn’t save. Allow SZ Chat to add photos in iPhone Settings → Privacy & Security → Photos."
            }
        case .share(let path): MessageShare.open(path)
        case .react(let emoji): run("react",key,["emoji":emoji])
        case .edit: editing = (key,message.body,[]); focused = true
        case .recall: goes = beginning(item); recalling = item
        case .delete: goes = beginning(item); deleting = [key]
        case .decline: core.call("decline_offer",["transfer_id":item.text("transfer_id")])
        case .stop: core.call("cancel_transfer",["transfer_id":item.text("transfer_id")])
        case .mark(let done): if done { marking = item } else { core.mark(item,done:false,in:id) }
        }
    }

    /// As it reads on the page, so that one sees which message it is.
    private func beginning(_ item: JSON) -> String {
        let shown = (originals.contains(item.text("item_id")) ? nil : Translation.words(item)) ?? MessageContent(item).title
        let line = shown.split(whereSeparator:\.isWhitespace).joined(separator:" ")
        let cut = line.count > 90 ? line.prefix(90) + "…" : line
        // What isn’t text has a name of our own: Photo, Voice message.
        return line.isEmpty || MessageContent(item).body.isEmpty ? cut : "“\(cut)”"
    }

    private func ask(_ keys: [String]) {
        askedFor.formUnion(keys)
        originals.subtract(keys)
        translate = .messages(keys)
    }

    private func pickBar(_ data: JSON, _ features: ChatFeatures) -> some View {
        let items = data.rows("items").filter { picks?.contains($0.text("item_id")) == true }
        return HStack {
            Button(words:"Cancel") { picks = nil }
            Spacer()
            Text("\(items.count) selected").shown().font(.subheadline).foregroundStyle(.secondary)
            Spacer()
            HStack(spacing:22) {
                let foreign = core.translatesSingle ? items.filter(Translation.can).map { $0.text("item_id") } : []
                if (1...40).contains(foreign.count) {
                    Button { ask(foreign); picks = nil } label: { Label("Translate",systemImage:"character.bubble").shown() }
                }
                Button { MessageClipboard.copy(items); picks = nil } label: { Label("Copy",systemImage:"doc.on.doc").shown() }
                Button { forwarding = ForwardBatch(items); picks = nil } label: { Label("Forward",systemImage:"arrowshape.turn.up.right").shown() }
                    .disabled(ForwardBatch(items) == nil)
                if features.deleteMessage {
                    Button(role:.destructive) { goes = items.first.map(beginning) ?? ""; deleting = items.map { $0.text("item_id") } } label: { Label("Delete",systemImage:"trash").shown() }
                }
            }.labelStyle(.iconOnly).font(.title3).disabled(items.isEmpty)
        }.padding().background(.bar)
    }

    @ViewBuilder private func row(_ item: JSON, _ features: ChatFeatures, translated: Bool, quote: String?) -> some View {
        let key = item.text("item_id")
        let shown = askedFor.contains(key) && item.object("translation").text("state") == "waiting"
            ? item.merging(["translation":["state":"waiting","asked":true]]) { _,new in new } : item
        let bubble = MessageBubble(item:shown,chat:LinkedChat.outside(id) || GroupChat.rawID(id) != nil ? nil : id,
                                   react:features.react ? { run("react",key,["emoji":$0]) } : nil,
                                   openQuote:{ show(message:$0) },
                                   openSender:ChannelChat.isRef(id) || item.text("sender_id").isEmpty ? nil : {
                                       person = PersonRef(conversation:id,member:item.text("sender_id"),name:MessageContent(item).sender,
                                                          avatar:item.object("sender_avatar"))
                                   },
                                   resolveCard:{ run("resolve_card",key) },load:{ run("load_item",key) },
                                   original:originals.contains(key),translated:translated,quoteWords:quote,translation:{ tap in
            switch tap {
            case .switched: originals.formSymmetricDifference([key])
            case .retry: if core.translatesSingle { ask([key]) } else { translation.retry(key,in:id) }
            case .settings: focused = false; translationSettings = true
            case .download where core.translatesSingle: ask([key])
            case .download(let language):
                untranslated = key
                languages = LanguagePair(from:language,to:translation.state.text("to"))
            }
        },answer:answer,showDone:{ asked = item })
        if let picks, ["message","transfer"].contains(item.text("kind")) {
            let active = picks.contains(key)
            Button { if active { self.picks?.remove(key) } else { self.picks?.insert(key) } } label: {
                HStack {
                    Image(systemName:active ? "checkmark.circle.fill" : "circle").shown()
                        .font(.title2).foregroundStyle(active ? Color.accentColor : .secondary)
                    bubble.allowsHitTesting(false)
                }.contentShape(Rectangle())
            }.buttonStyle(.plain).accessibilityLabel([MessageContent(item).title,item.text("time_label")].filter { !$0.isEmpty }.joined(separator:", "))
                .accessibilityAddTraits(active ? .isSelected : [])
        } else { bubble }
    }

    @ViewBuilder private func emptyChannel(_ data: JSON) -> some View {
        if data.rows("items").isEmpty && data["items"] != nil {
            if data.object("channel").flag("loading") || data.flag("has_earlier") { ProgressView() }
            else if onlyOpen { ContentUnavailableView("Everything is done",systemImage:"checkmark.circle").shown() }
            else { ContentUnavailableView("No messages yet",systemImage:"bubble.left").shown() }
        }
    }

    @ViewBuilder private func card(_ text: String, font: Font = .body) -> some View {
        if !text.isEmpty { Text(verbatim: text).font(font) }
    }

    private static func lines(_ item: JSON) -> [String] {
        [item.text("text"), item.object("status").text("label"), String(item.rows("actions").count),
         String(item.rows("reactions").count), String(!item.object("progress").isEmpty),
         String(item.object("thumbnail").text("path").isEmpty), SharedCard(item)?.shape ?? "",
         item.object("translation").text("state"), String(item.object("translation").flag("new")), item.object("translation").text("text")]
    }

    private func messageHistory(_ data: JSON, _ features: ChatFeatures) -> some View {
        let header = data.object("header")
        let items = data.rows("items")
        let request = data.object("request")
        let app = request.isEmpty ? [:] : core.list.rows("rows").first { $0.text("conversation_id") == id }?.object("app") ?? data.object("app")
        let highlight = data.text("highlight_item_id")
        let new = initialMessage == nil ? fresh.find(items,earlier:data.flag("has_earlier"),new:listed()) : nil
        let translating = data.object("translate").flag("on")
        let quotes = TranslatedQuotes(items,originals:originals)
        return GeometryReader { viewport in
            ScrollViewReader { proxy in
                ScrollView {
                    // Not a lazy stack: that one guesses the heights of messages out of sight, and with the list held at
                    // its end the guesses could keep it laying out forever. The library sends 50 messages at a time.
                    VStack(spacing: 7) {
                    VStack(spacing: 7) {
                        if data.flag("has_earlier") {
                            Button(words:"Show earlier messages") { followingLatest = false; core.earlier() }
                        }
                        if data.text("group_state") == "invited" && data.text("group_notice").isEmpty {
                            GroupInvitation(id:id, review:showInfo)
                        } else if group != nil && data.text("group_notice").isEmpty && !data.text("group_state").isEmpty && !data.object("composer").flag("enabled") {
                            Text(header.text("subtitle")).font(.callout).padding(12).background(.regularMaterial, in:Capsule())
                        }
                        if !request.isEmpty {
                            VStack(spacing: 8) {
                                if !app.isEmpty { Avatar(row: ["avatar":request.object("avatar"), "app":app], size: 72) }
                                Text(request.text("title")).font(.headline)
                                card(request.text("subtitle"))
                                if !request.text("text").isEmpty {
                                    Text(verbatim: "“\(request.text("text"))”").padding(.vertical, 4)
                                }
                                card(request.text("code_prompt"))
                                card(request.text("comparison_code"), font: .title.monospacedDigit())
                                if request.flag("busy") { ProgressView() }
                                if !request.text("error").isEmpty { Text(verbatim: request.text("error")).foregroundStyle(.red) }
                                Actions(item: request.merging(["conversation_id":id]) { _, new in new }, key: "conversation_id")
                                card(request.text("footnote"), font: .footnote)
                            }
                            .multilineTextAlignment(.center).padding().background(.regularMaterial, in: RoundedRectangle(cornerRadius: 16))
                        }
                        ForEach(ShownMessage.rows(items)) { entry in
                            let item = entry.item
                            let words = quotes.words(in:item)
                            let quote = originals.contains(entry.id) ? nil : words
                            let canWrite = data.object("composer").flag("enabled")
                            if entry.id == new { NewMessagesLine().id(ConversationAnchor.new) }
                            SettledRow(item: item, features: features, canWrite: canWrite, picked: picks.map { $0.contains(entry.id) },
                                       original: originals.contains(entry.id), translated: translating, quote: quote) {
                                row(item, features, translated: translating, quote: quote)
                                    .background(item.flag("highlighted") ? Color.accentColor.opacity(0.18) : Color.clear,
                                                in: RoundedRectangle(cornerRadius: 14))
                            }
                                .equatable()
                                .modifier(RowMenu {
                                    picks != nil ? nil : MessageMenu(item:item,features:features,canWrite:canWrite,translating:translating,quoteTranslated:words != nil,
                                                                     original:originals.contains(entry.id)) { act($0,item) }.menu
                                })
                                .onGeometryChange(for:CGRect?.self) { row in
                                    let frame = row.frame(in:.named(ConversationAnchor.viewport))
                                    return translating && frame.maxY > 0 && frame.minY < viewport.size.height ? frame : nil
                                } action: { seen.place(entry.id,$0) }
                                .onGeometryChange(for:Bool.self) { row in
                                    ReadTo.shows(row.frame(in:.named(ConversationAnchor.viewport)),in:viewport.size.height)
                                } action: { readTo.place(entry.id,$0) }
                                .onDisappear { readTo.place(entry.id,false) }
                                // Read on the way down, for the number on the button.
                                .onGeometryChange(for:Bool.self) { row in
                                    row.frame(in:.named(ConversationAnchor.viewport)).midY < viewport.size.height
                                } action: { came in if came && placed && !nearEnd { pass(entry.id) } }
                                .transition(reduced ? .identity : .move(edge: .bottom).combined(with: .opacity))
                        }
                    }
                    .animation(reduced || !highlight.isEmpty || !settled ? nil : .spring(response: 0.3, dampingFraction: 0.9),
                               value: items.last?.text("item_id"))
                    // What is already there when the chat opens doesn’t slide in.
                    .task(id: items.isEmpty) {
                        guard !items.isEmpty else { return }
                        if highlight.isEmpty {
                            for _ in 0..<8 where fresh.needsEarlier {
                                core.earlier()
                                try? await Task.sleep(for: .milliseconds(120))
                            }
                            if fresh.needsEarlier { fresh.give() }
                        }
                        let first = highlight.isEmpty && fresh.item != nil
                        if first { followingLatest = false }
                        for _ in 0..<(first ? 3 : 2) {
                            if first { proxy.scrollTo(ConversationAnchor.new, anchor: .top) }
                            else if highlight.isEmpty { proxy.scrollTo(ConversationAnchor.latest, anchor: .bottom) }
                            else { proxy.scrollTo(highlight, anchor: .center) }
                            try? await Task.sleep(for: .milliseconds(20))
                        }
                        if first {
                            let shown = core.visibleChat(id).rows("items")
                            if let place = shown.firstIndex(where:{ $0.text("item_id") == fresh.item }) {
                                lastSeen = place > 0 ? shown[place - 1].text("item_id") : ""
                            }
                        }
                        placed = true
                        try? await Task.sleep(for: .milliseconds(100))
                        settled = !Task.isCancelled
                        // All of it fits on the screen.
                        if first && nearEnd { followingLatest = true; lastSeen = core.visibleChat(id).rows("items").last?.text("item_id") ?? "" }
                    }
                    Color.clear.frame(height: 1)
                        .background {
                            GeometryReader { position in
                                Color.clear.preference(key: ConversationBottom.self,
                                                       value: position.frame(in: .named(ConversationAnchor.viewport)).maxY)
                            }
                        }
                        .id(ConversationAnchor.latest)
                        .accessibilityHidden(true)
                    }
                    .padding(12)
                }
                .coordinateSpace(name: ConversationAnchor.viewport)
                .defaultScrollAnchor(.bottom)
                .opacity(placed || items.isEmpty ? 1 : 0)
                .scrollDismissesKeyboard(.interactively)
                .simultaneousGesture(DragGesture().updating($draggingHistory) { drag, dragging, _ in
                    dragging = abs(drag.translation.height) > abs(drag.translation.width)
                })
                .onPreferenceChange(ConversationBottom.self) { bottom in
                    let nearLatest = bottom.map { $0 <= viewport.size.height + 40 } ?? false
                    atBottom = bottom.map { $0 <= viewport.size.height + 14 } ?? false
                    if nearEnd != nearLatest { nearEnd = nearLatest }
                    let far = bottom.map { $0 > viewport.size.height * 1.5 } ?? true
                    if farFromEnd != far { farFromEnd = far }
                    if nearLatest, placed, let last = items.last?.text("item_id"), last != lastSeen { lastSeen = last }
                    // While the list is being put at the first new message, passing its end means nothing.
                    if draggingHistory || nearLatest && (placed || fresh.item == nil) { followingLatest = nearLatest }
                }
                .onChange(of: items.last?.text("item_id")) { _, last in
                    if nearEnd, placed, let last { lastSeen = last }
                    if followingLatest && highlight.isEmpty { proxy.scrollTo(ConversationAnchor.latest, anchor: .bottom) }
                }
                // Messages grow when they fail, are edited, get a reaction or their file arrives. The end, or the message
                // that was looked for, keeps its place until the person scrolls.
                .onChange(of: items.map { Self.lines($0) + [String(originals.contains($0.text("item_id")))] } + [[String(translation.slow)]]) { _, _ in
                    let held = seen.hold(in:viewport.size.height)
                    DispatchQueue.main.async {
                        guard !draggingHistory else { return }
                        if !highlight.isEmpty { if !scrolled { proxy.scrollTo(highlight, anchor: .center) } }
                        else if followingLatest { proxy.scrollTo(ConversationAnchor.latest, anchor: .bottom) }
                        else if let held { seen.keep(held,in:viewport.size.height) { proxy.scrollTo($0,anchor:$1) } }
                    }
                }
                .overlay(alignment:.bottomTrailing) {
                    let missed = nearEnd || lastSeen.isEmpty ? 0 : FirstNew.after(lastSeen,items)
                    if placed && picks == nil && !data.flag("has_later") && !nearEnd && (farFromEnd || missed > 0) {
                        ToNewest(new:missed) { latestRequest += 1 }.transition(.opacity)
                    }
                }
                .onChange(of: draggingHistory) { _, dragging in
                    if dragging { scrolled = true }
                    readTo.moving = dragging
                }
                .onChange(of: highlight, initial: true) { _, hit in
                    scrolled = false
                    guard !hit.isEmpty else { return }
                    followingLatest = false
                    proxy.scrollTo(hit, anchor: .center)
                    // Again once the first layout is done.
                    DispatchQueue.main.async {
                        if core.visibleChat(id).text("highlight_item_id") == hit, !draggingHistory { proxy.scrollTo(hit, anchor: .center) }
                    }
                }
                .onChange(of: viewport.size.height) { _, _ in
                    if !placed && fresh.item != nil && highlight.isEmpty { proxy.scrollTo(ConversationAnchor.new, anchor: .top); return }
                    guard followingLatest else { return }
                    // Scroll after SwiftUI applies the new inset. Doing this during
                    // layout jumps to the final position ahead of the keyboard.
                    DispatchQueue.main.async {
                        guard followingLatest, !draggingHistory else { return }
                        withAnimation(reduced ? nil : .timingCurve(0.22, 0.42, 0.27, 1, duration: 0.29)) {
                            proxy.scrollTo(ConversationAnchor.latest, anchor: .bottom)
                        }
                    }
                }
                .onChange(of: focused) { _, isFocused in
                    if isFocused && !followingLatest {
                        followingLatest = true
                        proxy.scrollTo(ConversationAnchor.latest, anchor: .bottom)
                    }
                }
                .onChange(of: latestRequest) { _, _ in
                    followingLatest = true
                    proxy.scrollTo(ConversationAnchor.latest, anchor: .bottom)
                }
            }
        }
    }

    private func chatTitle(_ data: JSON) -> some View {
        let header = data.object("header")
        // The row of the list has the picture before the chat is there.
        let row = (core.groupRows + core.list.rows("rows")).first { $0.text("conversation_id") == id }
            ?? ["conversation_id":id, "avatar":header.object("avatar"), "app":data.object("app"), "group":data.flag("group")]
        return HStack(spacing: 8) {
            if !header.text("title").isEmpty { Avatar(row:row,size:34) }
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 5) {
                    Text(verbatim: header.text("title")).font(.headline).lineLimit(1)
                    if data.flag("muted") {
                        Image(systemName:"bell.slash.fill").shown().font(.caption2).foregroundStyle(.secondary).accessibilityLabel("Muted")
                    }
                }
                // Between friends the place of the line stays, so the name doesn’t move when it comes.
                if ChatFeatures(data,id:id).contact || !data.object("presence").isEmpty || !header.text("subtitle").isEmpty || !Route(header.object("route")).indicators.isEmpty {
                    HStack(spacing: 5) {
                        let now = data.object("presence")
                        if let label = now.text("label").nonempty {
                            ViewThatFits(in:.horizontal) {
                                Text(verbatim:label).lineLimit(1)
                                Text(verbatim:now.text("short").nonempty ?? label).lineLimit(1).minimumScaleFactor(0.75)
                            }.font(.caption).foregroundStyle(now.text("typing").isEmpty ? AnyShapeStyle(.secondary) : AnyShapeStyle(.tint))
                        } else {
                            Text(verbatim: header.text("subtitle").nonempty ?? " ").shown(ifFixed:header.text("subtitle")).lineLimit(1).font(.caption).foregroundStyle(.secondary)
                        }
                        // Beside "last seen" the way to them says nothing and takes the room of the time.
                        if now.isEmpty || now.flag("online") || !now.text("typing").isEmpty { RouteBadge(header.object("route")) }
                    }
                }
            }
        }
        .contentShape(Rectangle())
    }

    private func composer(_ features: ChatFeatures) -> some View {
        VStack(spacing: 4) {
            if LinkedChat.isRef(id), let need = core.needs.first(where:{ LinkedChat.inApp(id,$0.app) }) { NeedLine(need:need,here:id) }
            if features.mention, focused, let term = naming {
                let all = group == nil ? roster.people : members.people(core.chat,contacts:core.personRows)
                let people = MentionList.matching(all,term)
                if !people.isEmpty { MentionList(people:people,twice:MentionList.twice(all)) { mention($0,for:term) } }
                else if group == nil && roster.loaded && roster.people.allSatisfy({ $0.flag("self") }) {
                    Words("No members found").font(.footnote).foregroundStyle(.secondary)
                }
            }
            if let editing {
                FieldBanner(text:QuotedText(sender:"Edit message",text:editing.text),cancel:"Cancel editing") { self.editing = nil }
            } else if !draft.quote.isEmpty {
                let words = TranslatedQuotes(core.chat.rows("items"),originals:originals).words(of:draft.quoteID,draft.quote)
                FieldBanner(text:QuotedText(text:words ?? draft.quote),cancel:"Cancel reply") { revise(quote: "") }
                // As it is now, or as it was when the answer was begun.
                if let sender = core.chat.rows("items").first(where:{ $0.text("item_id") == draft.quoteID }).map(FeedbackSender.init) ?? draft.feedback {
                    AnswerNote(sender:sender,answer:answer)
                }
            }
            if editing == nil && !pasted.isEmpty {
                ScrollView(.horizontal) {
                    HStack(spacing:6) {
                        ForEach(pasted) { picture in
                            FieldPicture(image:picture.small) { drop([picture]) }.disabled(sending)
                        }
                    }.padding(.horizontal,8)
                }.scrollIndicators(.hidden).fixedSize(horizontal:false,vertical:true)
            }
            entry(features)
        }
        .padding(8).background(.bar)
        .onChange(of:core.folderAccount,initial:true) { _,account in
            ChannelChat.keepOldDraft(id,account:account)
            pasted = PastedPicture.all(id,account:account)
            voice.load(account)
        }
        // One field, one thing at a time.
        .onChange(of:editing != nil) { _,active in if active { voice.keep() } }
        // What was left in the field from before isn’t being written now.
        .onChange(of:draft.body) { _,text in if features.typing && focused && editing == nil { typing.wrote(text,to:id) } }
        .onChange(of:features.typing && voice.recording) { _,on in typing.records(on,for:id) }
        .onDisappear { typing.records(false,for:id) }
        .onChange(of:features.mention && naming != nil,initial:true) { _,naming in
            guard naming else { return }
            if group == nil { roster.load(id,core:core,all:true) } else { members.load(core.chat,core:core) }
        }
        .animation(reduced ? nil : .spring(response: 0.3, dampingFraction: 0.9), value: draft.quote.isEmpty)
    }

    private var field: String { editing?.text ?? draft.body }

    /// What was typed after an @, up to the cursor. A message of a linked chat is changed without mentions.
    private var naming: String? {
        editing != nil && group == nil ? nil : MentionList.term(cursor.before(field))
    }

    private func mention(_ person: JSON, for term: String) {
        let name = person.text("name")
        // Somebody chosen by mistake and deleted again doesn’t count for another person of that name.
        let before = cursor.before(field)
        let without = before.dropLast(term.count + 1) + field.dropFirst(before.count)
        let kept = Mentioned.still(editing?.mentions ?? draft.mentions ?? [],in:String(without))
        if !cursor.replace(last:term.count + 1,with:"@" + name + " ") {
            let text = field.dropLast(term.count + 1) + "@" + name + " "
            if editing == nil { revise(body:text) } else { editing?.text = text }
        }
        guard !person.text("id").isEmpty else { return }
        let people = kept + [Mentioned(id:person.text("id"),name:name)]
        guard editing == nil else { editing?.mentions = people; return }
        var value = draft
        value.mentions = people
        core.edit { $0.update(value, in: id) }
    }

    private func entry(_ features: ChatFeatures) -> some View {
        let speaking = editing == nil && (voice.recording || features.voice && voice.stage == .kept)
        return HStack(alignment: .bottom) {
            if features.attach && editing == nil {
                if importing { ProgressView().padding(6) }
                else {
                    Menu {
                        let note = core.chat.text("files_note")
                        if !note.isEmpty { Section { Text(verbatim:note) } }
                        if features.photo {
                            Button { photos = true } label: {
                                Label(features.file ? "Photo or video" : "Photo", systemImage:"photo.on.rectangle").shown()
                            }
                        }
                        if features.file { Button { choosingFiles = true } label: { Label("Files", systemImage:"doc").shown() } }
                    } label: { Image(systemName:"paperclip").shown().font(.title2).padding(6) }
                    .accessibilityLabel("Attach media or files").opacity(speaking ? 0 : 1)
                }
            }
            ChatMessageField(text: Binding(get: { editing?.text ?? draft.body }, set: {
                if editing == nil { revise(body: $0) } else { editing?.text = $0 }
            }), focused: $focused, paste: features.photo && editing == nil ? paste : nil, cursor: cursor)
                // It stays there with its keyboard while a voice message is recorded over it.
                .opacity(speaking ? 0 : 1).accessibilityHidden(speaking)
            if editing != nil { editButton }
            else if speaking && !voice.recording {
                SendButton { followingLatest = true; latestRequest += 1; voice.send() }.frame(width:40,height:40)
            } else if voice.recording || features.voice && draft.body.isEmpty && draft.quote.isEmpty && pasted.isEmpty {
                VoiceMicButton(voice:voice)
            } else { sendButton }
        }
        .overlay(alignment:.bottom) { if speaking { VoiceRow(voice:voice,chat:id).padding(.trailing,48) } }
        .overlay(alignment:.bottomTrailing) {
            ZStack {
                if voice.recording {
                    VoiceKnob(voice:voice).transition(reduced ? .opacity : .scale(scale:0.2).combined(with:.opacity))
                } else if speaking {
                    Button { voice.goOn() } label: {
                        Image(systemName:"mic.fill").shown().font(.system(size:18)).frame(width:40,height:40)
                            .background(.regularMaterial,in:Circle()).overlay(Circle().stroke(.separator,lineWidth:0.5)).contentShape(Circle())
                    }.buttonStyle(.plain).foregroundStyle(.tint).accessibilityLabel("Continue recording").offset(y:-56)
                }
            }.frame(width:40,height:40).allowsHitTesting(speaking)
        }
        .overlay(alignment:.topTrailing) {
            if voice.hint {
                Words("Hold to record audio").font(.subheadline).foregroundStyle(.white).fixedSize()
                    .padding(.horizontal,12).padding(.vertical,8).background(.black.opacity(0.75),in:Capsule())
                    .offset(y:-52).transition(.opacity).allowsHitTesting(false)
            }
        }
        .animation(reduced ? nil : voice.recording ? .spring(response:0.5,dampingFraction:0.55) : .easeOut(duration:0.18),value:voice.stage)
        .animation(.easeInOut(duration:0.2),value:voice.hint)
        .alert(Text(verbatim:ScreenCover.own("Microphone is off")),isPresented:$voice.off) {
            Button(words:"Open Settings") { if let settings = URL(string:UIApplication.openSettingsURLString) { openURL(settings) } }
            Button(words:"Not now",role:.cancel) {}
        } message: { Words("To record voice messages, allow the microphone for SZ Chat in Settings.") }
        .alert(Text(verbatim:ScreenCover.own("Trim to selected range?")),isPresented:$voice.asksToCut) {
            Button(words:"Record") { voice.cutAndGoOn() }
            Button(words:"Cancel",role:.cancel) {}
        } message: { Words("Audio outside that range will be discarded, and recording will start immediately.") }
        .disabled(!core.chat.object("composer").flag("enabled"))
        .onChange(of: core.notice) { _, value in if value != nil { sending = false } }
        .onChange(of: core.ready) { _, value in if !value { sending = false } }
    }

    private var editButton: some View {
        Button {
            guard let editing else { return }
            var fields: JSON = ["text":editing.text.trimmingCharacters(in:.whitespacesAndNewlines)]
            let named = Mentioned.fields(editing.mentions,in:editing.text,of:id)
            if !named.isEmpty { fields["mentions"] = named }
            run("edit_message",editing.id,fields)
            self.editing = nil
        } label: { Image(systemName:"checkmark.circle.fill").shown().font(.largeTitle) }
        .disabled(editing?.text.trimmingCharacters(in:.whitespacesAndNewlines).isEmpty != false)
        .accessibilityLabel("Save")
    }

    private func paste(_ media: PendingMedia?) {
        guard pasted.count < 20 else { core.notice = "Send these photos first. One message can have up to 20."; return }
        guard let picture = media.flatMap({ PastedPicture.keep($0,for:id,account:core.folderAccount) }) else {
            core.notice = "This photo couldn’t be opened. Try another one."
            return
        }
        pasted.append(picture)
    }

    private func drop(_ pictures: [PastedPicture]) {
        pictures.forEach { $0.remove() }
        pasted.removeAll { pictures.contains($0) }
    }

    private var sendButton: some View {
        SendButton {
            guard core.ready, core.chat.text("conversation_id") == id else { return }
            let value = draft
            let empty = written.isEmpty
            guard !ChannelChat.isRef(id) || written.unicodeScalars.count <= ChannelChat.longest, value.outgoing.utf8.count <= (core.chat.object("composer")["max_text_bytes"] as? Int ?? 32768) else {
                core.notice = "This message is too long. Shorten the message or remove the quote."
                return
            }
            guard !pasted.isEmpty else { send(value); return }
            let pictures = pasted
            sending = true
            latestRequest += 1
            core.copyOut(pictures.map(\.url)) { files in
                guard let files else {
                    sending = false
                    core.notice = "This attachment could not be saved."
                    return
                }
                guard empty else { send(value,with:files) { drop(pictures) }; return }
                core.sendFiles(files,to:id,token:UUID().uuidString) {
                    drop(pictures)
                    sending = false
                    if followingLatest { latestRequest += 1 }
                }
            }
        }
        .disabled(sending || (written.isEmpty && pasted.isEmpty))
    }

    private var written: String { draft.body.trimmingCharacters(in:.whitespacesAndNewlines) }

    private func send(_ value: Draft, with files: [JSON] = [], done: @escaping () -> Void = {}) {
        sending = true
        latestRequest += 1
        ChannelChat.fitting(files,for:id) { files in
            guard let files else { sending = false; core.notice = ChannelChat.unreadable; return }
            deliver(value,with:files,done:done)
        }
    }

    private func deliver(_ value: Draft, with files: [JSON], done: @escaping () -> Void) {
        // A group has a call of its own for text alone.
        let group = files.isEmpty ? group : nil
        var fields: JSON = [group == nil ? "conversation_id" : "group_id":group ?? id,
                            "text":value.outgoing, "client_token":value.token]
        if group == nil, !value.quote.isEmpty, let quoted = value.quoteID {
            fields["quote_item_id"] = quoted
            // The quote goes on its own there.
            if ChannelChat.isRef(id) { fields["text"] = value.body.trimmingCharacters(in:.whitespacesAndNewlines) }
        }
        if !files.isEmpty { fields["attachments"] = files }
        if LinkedChat.isRef(id) || GroupChat.rawID(id) != nil {
            let named = Mentioned.fields(value.mentions ?? [],in:value.body,of:id)
            if !named.isEmpty { fields["mentions"] = named }
        }
        func tidy() { ChannelChat.tidy(files,for:id) }
        core.call(group == nil ? "send_message" : "send_group_message", fields, failure: { reply in
            tidy()
            sending = false
            let message = reply.text("message")
            core.notice = ChannelChat.reason(reply.text("code"),in:id) ?? GroupChat.reason(reply.text("code"))
                ?? (message.isEmpty ? "Couldn’t send the message. Try again." : message)
        }) { _ in
            tidy()
            done()
            core.edit { $0.acknowledge(value, in: id) }
            sending = false
            if followingLatest { latestRequest += 1 }
        }
    }
}

/// What is being answered or changed, above the message field.
struct FieldBanner: View {
    let text: QuotedText
    let cancel: String
    let action: () -> Void

    var body: some View {
        HStack {
            text
            Spacer()
            Button(action:action) { Image(systemName: "xmark.circle.fill").shown() }.accessibilityLabel(cancel)
        }
        .padding(.horizontal, 8)
        .transition(.opacity.combined(with: .move(edge: .bottom)))
    }
}

struct SendButton: View {
    let action: () -> Void
    var body: some View {
        Button(action:action) { Image(systemName: "arrow.up.circle.fill").shown().font(.largeTitle) }.accessibilityLabel("Send")
    }
}

struct ChatMessageField: View {
    @Binding var text: String
    let focused: FocusState<Bool>.Binding
    /// Set where a pasted picture can be sent too.
    var paste: ((PendingMedia?) -> Void)?
    var cursor: FieldCursor?

    var body: some View {
        TextField("Message", text:$text, axis:.vertical)
            .background(PicturePaste(use:paste,cursor:cursor))
            .focused(focused)
            .autocorrectionDisabled().lineLimit(1...5).padding(.horizontal,14).padding(.vertical,9)
            .background(.background, in:RoundedRectangle(cornerRadius:20))
    }
}

enum ConversationAnchor: Hashable { case viewport, latest, new }

/// A message on screen, known by its own id.
struct ShownMessage: Identifiable {
    let id: String
    let item: JSON
    static func rows(_ items: [JSON]) -> [ShownMessage] {
        var seen = Set<String>()
        return items.compactMap { item in
            let id = item.text("item_id")
            return seen.insert(id).inserted ? ShownMessage(id: id, item: item) : nil
        }
    }
}

/// A message is drawn again only when something about it changed, not with every letter typed below.
private struct SettledRow<Content: View>: View, Equatable {
    let item: JSON
    let features: ChatFeatures
    let canWrite: Bool
    /// nil while messages aren’t being selected.
    let picked: Bool?
    let original: Bool
    let translated: Bool
    let quote: String?
    @ViewBuilder let content: () -> Content
    var body: some View { VStack(spacing: 0) { content() } }
    static func == (a: Self, b: Self) -> Bool {
        a.canWrite == b.canWrite && a.picked == b.picked && a.original == b.original && a.translated == b.translated && a.quote == b.quote && a.features == b.features
            && NSDictionary(dictionary: a.item).isEqual(to: b.item)
    }
}

struct ConversationBottom: PreferenceKey {
    static let defaultValue: CGFloat? = nil
    static func reduce(value: inout CGFloat?, nextValue: () -> CGFloat?) { value = nextValue() ?? value }
}
