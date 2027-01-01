import SwiftUI
import AVFoundation
import PhotosUI
import UniformTypeIdentifiers

struct Actions: View {
    @EnvironmentObject var core: Friends
    let item: JSON
    let key: String
    var without: Set<String> = []

    private static let allowed = ["retry_item", "cancel_message", "accept_offer", "decline_offer", "cancel_transfer", "fetch_from_device", "fetch_from_friend",
                                  "accept_request", "decline_request", "cancel_request", "dismiss_request", "approve_join", "deny_join"]
    private static func offered(_ item: JSON, _ without: Set<String>) -> [JSON] {
        item.rows("actions").filter { allowed.contains($0.text("action")) && !without.contains($0.text("action")) }
    }
    static func shows(_ item: JSON, without: Set<String>) -> Bool { !offered(item,without).isEmpty }

    var body: some View {
        let actions = Self.offered(item,without)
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
    /// What to ask before the changed text goes out.
    @State var resending: JSON?
    var editing: Editing? {
        get { core.local.edits?[id] }
        nonmutating set { core.edit { $0.edits = $0.edits ?? [:]; $0.edits?[id] = newValue } }
    }
    @StateObject var roster = ChatMembers()
    @StateObject var members = GroupPeople()
    @State var cursor = FieldCursor()
    @State private var info: MessageInfo.Request?
    @State private var atBottom = false
    @Environment(\.scenePhase) private var phase
    var group: String? { GroupChat.rawID(id) }
    /// The page about this chat, over it.
    @State private var about: ChatDestination?
    @State private var person: PersonRef?
    @State private var confirmGroupCall = false
    @State private var searching = false
    @State private var removedContact = false
    @State var followingLatest = true
    /// The first new message is on the page, or there is none. Before that nothing is shown.
    @State private var placed = false
    @State private var fresh = FirstNew()
    @State private var keeper = HistoryKeeper()
    /// The oldest message there was when earlier ones were asked for.
    @State private var askedBefore: String?
    @State private var earlierFailed = false
    /// What was on screen last, for those who are told of it.
    @State private var onScreen = Kept(Set<String>())
    @State private var copying: CopyPart.Source?
    @State private var reacting: Reactions.Target?
    /// The end is out of sight, and by more than a glance.
    @State private var nearEnd = true
    @State private var farFromEnd = false
    /// The last message there was when the end was in sight.
    @State private var lastSeen = ""
    @StateObject private var open: OpenChat
    @State var latestRequest = 0
    @State private var draggingHistory = false
    @FocusState var focused: Bool
    @Environment(\.accessibilityReduceMotion) var reduced
    @Environment(\.dismiss) private var dismiss
    @Environment(\.colorScheme) private var scheme
    @Environment(\.openURL) var openURL
    var draft: Draft { core.local.drafts[id] ?? Draft() }

    init(id: String, initialMessage: String? = nil) {
        self.id = id
        self.initialMessage = initialMessage
        _voice = StateObject(wrappedValue:VoiceInput(id))
        _writer = StateObject(wrappedValue:WriteTranslated(id))
        _open = StateObject(wrappedValue:OpenChat(id))
    }

    func revise(body: String? = nil, quote: String? = nil, of item: String? = nil, from sender: FeedbackSender? = nil) {
        let value = Draft(body: body ?? draft.body, quote: quote ?? draft.quote, quoteID: quote == nil ? draft.quoteID : item,
                          feedback: quote == nil ? draft.feedback : sender,
                          mentions: body?.isEmpty == true ? nil : draft.mentions,
                          own: (body ?? draft.body).allSatisfy(\.isWhitespace) ? nil : draft.own)
        core.edit { $0.update(value, in: id) }
    }
    @State var choosingFiles = false
    @State var photos = false
    @State var picked: [PhotosPickerItem] = []
    @State var attach = Attaching()
    @StateObject var voice: VoiceInput
    @StateObject var writer: WriteTranslated
    @StateObject var typing = TypingNotice()
    @State var importing = false
    @State var pasted: [PastedPicture] = []
    /// The photos of this message go to a linked app in full quality.
    @State var original = false
    @State var sending = false
    /// The person’s stickers are where the keyboard was.
    @State var stickersOpen = false
    /// Messages switched back from their translation.
    @State var originals = Set<String>()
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
    /// The Assistant, asked about this chat.
    @State private var assisting = false
    /// The three words, compared with this friend.
    @State private var comparing = false
    /// A page that belongs to this chat is over it.
    private var under: Bool { about != nil || adding != nil || assisting || comparing }

    /// Whether a bar stands under the title and reaches up behind it.
    private func bars(_ data: JSON, _ features: ChatFeatures) -> Bool {
        picks == nil && (features.mark || TranslateBar.shows(data.object("translate")))
    }

    /// The messages with what stands above and below them.
    private func page(_ data: JSON, _ features: ChatFeatures) -> some View {
        let header = data.object("header")
        return messageHistory(data, features)
        .overlay { if LinkedChat.outside(id) { emptyChat(data).modifier(ReadableOnPhoto()) } }
        .modifier(StickerNote())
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
            } else if data.object("composer").flag("visible") {
                VStack(spacing:0) {
                    UpdateNote(banner:data.object("banner"))
                    composer(features)
                }
            }
        }
        .navigationBarTitleDisplayMode(.inline)
        .modifier(BarOnPhoto())
        .screenMark("Chat")
        .toolbar {
            if core.assistantKnows(id) {
                ToolbarItem(placement:.topBarTrailing) {
                    Button(action:assist) { Label("Ask the Assistant about this chat",systemImage:"sparkles").shown() }
                }
            }
            ToolbarItemGroup(placement: .topBarTrailing) {
                if features.contact && core.callable(id) {
                    Menu { CallChoices(id:id) } label: { Label("Call", systemImage:"phone").shown() }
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
                    Button(action:showInfo) { chatTitle(data).modifier(FeedbackCover()).modifier(TitleOnBar(bar:bars(data,features),scheme:scheme)) }
                        .buttonStyle(.plain)
                        .accessibilityHint(ChannelChat.isRef(id) ? "Opens channel info" : features.members || features.group ? "Opens group info" : "Opens contact info")
                } else {
                    chatTitle(data).modifier(FeedbackCover()).modifier(TitleOnBar(bar:bars(data,features),scheme:scheme))
                }
            }
        }
        .alert("Call group?",isPresented:$confirmGroupCall) {
            Button("Call group") { DirectCalls.shared.startGroup(id) }
            Button("Cancel",role:.cancel) {}
        } message: {
            Text(core.supportsGroupMedia ? "The call can go on after you leave." : "Only you can share video. The call ends when you leave.")
        }
    }

    var body: some View {
        let data = core.visibleChat(id)
        let features = ChatFeatures(data, id: id)
        attaching(page(data, features).environment(\.hidesWords,features.hides), features)
        .coveredSheet(item: $info) { MessageInfoSheet(request: $0) }
        .coveredSheet(item:$copying) { CopyPart(text:$0.text) }
        .coveredSheet(item:$reacting) { target in ReactionPicker(target:target) { run("react",target.id,$0.fields) } }
        .navigationDestination(item:$about) { place in
            InfoPage(place,over:true,members:roster,removed:{ removedContact = true }) { about = nil }
        }
        .navigationDestination(item:$adding) { AddFriend(id:$0) }
        .navigationDestination(isPresented:$assisting) { AssistantChat(session:core.assistant,writing:true,from:id) }
        .navigationDestination(isPresented:$comparing) { CompareWords(id:id) }
        .onReceive(core.showInChat) { place in
            if place.conversation == id, let message = place.message { about = nil; person = nil; show(message:message) }
        }
        .modifier(MarkDialogs(chat:id,marking:$marking,asked:$asked))
        .coveredSheet(isPresented:$translationSettings) {
            NavigationStack { TranslationSettings().toolbar { Button(words:"Done") { translationSettings = false } } }
        }
        .translates($translate,in:id) { focused = false; translationSettings = true }
        .downloadsLanguages($languages) { translation.downloaded(retrying:untranslated,in:id) }
        .onChange(of:features.translates) { _,now in if !now { languages = nil; askedFor = []; assisting = false } }
        .onChange(of:languages) { asked,now in
            if #available(iOS 26, *), let asked, now == nil { Task { await LanguagesHere.remember(asked) } }
        }
        .onChange(of:SeenMessages.Reading(data,id:id,active:phase == .active && core.ready && !under,revision:translation.revision),initial:true) { _,now in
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
            Button(ask.text("confirm_label").nonempty ?? "Delete",role:.destructive) { if inTime("recall_message",item.text("item_id")) { run("recall_message",item.text("item_id")) } }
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
        // A request to somebody in a linked app that was taken off the list, here or on another device.
        .task(id: requestGone) {
            guard requestGone else { return }
            // One that was accepted opens the chat instead.
            do { try await Task.sleep(for: .milliseconds(300)) } catch { return }
            if requestGone && data.text("open_conversation_id").isEmpty { dismiss() }
        }
        .onAppear {
            if removedContact { dismiss() }
            else if !core.cover(id,false,by:open.screen) { core.open(id, at: initialMessage, by: open.screen, since: open.path, open: onlyOpen) }
        }
        .onDisappear {
            seen.reading = nil
            readTo.chat = nil
            // Below its own page the chat stays as it was left.
            if !under { core.close(id, by: open.screen) }
            voice.keep()
            VoicePlayer.shared.stop()
        }
    }

    private var requestGone: Bool {
        id.hasPrefix("request:") && core.visibleChat(id).object("request").text("direction") == "outgoing" && core.ready && core.chatsReady && core.appsReady &&
            !core.list.rows("rows").contains { $0.text("conversation_id") == id }
    }

    /// Messages counted as new while this chat is on screen, such as those written before a request was accepted.
    private var newHere: Int {
        guard group == nil, !under, phase == .active, core.ready, core.chat.text("conversation_id") == id,
              let row = core.list.rows("rows").first(where: { $0.text("conversation_id") == id }), LinkedChat.quiets(row),
              // It tells a friend that all of it was read.
              LinkedChat.outside(id) || !core.tellsSeen || placed && nearEnd else { return 0 }
        return row["unread_count"] as? Int ?? 0
    }

    /// The chat with a friend while it is in front.
    private var read: String? {
        guard core.tellsSeen, core.ready, phase == .active, placed, group == nil, !LinkedChat.outside(id), id != "you",
              !id.hasPrefix("request:"), core.chat.text("conversation_id") == id, !under else { return nil }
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
              !searching, !under, person == nil, info == nil, forwarding == nil, !confirmGroupCall else { return nil }
        return GroupChat.readThrough(data, id: id)
    }

    private func showInfo() {
        focused = false
        core.cover(id,true,by:open.screen)
        about = ChatDestination(conversation:id,info:true)
    }

    private func assist() {
        focused = false
        core.cover(id,true,by:open.screen)
        assisting = true
    }

    func compareWords() {
        focused = false
        core.cover(id,true,by:open.screen)
        comparing = true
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
        core.jump(id,to:message,anew:onlyOpen)
        onlyOpen = false
    }

    private func quotes(_ look: Look) -> QuoteTaps {
        // In another chat meanwhile, this one would come back over it.
        QuoteTaps(show:{ if core.selected == id { show(message:$0) } },find:{ answer in
            let data = core.visibleChat(id)
            let group = data.flag("group") || GroupChat.rawID(id) != nil
            return await QuotedMessages(chat:id,rows:data.rows("items").filter { $0.text("kind") != "day" },more:data.flag("has_earlier"),
                                        title:group ? "" : data.object("header").text("title"),core:core).find(answer)
        },menu:{ menu($0,look) })
    }

    private func menu(_ item: JSON, _ look: Look, _ place: MessagePlace? = nil) -> UIMenu? {
        look.picked != nil ? nil : MessageMenu(item:item,features:look.features,canWrite:look.canWrite,translating:look.translated,quoteTranslated:look.words != nil,
                                               original:look.original,place:place) { act($0,item) }.menu
    }

    func answer(_ sender: FeedbackSender) {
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

    func run(_ call: String, _ item: String, _ more: JSON = [:]) {
        core.call(call,["conversation_id":id,"item_id":item].merging(more) { _,new in new },showResultMessage:false,failure:{ reply in
            core.notice = call == "recall_message" && reply.text("code") == "stale" ? MessageMenu.tooLate(call) : reply.text("message").nonempty ?? "That didn’t work. Try again."
        },done:nil)
    }

    /// Says so if it is too late.
    private func inTime(_ call: String, _ item: String) -> Bool {
        guard MessageMenu.tooLate(call,item,in:core.visibleChat(id)) else { return true }
        core.notice = MessageMenu.tooLate(call)
        return false
    }

    private func delete(_ items: [String]) {
        for item in items { run("delete_message_here",item) }
        picks = nil
    }

    private var hides: Bool { ChatFeatures(core.visibleChat(id),id:id).hides }

    private func act(_ action: MessageMenu.Action, _ item: JSON) {
        let key = item.text("item_id")
        let message = MessageContent(item)
        switch action {
        case .info: info = MessageInfo.Request(conversation:id,item:item)
        case .reply: reply(item)
        case .forward: forwarding = ForwardBatch([item])
        case .copy: MessageClipboard.copy([item],hides:hides)
        case .openPlace(let place): place.open()
        case .copyPlace(let place): MessageClipboard.copy(place.text)
        case .copyPart(let words): copying = CopyPart.Source(text:words)
        case .copyTranslation(let words): MessageClipboard.copy(MessageWords.read(words,hides:hides).plain)
        case .reactions(let target): reacting = target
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
        case .react(let change): run("react",key,change.fields)
        case .edit: if inTime("edit_message",key) { editing = Editing(id:key,text:message.body,ask:MessageMenu.edit(item).compactMapValues { $0 as? String }); focused = true }
        case .recall: if inTime("recall_message",key) { goes = beginning(item); recalling = item }
        case .again: SendAgain.shared.send([item])
        case .delete: goes = beginning(item); deleting = [key]
        case .decline: core.call("decline_offer",["transfer_id":item.text("transfer_id")])
        case .stop: core.call("cancel_transfer",["transfer_id":item.text("transfer_id")])
        case .sticker(let sticker, let on): Stickers.shared.keep(sticker,on)
        case .makeSticker(let path): StickerMaker.shared.make([.message(path)])
        case .mark(let done): if done { marking = item } else { core.mark(item,done:false,in:id) }
        }
    }

    private func reply(_ item: JSON) {
        editing = nil
        revise(quote:Draft.excerpt(MessageContent(item).title),of:item.text("item_id"),from:FeedbackSender(item))
        focused = true
    }

    /// As it reads on the page, so that one sees which message it is.
    private func beginning(_ item: JSON) -> String {
        let shown = MessageWords.preview((originals.contains(item.text("item_id")) ? nil : Translation.words(item)) ?? MessageContent(item).title,hides:hides)
        let line = shown.split(whereSeparator:\.isWhitespace).joined(separator:" ")
        let cut = line.count > 90 ? line.prefix(90) + "…" : line
        // What isn’t text has a name of our own: Photo, Voice message.
        return line.isEmpty || MessageContent(item).body.isEmpty ? cut : "“\(cut)”"
    }

    private func ask(_ keys: [String]) {
        guard !Friends.shared.leftAlone(id) else { return }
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
                let foreign = core.translatesSingle && features.translates ? items.filter(Translation.can).map { $0.text("item_id") } : []
                if (1...40).contains(foreign.count) {
                    Button { ask(foreign); picks = nil } label: { Label("Translate",systemImage:"character.bubble").shown() }
                }
                Button { MessageClipboard.copy(items,hides:features.hides); picks = nil } label: { Label("Copy",systemImage:"doc.on.doc").shown() }
                Button { forwarding = ForwardBatch(items); picks = nil } label: { Label("Forward",systemImage:"arrowshape.turn.up.right").shown() }
                    .disabled(ForwardBatch(items) == nil)
                if features.deleteMessage {
                    Button(role:.destructive) { goes = items.first.map(beginning) ?? ""; deleting = items.map { $0.text("item_id") } } label: { Label("Delete",systemImage:"trash").shown() }
                }
            }.labelStyle(.iconOnly).font(.title3).disabled(items.isEmpty)
        }.padding().background(.bar)
    }

    /// What else changes how a message is drawn.
    private struct Look: Hashable {
        let features: ChatFeatures
        let canWrite: Bool
        /// Nil while messages aren’t being selected.
        let picked: [Bool]?
        let original: Bool
        let asked: Bool
        let translated: Bool
        let quote: String?
        let words: String?
        let editing: Bool
    }

    @ViewBuilder private func row(_ row: HistoryRow, _ look: (HistoryRow) -> Look) -> some View {
        let look = look(row)
        if row.startsNew { NewMessagesLine().padding(.top,7) }
        Group {
            if row.items.count > 1 {
                let first = row.item
                AlbumBubble(row:row,openSender:sender(first),quotes:quotes(look),words:{ item in
                    AnyView(TranslatedText(item:item,text:MessageContent(item).body,original:originals.contains(item.text("item_id")),whole:look.translated) { translated($0,item.text("item_id")) })
                }) { item in
                    let key = item.text("item_id")
                    let at = row.items.firstIndex { $0.text("item_id") == key } ?? 0
                    let photo = AlbumPhoto(item:item,react:reactions(item,look),picked:look.picked?[at],delete:look.features.deleteMessage ? { act(.delete,item) } : nil)
                    if look.picked != nil { Button { pick(key) } label: { photo.allowsHitTesting(false) }.buttonStyle(.plain).accessibilityAddTraits(look.picked?[at] == true ? .isSelected : []) }
                    else { photo.modifier(touches(item,look,alone:false)) }
                }.modifier(RowMenu(menu:{ place in
                    // The words under the photos have no menu, but an address in them does.
                    place.flatMap { place in row.items.first { !$0.text("caption").isEmpty && !MessageContent($0).body.isEmpty }.flatMap { menu($0,look,place) } }
                },reply:look.picked == nil && !look.editing && look.canWrite && MessageMenu.replies(first,look.features) ? { reply(first) } : nil))
            } else if HistoryLine.shows(row.item) { HistoryLine(item:row.item,chat:id) }
            else {
                message(row.item,look,row.place)
                    .modifier(JumpMark(on:row.item.flag("highlighted")))
                    .modifier(touches(row.item,look))
            }
        }.padding(.top,row.place.isFirst ? 7 : 2)
        if !row.unsent.isEmpty { UnsentLine(items:row.unsent).padding(.top,3).allowsHitTesting(look.picked == nil) }
    }

    private func reactions(_ item: JSON, _ look: Look) -> Reactions.Actions? {
        guard look.picked == nil, look.features.canReact(item) else { return nil }
        let target = Reactions.Target(item,look.features)
        return Reactions.Actions(target:target) { run("react",target.id,$0.fields) }
    }

    /// The menu, swiping to answer and tapping twice.
    private func touches(_ item: JSON, _ look: Look, alone: Bool = true) -> RowMenu {
        let features = look.features, busy = look.picked != nil
        // It happens by accident too, and would throw away what is being edited.
        let answers = alone && !busy && !look.editing && look.canWrite && MessageMenu.replies(item,features)
        return RowMenu(menu:{ menu(item,look,$0) },reply:answers ? { reply(item) } : nil,twice:!alone || busy || !features.canReact(item) ? nil : {
            if let choice = Reactions.Target(item,features).first { run("react",item.text("item_id"),choice.fields) }
        })
    }

    private func pick(_ key: String) {
        if picks?.contains(key) == true { picks?.remove(key) } else { picks?.insert(key) }
    }

    private func sender(_ item: JSON) -> (() -> Void)? {
        guard !ChannelChat.isRef(id), !item.text("sender_id").isEmpty else { return nil }
        return { person = PersonRef(conversation:id,member:item.text("sender_id"),name:MessageContent(item).sender,avatar:item.object("sender_avatar")) }
    }

    private func translated(_ tap: TranslationLine.Tap, _ key: String) {
        switch tap {
        case .switched: originals.formSymmetricDifference([key])
        case .retry: if core.translatesSingle { ask([key]) } else { translation.retry(key,in:id) }
        case .settings: focused = false; translationSettings = true
        case .download where core.translatesSingle: ask([key])
        case .download(let language):
            untranslated = key
            languages = LanguagePair(from:language,to:translation.state.text("to"))
        }
    }

    @ViewBuilder private func message(_ item: JSON, _ look: Look, _ place: RowPlacing) -> some View {
        let features = look.features
        let key = item.text("item_id")
        let shown = askedFor.contains(key) && item.object("translation").text("state") == "waiting"
            ? item.merging(["translation":["state":"waiting","asked":true]]) { _,new in new } : item
        let bubble = MessageBubble(item:shown,chat:LinkedChat.outside(id) || GroupChat.rawID(id) != nil ? nil : id,linked:LinkedChat.isRef(id),
                                   react:reactions(item,look),
                                   quotes:look.picked == nil ? quotes(look) : nil,openSender:sender(item),
                                   resolveCard:{ run("resolve_card",key) },load:{ run("load_item",key) },
                                   original:look.original,translated:look.translated,quoteWords:look.quote,translation:{ translated($0,key) },
                                   answer:answer,showDone:{ asked = item },delete:features.deleteMessage ? { act(.delete,item) } : nil,place:place)
        if let active = look.picked?.first {
            Button { pick(key) } label: {
                HStack {
                    Image(systemName:active ? "checkmark.circle.fill" : "circle").shown()
                        .font(.title2).foregroundStyle(active ? Color.accentColor : .secondary)
                    bubble.allowsHitTesting(false)
                }.contentShape(Rectangle())
            }.buttonStyle(.plain).accessibilityLabel([MessageWords.preview(MessageContent(item).title,spoken:true,hides:hides),item.text("time_label")].filter { !$0.isEmpty }.joined(separator:", "))
                .accessibilityAddTraits(active ? .isSelected : [])
        } else { bubble }
    }

    @ViewBuilder private func emptyChat(_ data: JSON) -> some View {
        if data.rows("items").isEmpty && data["items"] != nil {
            if data.object("channel").flag("loading") || data.flag("has_earlier") { ProgressView() }
            else if onlyOpen { ContentUnavailableView("Everything is done",systemImage:"checkmark.circle").shown() }
            else if LinkedChat.isRef(id) {
                let name = data.object("app").text("name")
                if let app = core.linkedApps.first(where:{ LinkedChat.inApp(id,$0.id) }), core.older(app.id)?.canStart == true {
                    ContentUnavailableView {
                        Label("No older messages here yet",systemImage:"bubble.left").shown()
                    } description: { Words("If your phone has some, you can bring them.") } actions: {
                        Button(words:"Bring older messages") { core.bringing = OlderStart(app:app.id,chat:id) }
                    }
                } else { ContentUnavailableView {
                    Label("No messages here yet",systemImage:"bubble.left").shown()
                } description: {
                    Text(verbatim:"New messages appear here. Older ones may not be here yet" + (name.isEmpty ? "." : ": look for them in \(name).")).shown()
                } }
            }
            else { ContentUnavailableView("No messages yet",systemImage:"bubble.left").shown() }
        }
    }

    @ViewBuilder private func card(_ text: String, font: Font = .body) -> some View {
        if !text.isEmpty { Text(verbatim: text).font(font) }
    }

    /// Everything that the rows are made of. While it stays the same, none of them is looked at.
    private struct Page: Hashable {
        let turn: Int
        let new: String?
        let picks: Set<String>?
        let originals: Set<String>
        let asked: Set<String>
        let picking: Bool
        let editing: Bool
    }

    private func messageHistory(_ data: JSON, _ features: ChatFeatures) -> some View {
        let header = data.object("header")
        let items = data.rows("items")
        let request = data.object("request")
        let app = request.isEmpty ? [:] : core.list.rows("rows").first { $0.text("conversation_id") == id }?.object("app") ?? data.object("app")
        let highlight = data.text("highlight_item_id")
        let new = initialMessage == nil ? fresh.find(items,earlier:data.flag("has_earlier"),new:listed()) : nil
        let translating = Translation.shown(data.object("translate"))
        let canWrite = data.object("composer").flag("enabled")
        let quotes = Later { TranslatedQuotes(items,originals:originals) }
        let look = { (row: HistoryRow) -> Look in
            let words = quotes.value.words(in:row.item), original = !originals.isEmpty && row.items.contains { originals.contains($0.text("item_id")) }
            return Look(features:features,canWrite:canWrite,picked:picks.map { all in row.items.map { all.contains($0.text("item_id")) } },original:original,
                        asked:askedFor.contains(row.id),translated:translating,quote:original ? nil : words,words:words,editing:editing != nil)
        }
        let page = Page(turn:core.chat.text("conversation_id") == id ? core.chatTurn : -1 - core.previewTurn,new:new,picks:picks,originals:originals,asked:askedFor,picking:picks != nil,editing:editing != nil)
        let blocks = keeper.update(page,start:highlight.isEmpty ? new.map { .new($0) } ?? .end : .item(highlight),rows:{ HistoryRow.rows(items,new:new) },look:{ look($0) })
        let missed = nearEnd || lastSeen.isEmpty ? 0 : FirstNew.after(lastSeen,items)
        return GeometryReader { viewport in
            ScrollView {
                VStack(spacing:0) {
                    VStack(spacing:7) {
                        if data.flag("has_earlier") {
                            Group {
                                if earlierFailed { Button(words:"Show earlier messages") { earlierFailed = false; loadEarlier() } }
                                else { ProgressView().accessibilityLabel("Loading earlier messages") }
                            }.frame(height:40)
                        }
                        if data.text("group_state") == "invited" && data.text("group_notice").isEmpty {
                            GroupInvitation(id:id, review:showInfo)
                        } else if group != nil && data.text("group_notice").isEmpty && !data.text("group_state").isEmpty && !canWrite {
                            Text(header.text("subtitle")).font(.callout).padding(12).background(.regularMaterial, in:Capsule())
                        }
                        if !request.isEmpty { asks(request,app) }
                    }
                    HistoryList(keeper:keeper,blocks:blocks) { row($0,look) }
                }
                .padding(.vertical,HistoryKeeper.edge).padding(.horizontal,8)
                .frame(minHeight:viewport.size.height,alignment:.bottom)
            }
            .modifier(OpensMessageLinks())
            .opacity(fresh.searched && !placed ? 0 : 1)
            .scrollDismissesKeyboard(.interactively)
            .overlay(alignment:.bottomTrailing) {
                if picks == nil && !data.flag("has_later") && !nearEnd && !(fresh.searched && !placed) && (farFromEnd || missed > 0) {
                    ToNewest(new:missed) { latestRequest += 1 }.transition(.opacity)
                }
            }
            .task(id:items.isEmpty) {
                guard !items.isEmpty else { return }
                if highlight.isEmpty, fresh.needsEarlier {
                    // The first new message is further up than what is here.
                    for _ in 0..<8 where fresh.needsEarlier {
                        core.earlier()
                        try? await Task.sleep(for:.milliseconds(120))
                    }
                    if fresh.needsEarlier { fresh.give() }
                    if let first = fresh.item { keeper.go(.new(first)) }
                    // Its rows are drawn first.
                    try? await Task.sleep(for:.milliseconds(80))
                }
                if highlight.isEmpty, fresh.item != nil {
                    followingLatest = false
                    let shown = core.visibleChat(id).rows("items")
                    if let place = shown.firstIndex(where:{ $0.text("item_id") == fresh.item }) { lastSeen = place > 0 ? shown[place - 1].text("item_id") : "" }
                }
                placed = true
                try? await Task.sleep(for:.milliseconds(100))
                keeper.calm = !Task.isCancelled
                keeper.tell()
            }
            .onAppear {
                keeper.moved = { near in if followingLatest != near { followingLatest = near } }
                keeper.seen = { sight in saw(sight) }
                keeper.top = { loadEarlier() }
                keeper.tell()
            }
            .onDisappear {
                // They hold the page, and the page holds the keeper.
                keeper.moved = nil
                keeper.seen = nil
                keeper.top = nil
            }
            // The preview of the chat was shown until now.
            .onChange(of:core.reaches(id)) { _,now in if now { DispatchQueue.main.async { keeper.tell() } } }
            // Tapping the field goes to the end from there.
            .onChange(of:highlight,initial:true) { _,sought in if !sought.isEmpty { followingLatest = false } }
            .onChange(of:items.last?.text("item_id")) { _,last in if nearEnd, placed, let last { lastSeen = last } }
            .onChange(of:draggingHistory) { _,dragging in readTo.moving = dragging }
            .onChange(of:viewport.size.height) { _,_ in
                // Once the list has its new room. During layout it would run ahead of the keyboard.
                DispatchQueue.main.async { keeper.resized() }
            }
            .onChange(of:focused) { _,isFocused in
                // An answer or a change is written where the message is.
                if isFocused && !followingLatest && draft.quote.isEmpty && editing == nil { followingLatest = true; keeper.go(.end) }
            }
            .onChange(of:latestRequest) { _,_ in followingLatest = true; keeper.go(.end,animated:true) }
        }
    }

    /// What moved on the screen: for the button to the newest message, for translating, and for what was read.
    private func saw(_ sight: HistoryKeeper.Sight) {
        let near = sight.below <= 40, end = sight.below <= 14, far = sight.below > sight.height * 0.5
        if atBottom != end { atBottom = end }
        if nearEnd != near { nearEnd = near }
        if farFromEnd != far { farFromEnd = far }
        if draggingHistory != sight.moving { draggingHistory = sight.moving }
        let gone = onScreen.value.subtracting(sight.rows.keys)
        for item in gone { seen.place(item,nil); readTo.place(item,false) }
        if core.visibleChat(id).object("translate").flag("on") { for (item,frame) in sight.rows { seen.place(item,frame) } }
        if core.tellsSeen { for (item,frame) in sight.rows { readTo.place(item,ReadTo.shows(frame,in:sight.height)) } }
        let now = Set(sight.rows.keys)
        onScreen.value = now
        guard placed else { return }
        if near { if let last = core.visibleChat(id).rows("items").last?.text("item_id"), last != lastSeen { lastSeen = last } }
        // Read on the way down, for the number on the button.
        else if let lowest = sight.rows.filter({ $0.value.midY < sight.height }).max(by:{ $0.value.maxY < $1.value.maxY }), !gone.isEmpty || sight.moving { pass(lowest.key) }
    }

    /// Asked for while the person is still well below the oldest message, so that it is there in time.
    private func loadEarlier() {
        let data = core.visibleChat(id)
        guard placed, !earlierFailed, core.reaches(id), data.flag("has_earlier"), let oldest = data.rows("items").first(where:{ $0.text("kind") != "day" })?.text("item_id"), oldest != askedBefore else { return }
        askedBefore = oldest
        core.earlier { earlierFailed = true; askedBefore = nil }
        Task {
            // Nothing came. The person can try it.
            try? await Task.sleep(for:.seconds(12))
            if askedBefore == oldest, core.visibleChat(id).rows("items").first(where:{ $0.text("kind") != "day" })?.text("item_id") == oldest { earlierFailed = true; askedBefore = nil }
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
                    Text(name:header.text("title")).font(.headline).lineLimit(1)
                    if data.flag("muted") {
                        Image(systemName:"bell.slash.fill").shown().font(.caption2).foregroundStyle(.secondary).accessibilityLabel("Muted")
                    }
                }
                if core.waitsForConnection(id) {
                    Words("Waiting for connection…").lineLimit(1).font(.caption).foregroundStyle(.secondary)
                // Between friends the place of the line stays, so the name doesn’t move when it comes.
                } else if ChatFeatures(data,id:id).contact || !data.object("presence").isEmpty || !header.text("subtitle").isEmpty || !Route(header.object("route")).indicators.isEmpty {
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

    private func asks(_ request: JSON, _ app: JSON) -> some View {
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
            card(request.rows("actions").first { $0.text("action") == "dismiss_request" }?.text("note") ?? "", font: .footnote)
            card(request.text("footnote"), font: .footnote)
        }
        .multilineTextAlignment(.center).padding().background(.regularMaterial, in: RoundedRectangle(cornerRadius: 16))
    }
}

/// Worked out only if somebody asks, and then once.
private final class Later<Value> {
    private let make: () -> Value
    lazy var value = make()
    init(_ make: @escaping () -> Value) { self.make = make }
}

/// What the page remembers without being drawn again for it.
private final class Kept<Value> {
    var value: Value
    init(_ value: Value) { self.value = value }
}
