import Photos
import SwiftUI

/// What one can do with a message. Every conversation has the same menu, without what it can’t do.
struct MessageMenu {
    let item: JSON
    let features: ChatFeatures
    let canWrite: Bool
    let translating: Bool
    /// The quote in it is shown in the reader's language.
    let quoteTranslated: Bool
    /// The message was switched back from its translation.
    let original: Bool
    /// The address or coordinates in it that the finger is held on.
    var place: MessagePlace?
    let act: (Action) -> Void

    enum Action { case again, info, reply, forward, copy, openPlace(MessagePlace), copyPlace(MessagePlace), copyPart(String), copyTranslation(String), reactions(Reactions.Target), translate, switched, copyLink(String), select, save, share(String), react(Reactions.Change), edit, recall, delete, mark(Bool), decline, stop, sticker(String, Bool), makeSticker(String) }

    private func offers(_ action: String) -> Bool { item.rows("actions").contains { $0.text("action") == action } }

    private static func action(_ name: String, _ item: JSON) -> JSON { item.rows("actions").first { $0.text("action") == name } ?? [:] }
    /// What to ask before a message is taken back.
    static func recall(_ item: JSON) -> JSON { action("recall_message",item).object("confirm") }
    /// What to ask before its changed text goes out. Empty where nothing has to be asked.
    static func edit(_ item: JSON) -> JSON { action("edit_message",item).object("confirm") }

    /// Some chats allow it only for a short time, which can end while the menu or a question is open.
    static func tooLate(_ name: String, _ id: String, in chat: JSON) -> Bool {
        guard let now = chat.rows("items").first(where:{ $0.text("item_id") == id }) else { return false }
        return action(name,now).isEmpty
    }
    static func tooLate(_ name: String) -> String {
        name == "recall_message" ? "It’s too late to delete this message for everyone." : "It’s too late to change this message."
    }

    private func button(_ title: String, _ image: String, destructive: Bool = false, _ action: Action) -> UIAction {
        UIAction(title:title,image:UIImage(systemName:image),attributes:destructive ? .destructive : []) { _ in act(action) }
    }

    static func replies(_ item: JSON, _ features: ChatFeatures) -> Bool {
        features.quote && ["message", "transfer"].contains(item.text("kind")) && !MessageContent(item).title.isEmpty && (!features.mark || ChannelChat.sent(item))
    }

    /// Nil where there is nothing to do.
    var menu: UIMenu? {
        guard ["message", "transfer"].contains(item.text("kind")) else { return nil }
        let message = MessageContent(item)
        var rows = [UIMenuElement]()
        let canReact = features.canReact(item)
        if canReact {
            let target = Reactions.Target(item,features)
            rows.append(Reactions.bar(target,more:{ act(.reactions(target)) }) { act(.react($0)) })
        }
        if let place {
            rows.append(button(ScreenCover.own("Open in maps"),"map",.openPlace(place)))
            rows.append(button(place.point == nil ? ScreenCover.own("Copy address") : ScreenCover.own("Copy coordinates"),"doc.on.doc",.copyPlace(place)))
        }
        if SendAgain.can(item) { rows.append(button("Try again","arrow.clockwise",.again)) }
        if canWrite && Self.replies(item,features) { rows.append(button("Reply","arrowshape.turn.up.left",.reply)) }
        if ForwardBatch([item]) != nil { rows.append(button("Forward","arrowshape.turn.up.right",.forward)) }
        if !message.body.isEmpty || message.picture != nil { rows.append(button("Copy","doc.on.doc",.copy)) }
        // Only the library says which stickers can be kept.
        if let sticker = item.text("sticker_id").nonempty, let mine = item["my_sticker"] as? Bool, Friends.shared.supportsStickers {
            rows.append(mine ? button(ScreenCover.own("Remove from stickers"),"minus.circle",.sticker(sticker,false))
                             : button(ScreenCover.own("Add to stickers"),"plus.circle",.sticker(sticker,true)))
        } else if StickerMaker.can(item), let path = message.path {
            rows.append(button(ScreenCover.own("Add to stickers"),"plus.circle",.makeSticker(path)))
        }
        if let part = Self.part(message.body,item.text("item_id"),features.hides) { rows.append(button("Copy part","text.cursor",.copyPart(part))) }
        if let words = VoiceText.words(item) { rows.append(button("Copy text","doc.on.doc",.copyTranslation(words))) }
        let translated = Translation.words(item)
        if let translated { rows.append(button("Copy translation","character.bubble",.copyTranslation(translated))) }
        // Under a message translated on its own there is a line for it.
        if translated != nil ? translating && !item.object("translation").flag("uncertain") : quoteTranslated {
            rows.append(original ? button("Show translation","character.bubble",.switched) : button("Show original","text.bubble",.switched))
        }
        if features.translates, Friends.shared.translatesSingle ? Translation.can(item) : translating && (Translation.onRequest(item) || Translation.missing(item) != nil) {
            rows.append(button("Translate","character.bubble",.translate))
        }
        if SharedCard(item)?.url != nil { rows.append(button("Copy link","link",.copyLink(item.object("card").text("url")))) }
        if let path = message.path, PrivateMedia.directory(of:path) != nil {
            if ["photo","video"].contains(message.media) { rows.append(button("Save to Photos","square.and.arrow.down",.save)) }
            rows.append(button("Share","square.and.arrow.up",.share(path)))
        }
        if offers("edit_message") { rows.append(button("Edit","pencil",.edit)) }
        if features.mark && ChannelChat.markable(item) {
            rows.append(item.object("done").isEmpty ? button("Mark as done","checkmark.seal",.mark(true)) : button("Mark as open","arrow.uturn.backward",.mark(false)))
        }
        rows.append(button("Select","checkmark.circle",.select))
        // Where a file has buttons of its own, these are among them.
        if item.text("direction") != "out" && ["photo","video","voice"].contains(message.media) {
            if offers("decline_offer") { rows.append(button("Decline","xmark",.decline)) }
            if offers("cancel_transfer") { rows.append(button("Stop download","xmark",destructive:true,.stop)) }
        }
        if features.info { rows.append(button("Info","info.circle",.info)) }
        if features.deleteMessage { rows.append(button("Delete","trash",destructive:true,.delete)) }
        if offers("recall_message") {
            rows.append(button(Self.action("recall_message",item).text("label").nonempty ?? "Delete for everyone","trash",destructive:true,.recall))
        }
        // What the sign under the message stands for.
        let status = MessageEnd.failed(item) ? MessageEnd.why(item) : MessageEnd.meaning(item) ?? ""
        let scope = canReact && features.localReactions ? "Reactions · " + Reactions.deviceLabel : ""
        return UIMenu(title:[scope,status].filter { !$0.isEmpty }.joined(separator:"\n"),children:rows)
    }

    /// The words to choose from, where there is more than one to choose. Hidden ones only once they were shown.
    private static func part(_ body: String, _ item: String, _ hides: Bool) -> String? {
        let text = body.trimmingCharacters(in:.whitespacesAndNewlines)
        guard text.contains(where:\.isWhitespace) || text.count > 12 || text.count > 2 && text.unicodeScalars.contains(where:{ (0x3040...0x9fff).contains($0.value) || (0xac00...0xd7a3).contains($0.value) }) else { return nil }
        let words = MessageWords.read(body,hides:hides)
        return MainActor.assumeIsolated { ShownWords.shared.items.contains(item) } ? words.plain : words.masked
    }
}

/// The system's Share for the file of a message.
enum MessageShare {
    static func open(_ path: String) {
        guard PrivateMedia.directory(of:path) != nil else { return }
        show(URL(fileURLWithPath:path))
    }

    /// The photo of a person or a group that is open.
    static func open(_ image: UIImage) { show(image) }

    private static func show(_ item: Any) {
        guard let window = UIApplication.shared.connectedScenes.compactMap({ ($0 as? UIWindowScene)?.keyWindow }).first,
              var page = window.rootViewController else { return }
        while let next = page.presentedViewController, !next.isBeingDismissed { page = next }
        let share = UIActivityViewController(activityItems:[item],applicationActivities:nil)
        // An iPad shows it at a place of the page.
        share.popoverPresentationController?.sourceView = page.view
        share.popoverPresentationController?.sourceRect = CGRect(x:page.view.bounds.midX,y:page.view.bounds.midY,width:1,height:1)
        share.popoverPresentationController?.permittedArrowDirections = []
        page.present(share,animated:true)
    }
}

enum MessageClipboard {
    static func copy(_ items: [JSON], hides: Bool = true) {
        let messages = items.map(MessageContent.init)
        if messages.count == 1, messages[0].body.isEmpty, let path = messages[0].picture,
           let image = UIImage(contentsOfFile:path) {
            UIPasteboard.general.image = image
            return
        }
        UIPasteboard.general.string = messages.map({ MessageWords.read($0.title,hides:hides).plain }).filter { !$0.isEmpty }.joined(separator:"\n")
    }

    static func copy(_ text: String) { UIPasteboard.general.string = text }

    /// The photo of a person or a group.
    static func save(picture path: String, done: @escaping (Bool) -> Void) {
        guard ChatPictures.image(path) != nil else { done(false); return }
        add(URL(fileURLWithPath:path),video:false,done)
    }

    static func save(_ path: String, done: @escaping (Bool) -> Void) {
        guard PrivateMedia.shows(path) else { done(false); return }
        let file = URL(fileURLWithPath:path)
        add(file,video:PrivateMedia.videos.contains(file.pathExtension.lowercased()),done)
    }

    private static func add(_ file: URL, video: Bool, _ done: @escaping (Bool) -> Void) {
        PHPhotoLibrary.requestAuthorization(for:.addOnly) { status in
            guard status == .authorized || status == .limited else { DispatchQueue.main.async { done(false) }; return }
            PHPhotoLibrary.shared().performChanges({
                PHAssetCreationRequest.forAsset().addResource(with:video ? .video : .photo,fileURL:file,options:nil)
            }) { saved,_ in DispatchQueue.main.async { done(saved) } }
        }
    }
}

/// The people of a chat, a page at a time.
final class ChatMembers: ObservableObject {
    @Published private(set) var people = [JSON]()
    @Published private(set) var more = false
    @Published private(set) var loading = false
    @Published private(set) var failed = false
    private(set) var loaded = false
    /// Somebody can be on two pages, when people were added in between.
    private var read = 0

    /// How many are listed yet, or nil when nearly all are. In a large group the two numbers may never quite meet.
    func soFar(of total: Int) -> String? {
        guard loaded, !more else { return nil }
        let missing = total - people.count - (people.contains { $0.flag("self") } ? 0 : 1)
        guard missing > 0, missing * 20 > total else { return nil }
        return people.isEmpty ? "The \(total.formatted()) members aren’t listed yet" : "\(people.count.formatted()) of \(total.formatted()) members so far"
    }

    /// More people may be known by now. What is listed stays until the new list is there.
    func refresh(_ id: String, core: Friends, found: [JSON] = []) {
        guard !loading || !found.isEmpty, loaded, !more else { return }
        loading = true
        core.call("conversation_members",["conversation_id":id,"offset":found.count],showResultMessage:false,failure:{ [weak self] _ in
            self?.loading = false
        }) { [weak self] reply in
            guard let self else { return }
            let page = reply.rows("members")
            let next = found + page
            let left = reply.flag("more") && !page.isEmpty
            if left && next.count <= people.count { refresh(id,core:core,found:next); return }
            var seen = Set<String>()
            read = next.count
            people = next.filter { seen.insert($0.text("id")).inserted }
            more = left
            loading = false
        }
    }

    /// Everyone is needed to find a person by name.
    func load(_ id: String, core: Friends, all: Bool = false) {
        guard !loading, !loaded || more || failed else { return }
        loading = true
        failed = false
        core.call("conversation_members",["conversation_id":id,"offset":read],showResultMessage:false,failure:{ [weak self] _ in
            self?.loading = false
            self?.failed = true
        }) { [weak self] reply in
            guard let self else { return }
            var seen = Set(people.map { $0.text("id") })
            let page = reply.rows("members")
            read += page.count
            people += page.filter { seen.insert($0.text("id")).inserted }
            more = reply.flag("more") && !page.isEmpty
            loading = false
            loaded = true
            if all && more { load(id,core:core,all:true) }
        }
    }
}

/// The page behind the picture and the title of a linked group.
struct ChatMembersPage: View {
    let id: String
    /// The group in the list, known before the rest of it is.
    let row: JSON
    @ObservedObject var members: ChatMembers
    let message: (String) -> Void
    @EnvironmentObject private var core: Friends
    @State private var query = ""
    private var chat: JSON { core.chat.text("conversation_id") == id ? core.chat : [:] }
    private var listed: Bool { ChatFeatures(chat,id:id).members }

    var body: some View {
        List {
            let people = members.people.filter { PickMatch.matches(query,$0.flag("self") ? "You" : $0.text("name")) }
            let header = chat.object("header")
            let total = chat["member_count"] as? Int ?? 0
            Section {
                VStack(spacing:10) {
                    PersonPicture(avatar:[header.object("avatar"),row.object("avatar")].first { !$0.isEmpty } ?? [:],name:header.text("title").nonempty ?? row.text("title"))
                    Text(name:header.text("title").nonempty ?? row.text("title")).font(.title.weight(.medium)).multilineTextAlignment(.center)
                    if total > 0 { Text(verbatim:"\(total.formatted()) members").foregroundStyle(.secondary) }
                    InfoActions(mute:id,before:row) { Button { message(id) } label: { Label("Message",systemImage:"bubble.left").shown() } }
                }.infoHeader()
            }
            SharedMediaRow(chat:id,title:header.text("title").nonempty ?? row.text("title"))
            TranslateChat(id:id)
            if listed { Section("Members") {
                if let soFar = members.soFar(of:total) { Text(soFar).shown().font(.subheadline).foregroundStyle(.secondary) }
                PickSearch(query:$query,count:max(total,members.people.count))
                if people.isEmpty && !query.isEmpty && !members.loading && !members.more { NothingFound() }
                ForEach(people.indices,id:\.self) { index in
                    let person = people[index]
                    NavigationLink {
                        PersonProfile(person:PersonRef(conversation:id,member:person.text("id"),name:person.text("name"),
                                                       avatar:person.object("avatar")),message:message)
                    } label: {
                        HStack(spacing:12) {
                            Avatar(row:["avatar":person.object("avatar")],size:36)
                            Text(name:person.flag("self") ? "You" : person.text("name"))
                        }
                    }
                }
                if members.loading { ProgressView().frame(maxWidth:.infinity) }
                else if members.failed { Button(words:"Try again") { members.load(id,core:core) } }
                else if members.more { Button(words:"Load more people") { members.load(id,core:core) } }
            } }
        }
        .onChange(of:listed,initial:true) { _,listed in if listed && !members.loaded { members.load(id,core:core) } }
        .onChange(of:query) { _,_ in members.load(id,core:core,all:true) }
        // A new view comes with every change in the chat.
        .onReceive(core.$chat.debounce(for:.milliseconds(500),scheduler:DispatchQueue.main)) { now in
            guard now.text("conversation_id") == id, members.soFar(of:now["member_count"] as? Int ?? 0) != nil else { return }
            members.refresh(id,core:core)
        }
        .screen("Group info").navigationBarTitleDisplayMode(.inline)
    }
}
