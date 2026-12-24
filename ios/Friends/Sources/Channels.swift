import PhotosUI
import SwiftUI
import UIKit

/// A channel this person can read and mostly also write in. Kept apart from chats: nothing here reaches the Assistant, folders or search.
struct FeedbackChannel: Identifiable, Hashable {
    let id: String
    let name: String
    let unread: Int
    let preview: String
    let timestamp: Int
    let canPost: Bool
    let canMark: Bool

    init?(_ row: JSON) {
        guard !row.text("id").isEmpty, !row.text("name").isEmpty else { return nil }
        id = row.text("id")
        name = row.text("name")
        unread = (row["unread"] as? NSNumber)?.intValue ?? 0
        let latest = row.object("latest")
        let author = latest.object("author")
        let writer = author.isEmpty ? "" : author.flag("mine") ? "You: " : FeedbackChannel.name(author) + ": "
        preview = latest.isEmpty ? "" : writer + (latest.text("text").nonempty ?? (author.isEmpty ? "Screenshot" : "Photo"))
        canPost = row.flag("can_post")
        canMark = row.flag("can_mark")
        timestamp = (latest["timestamp_ms"] as? NSNumber)?.intValue ?? 0
    }
}

extension FeedbackChannel {
    /// Under which name a draft for this channel is kept among those of the chats.
    static func draft(_ id: String) -> String { "channel:" + id }

    /// The ID is there only when it is known to be theirs.
    static func name(_ author: JSON) -> String {
        author.text("name").nonempty ?? author.text("friends_id").nonempty ?? "No name"
    }
}

/// Who sent feedback and can be answered. Empty for someone who didn’t leave their contact.
struct FeedbackSender: Codable, Equatable {
    var friendsID = ""
    var name = ""
    /// The chat with them, if they’re a friend.
    var chat = ""

    /// What the button to them says.
    var answer: String? {
        friendsID.isEmpty ? nil : (chat.isEmpty ? "Add " : "Message ") + (name.nonempty ?? friendsID) + (chat.isEmpty ? " to answer" : "")
    }
}

struct FeedbackItem: Identifiable, Equatable {
    /// A post is written in the channel. The rest is feedback.
    struct Post: Equatable {
        let author: String
        let mine: Bool
        let state: String
        let quoted: String
        let quoteSender: String
        let quoteText: String
    }

    /// Somebody took care of it.
    struct Done: Equatable {
        /// Such as the version it’s in. May be empty.
        let text: String
        let name: String
        let time: String
        let sending: Bool
    }

    let id: String
    /// Says that another item is done, or open again.
    let mark: Bool
    let done: Done?
    /// Not yet for what is still on its way out.
    let n: Int?
    let post: Post?
    let size: CGSize
    let text: String
    let about: String
    let received: Int
    let image: String?
    let sender: FeedbackSender

    init?(_ row: JSON) {
        n = (row["n"] as? NSNumber)?.intValue
        if row.text("kind") == "post" {
            let author = row.object("author")
            let quote = row.object("quote")
            post = Post(author:FeedbackChannel.name(author),mine:author.flag("mine"),state:row.text("state"),
                        quoted:quote.text("id"),
                        // Only what a person wrote in the channel has a name.
                        quoteSender:quote.isEmpty ? "" : quote.text("name").nonempty ?? "Feedback",
                        quoteText:quote.isEmpty ? "" : quote.text("text").nonempty ?? (quote.text("name").isEmpty ? "Screenshot" : "Photo"))
        } else { post = nil }
        guard !row.text("id").isEmpty, n != nil || post?.mine == true else { return nil }
        id = row.text("id")
        mark = row.flag("mark")
        let marked = row.object("done")
        let when = (marked["timestamp_ms"] as? NSNumber)?.intValue ?? 0
        done = marked.isEmpty ? nil
            : Done(text:marked.text("text"),name:marked.object("author").flag("mine") ? "You" : FeedbackChannel.name(marked.object("author")),
                   time:when > 0 ? ChatTime.day(when) + " " + ChatTime.clock(when) : "",sending:marked.flag("sending"))
        size = CGSize(width:(row.object("image")["width"] as? NSNumber)?.intValue ?? 0,
                      height:(row.object("image")["height"] as? NSNumber)?.intValue ?? 0)
        text = row.text("text")
        let app = row.object("app")
        let version = app.text("version") + (app.text("build").isEmpty ? "" : " (\(app.text("build")))")
        about = [row.text("screen"),version,row.text("device"),row.text("system")].filter { !$0.isEmpty }.joined(separator:" · ")
        received = (row["received_at_ms"] as? NSNumber)?.intValue ?? (row["sent_at_ms"] as? NSNumber)?.intValue ?? 0
        image = row.text("image_path").isEmpty ? nil : row.text("image_path")
        let contact = row.object("reply_to")
        sender = FeedbackSender(friendsID:contact.text("friends_id"),name:contact.text("name"),chat:contact.text("conversation_id"))
    }

    var unsent: Bool { post.map { $0.mine && $0.state != "sent" } ?? false }
    var time: String { ChatTime.day(received) + " " + ChatTime.clock(received) }
    /// How it is named where it is quoted.
    var title: String { text.nonempty ?? (post == nil ? "Screenshot" : "Photo") }
    /// The post as a message of any chat.
    func message(_ post: Post) -> JSON {
        let state = !post.mine ? "" : post.state == "failed" ? "Not sent" : post.state == "sending" ? "Sending…" : "Sent"
        var row: JSON = ["item_id":id, "direction":post.mine ? "out" : "in", "sender":post.author, "time_label":time,
                         "status":["label":state]]
        if !post.quoteText.isEmpty { row["quote"] = ["sender":post.quoteSender,"text":post.quoteText,"item_id":post.quoted] }
        if image != nil || size.width > 0 {
            row["kind"] = "transfer"
            row["media"] = "photo"
            row["caption"] = text
            var file: JSON = ["name":"Photo.jpg"]
            if let image { file["path"] = image }
            row["file"] = file
            row["thumbnail"] = ["width":Int(size.width),"height":Int(size.height)]
        } else {
            row["kind"] = "message"
            row["text"] = text
        }
        return row
    }
}

/// The picture of a message that isn’t sent yet, kept with its draft.
enum ChannelPicture {
    /// The library takes 1.9 MB with the text.
    private static let limit = 1_700_000

    static func file(_ channel: String) -> URL {
        let name = Data(channel.utf8).map { String(format:"%02x",$0) }.joined()
        return PrivateMedia.root.appendingPathComponent("ChannelDrafts",isDirectory:true).appendingPathComponent(name + ".jpg")
    }

    static func image(_ channel: String) -> UIImage? {
        (try? Data(contentsOf:file(channel))).flatMap(UIImage.init(data:))
    }

    static func keep(_ picked: URL, for channel: String) async -> UIImage? {
        await Task.detached(priority:.userInitiated) {
            let target = file(channel)
            guard let bytes = SmallPicture.fitting(picked,limit:limit),
                  (try? FileManager.default.createDirectory(at:target.deletingLastPathComponent(),withIntermediateDirectories:true)) != nil,
                  (try? bytes.write(to:target,options:[.atomic,.completeFileProtection])) != nil else { return nil }
            return UIImage(data:bytes)
        }.value
    }

    /// A picture doesn’t outlive its channel, also after changing to another profile.
    static func keepOnly(_ channels: [String]) {
        let known = Set(channels.map { file($0).lastPathComponent })
        let folder = file("").deletingLastPathComponent()
        for old in (try? FileManager.default.contentsOfDirectory(at:folder,includingPropertiesForKeys:nil)) ?? []
        where !known.contains(old.lastPathComponent) { try? FileManager.default.removeItem(at:old) }
    }

    static func remove(_ channel: String) { try? FileManager.default.removeItem(at:file(channel)) }
}

extension Friends {
    /// The library fetches new items while the app is in front.
    func watchChannels() {
        guard ready, supportsFeedback else { return }
        call("channels_watch",["on":sceneActive],showResultMessage:false,failure:{ _ in },done:nil)
    }

    func refreshChannels() {
        guard ready, supportsFeedback else { return }
        call("channels",[:],showResultMessage:false,failure:{ _ in }) { [weak self] result in
            guard let self, self.supportsFeedback else { return }
            self.channels = result.rows("channels").compactMap(FeedbackChannel.init)
            ChannelPicture.keepOnly(self.channels.map(\.id))
        }
    }
}

struct ChannelIcon: View {
    var size: CGFloat = 52
    var body: some View {
        Image(systemName:"exclamationmark.bubble.fill").shown().font(.system(size:size * 0.42,weight:.semibold))
            .foregroundStyle(.white).frame(width:size,height:size).background(Color.orange.gradient,in:Circle())
            .accessibilityHidden(true)
    }
}

struct ChannelRows: View {
    @EnvironmentObject private var core: Friends
    let query: String
    let choose: (String) -> Void

    var body: some View {
        ForEach(core.channels.filter { query.isEmpty || $0.name.localizedCaseInsensitiveContains(query) }) { channel in
            Button { choose(channel.id) } label: {
                HStack(spacing:12) {
                    ChannelIcon()
                    VStack(alignment:.leading,spacing:4) {
                        Text(verbatim:channel.name).font(.headline).lineLimit(1)
                        if !channel.preview.isEmpty {
                            Text(verbatim:channel.preview).foregroundStyle(.secondary).font(.subheadline).lineLimit(2)
                        }
                    }
                    Spacer()
                    VStack(alignment:.trailing,spacing:6) {
                        if channel.timestamp > 0 {
                            Text(verbatim:ChatTime.list(channel.timestamp)).shown().font(.caption).foregroundStyle(.secondary)
                        }
                        UnreadBadge(count:channel.unread)
                    }
                    Image(systemName:"chevron.right").shown().font(.caption.bold()).foregroundStyle(.tertiary)
                }.contentShape(Rectangle())
            }.buttonStyle(.plain)
        }
    }
}

struct ChannelView: View {
    let id: String
    @EnvironmentObject private var core: Friends
    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var phase
    @State private var items = [FeedbackItem]()
    @State private var more = false
    @State private var loading = true
    @State private var asking = false
    /// Earlier ones are on their way; the next change brings them.
    @State private var earlier = false
    @State private var failed = false
    @State private var deleting: FeedbackItem?
    @State private var leaving = false
    @State private var writing: String?
    @State private var chat: String?
    /// The next change shows what was just written.
    @State private var posted = false
    /// Shows only what nobody has marked as done.
    @State private var onlyOpen = false
    /// Answers to an earlier question don’t count after the list was changed.
    @State private var turn = 0
    @State private var refreshing = false
    @State private var again = false
    @State private var marking: FeedbackItem?
    @State private var asked: FeedbackItem?
    @State private var words = ""
    /// What couldn’t be saved is still there the next time.
    @State private var unsaved = ""

    private var channel: FeedbackChannel? { core.channels.first { $0.id == id } }

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(alignment:.leading,spacing:12) {
                    if more, let first = items.first(where:{ $0.n != nil })?.n {
                        ProgressView().frame(maxWidth:.infinity).padding(8).id(first).onAppear { load(before:first) }
                    }
                    ForEach(items) { item in
                        row(item) { id in withAnimation { proxy.scrollTo(id,anchor:.center) } }
                            .contextMenu { menu(item) }.id(item.id)
                    }
                }.padding(12)
            }
            .onChange(of:items.last?.id) { _,last in
                guard posted, let last else { return }
                posted = false
                withAnimation { proxy.scrollTo(last,anchor:.bottom) }
            }
        }
        .defaultScrollAnchor(.bottom)
        .background(Wallpaper(chat:true).ignoresSafeArea())
        .overlay {
            if items.isEmpty {
                if failed {
                    ContentUnavailableView {
                        Label("Couldn’t load feedback",systemImage:"exclamationmark.bubble").shown()
                    } actions: { Button(words:"Try again") { refresh() } }
                } else if loading || more { ProgressView() }
                else if onlyOpen { ContentUnavailableView("Nothing open",systemImage:"checkmark.circle").shown() }
                else { ContentUnavailableView(channel?.canPost == true ? "Nothing here yet" : "No feedback yet",systemImage:"exclamationmark.bubble").shown() }
            }
        }
        .safeAreaInset(edge:.bottom) {
            if channel?.canPost == true {
                ChannelField(id:id,quoted:{ quoted in items.first { $0.id == quoted } },answer:answer) {
                    posted = true
                    // An answer isn’t among the open ones.
                    if onlyOpen { onlyOpen = false } else { refresh() }
                }
            }
        }
        .safeAreaInset(edge:.top) {
            if channel?.canMark == true || onlyOpen {
                Picker("Show",selection:$onlyOpen) {
                    Text("All").tag(false)
                    Text("Open").tag(true)
                }.pickerStyle(.segmented).padding(.horizontal,12).padding(.vertical,6).background(.bar)
            }
        }
        .navigationBarTitleDisplayMode(.inline)
        .screen("Feedback channel",title:channel?.name ?? "")
        .scanButton()
        .toolbar {
            ToolbarItem(placement:.topBarTrailing) {
                Menu {
                    Button(role:.destructive) { leaving = true } label: { Label("Remove from chats",systemImage:"minus.circle").shown() }
                } label: { Label("More",systemImage:"ellipsis.circle").shown() }
            }
        }
        .navigationDestination(item:$writing) { AddFriend(id:$0) }
        .navigationDestination(item:$chat) { Chat(id:$0) }
        .alert(deleting?.post == nil ? "Delete this feedback?" : "Delete this message?",isPresented:Binding(get:{ deleting != nil },set:{ if !$0 { deleting = nil } }),
               presenting:deleting) { item in
            Button("Delete",role:.destructive) { delete(item) }
            Button("Cancel",role:.cancel) {}
        } message: { item in Text(item.unsent ? "It hasn’t been sent to anyone." : "It’s deleted for everyone in this channel.") }
        .modifier(MarkDialogs(marking:$marking,asked:$asked,words:$words) { mark($0,done:true) })
        .alert("Remove \(channel?.name ?? "") from your chats?",isPresented:$leaving) {
            Button("Remove",role:.destructive) {
                core.call("channel_remove",["channel_id":id]) { _ in
                    core.edit { $0.forget(FeedbackChannel.draft(id)) }
                    ChannelPicture.remove(id)
                    dismiss()
                }
            }
            Button("Cancel",role:.cancel) {}
        } message: { Text("To read it again, scan its QR code.") }
        .onChange(of:core.feedbackRevision,initial:true) { _,_ in
            refresh()
            if earlier, let first = items.first(where:{ $0.n != nil })?.n { load(before:first) }
        }
        .onChange(of:onlyOpen) { _,_ in
            turn += 1
            (items,more,loading,asking,earlier,failed,refreshing,again) = ([],false,true,false,false,false,false,false)
            refresh()
        }
        .onChange(of:phase) { _,_ in markRead() }
        .onChange(of:core.ready) { _,ready in
            guard !ready else { return }
            turn += 1
            (items,asking,refreshing,again) = ([],false,false,false)
        }
    }

    @ViewBuilder private func row(_ item: FeedbackItem, show: @escaping (String) -> Void) -> some View {
        if let post = item.post {
            VStack(alignment:post.mine ? .trailing : .leading,spacing:4) {
                MessageBubble(item:item.message(post),
                              openQuote:items.contains { $0.id == post.quoted } ? { show($0) } : nil)
                if item.unsent && post.state == "failed" {
                    Button(words:"Try again") { retry(item) }.buttonStyle(.bordered)
                }
                if let done = item.done { DoneLabel(done:done) { asked = item }.padding(.horizontal,17) }
            }.frame(maxWidth:.infinity,alignment:post.mine ? .trailing : .leading)
        } else { ChannelItem(item:item,write:{ answer(item.sender) }) { asked = item } }
    }

    @ViewBuilder private func menu(_ item: FeedbackItem) -> some View {
        if channel?.canPost == true && !item.unsent {
            Button {
                let old = core.local.drafts[FeedbackChannel.draft(id)] ?? Draft()
                core.edit { $0.update(Draft(body:old.body,quote:Draft.excerpt(item.title),quoteID:item.id,
                                          feedback:item.post == nil ? item.sender : nil),in:FeedbackChannel.draft(id)) }
            } label: { Label("Reply",systemImage:"arrowshape.turn.up.left").shown() }
        }
        if channel?.canMark == true && !item.mark && item.n != nil {
            if item.done == nil {
                Button { words = unsaved; marking = item } label: { Label("Mark as done",systemImage:"checkmark.circle").shown() }
            } else {
                Button { mark(item,done:false) } label: { Label("Mark as open",systemImage:"arrow.uturn.backward").shown() }
            }
        }
        if !item.text.isEmpty {
            Button { MessageClipboard.copy([["kind":"message","text":item.text]]) } label: { Label("Copy",systemImage:"doc.on.doc").shown() }
        }
        Button(role:.destructive) { deleting = item } label: { Label("Delete",systemImage:"trash").shown() }
    }

    private func answer(_ sender: FeedbackSender) {
        if sender.chat.isEmpty { writing = sender.friendsID } else { chat = sender.chat }
    }

    private func retry(_ item: FeedbackItem) {
        core.call("channel_retry",["channel_id":id,"item":item.id],showResultMessage:false,failure:{ error in
            if error.text("code") == "not_found" { refresh(); return }
            core.notice = "Couldn’t send it. Check your connection and try again."
        }) { _ in refresh() }
    }

    private func mark(_ item: FeedbackItem, done: Bool) {
        let text = MarkDialogs.short(words.split(whereSeparator:\.isNewline).joined(separator:" ").trimmingCharacters(in:.whitespaces))
        var fields: JSON = ["channel_id":id,"item":item.id,"done":done]
        if done && !text.isEmpty { fields["text"] = text }
        core.call("channel_done",fields,showResultMessage:false,failure:{ error in
            if done { unsaved = text }
            switch error.text("code") {
            case "not_found": refresh()
            case "busy": core.notice = "Many messages are still waiting to be sent. Try again in a few minutes."
            default: core.notice = done ? "Couldn’t mark it as done. Try again." : "Couldn’t mark it as open. Try again."
            }
        }) { _ in
            if done { unsaved = "" }
            refresh()
        }
    }

    private func ask(_ before: Int, _ limit: Int, _ done: @escaping (JSON, [FeedbackItem]) -> Void) {
        let now = turn
        var fields: JSON = ["channel_id":id,"before":before,"limit":limit]
        if onlyOpen { fields["open"] = true }
        core.call("channel_items",fields,showResultMessage:false,failure:{ _ in
            guard now == turn else { return }
            (asking,refreshing,again,loading,failed) = (false,false,false,false,true)
        }) { result in
            guard now == turn else { return }
            failed = false
            loading = result.flag("loading")
            done(result,result.rows("items").compactMap(FeedbackItem.init))
        }
    }

    private func load(before: Int) {
        guard !asking else { return }
        asking = true
        ask(before,50) { result,page in
            asking = false
            items = page.filter { $0.n != nil } + items.filter { ($0.n ?? .max) >= before }
            more = result.flag("more")
            earlier = page.isEmpty && more
        }
    }

    /// All that is shown, again: an older item can have been marked or deleted meanwhile.
    private func refresh() {
        guard !refreshing else { again = true; return }
        refreshing = true
        refresh(before:0,to:items.first { $0.n != nil }?.n ?? .max,newer:[])
    }

    private func refresh(before: Int, to oldest: Int, newer: [FeedbackItem]) {
        ask(before,before > 0 ? 100 : 50) { result,page in
            let known = page + newer
            let first = page.first { $0.n != nil }?.n
            if result.flag("more"), let first, first > oldest {
                refresh(before:first,to:oldest,newer:known)
                return
            }
            // What was fetched from before that in the meantime stays.
            let edge = page.isEmpty && result.flag("more") ? before : min(oldest,first ?? oldest)
            let older = items.filter { ($0.n ?? .max) < edge }
            items = older + known
            if older.isEmpty { more = result.flag("more") }
            refreshing = false
            markRead()
            if again { again = false; refresh() }
        }
    }

    private func markRead() {
        guard phase == .active, !onlyOpen, let last = items.last(where:{ $0.n != nil })?.n, channel?.unread ?? 0 > 0 else { return }
        core.call("channel_read",["channel_id":id,"n":last],showResultMessage:false,failure:{ _ in },done:nil)
    }

    private func delete(_ item: FeedbackItem) {
        core.call(item.unsent ? "channel_discard" : "channel_delete",["channel_id":id,"item":item.id],showResultMessage:false,failure:{ error in
            // It went out meanwhile, or is gone already.
            if error.text("code") == "not_found" { refresh(); return }
            core.notice = "Couldn’t delete it. Check your connection and try again."
        }) { _ in items.removeAll { $0.id == item.id } }
    }
}

/// The message field of the chats: text, one picture and what is being answered.
private struct ChannelField: View {
    let id: String
    let quoted: (String) -> FeedbackItem?
    let answer: (FeedbackSender) -> Void
    let sent: () -> Void
    @EnvironmentObject private var core: Friends
    @FocusState private var focused: Bool
    @State private var picking = false
    @State private var picked: PhotosPickerItem?
    @State private var picture: UIImage?
    @State private var importing = false
    @State private var sending = false

    private var key: String { FeedbackChannel.draft(id) }
    private var draft: Draft { core.local.drafts[key] ?? Draft() }
    private var written: String { draft.body.trimmingCharacters(in:.whitespacesAndNewlines) }

    var body: some View {
        VStack(alignment:.leading,spacing:6) {
            if !draft.quote.isEmpty {
                let item = draft.quoteID.flatMap(quoted)
                FieldBanner(text:QuotedText(sender:item?.post.map { $0.mine ? "You" : $0.author } ?? "",text:draft.quote),cancel:"Cancel reply") {
                    revise(quote:"")
                }
                // As it is now, or as it was when the answer was begun.
                if let sender = item.flatMap({ $0.post == nil ? $0.sender : nil }) ?? draft.feedback {
                    VStack(alignment:.leading,spacing:4) {
                        Words("The person who sent this feedback won’t see your answer.").font(.footnote).foregroundStyle(.secondary)
                        if let name = sender.answer { Button(name) { answer(sender) }.font(.footnote) }
                    }.padding(.horizontal,8)
                }
            }
            if let picture {
                Image(uiImage:picture).resizable().scaledToFill().frame(width:72,height:72)
                    .clipShape(RoundedRectangle(cornerRadius:11)).accessibilityLabel("Photo")
                    .overlay(alignment:.topTrailing) {
                        Button { ChannelPicture.remove(id); self.picture = nil } label: {
                            Image(systemName:"xmark.circle.fill").shown().symbolRenderingMode(.palette).foregroundStyle(.white,.black.opacity(0.6))
                        }.font(.title3).padding(3).accessibilityLabel("Remove photo").disabled(sending)
                    }
                    .padding(.horizontal,8)
            }
            HStack(alignment:.bottom) {
                if importing { ProgressView().padding(6) }
                else {
                    Button { picking = true } label: { Image(systemName:"photo.on.rectangle").shown().font(.title2).padding(6) }
                        .accessibilityLabel(picture == nil ? "Add a photo" : "Choose another photo").disabled(sending)
                }
                ChatMessageField(text:Binding(get:{ draft.body },set:{ revise(body:$0) }),focused:$focused)
                SendButton(action:send).disabled(sending || importing || (written.isEmpty && picture == nil))
            }
        }
        .padding(8).background(.bar)
        .disabled(!core.ready)
        .onAppear { picture = ChannelPicture.image(id) }
        .onChange(of:draft.quoteID) { _,now in if now != nil { focused = true } }
        .photosPicker(isPresented:$picking,selection:$picked,matching:.images,preferredItemEncoding:.current)
        .task(id:picked) {
            guard let picked else { return }
            importing = true
            let file = try? await picked.loadTransferable(type:ImportedMedia.self)
            let made: UIImage? = if let file { await ChannelPicture.keep(file.pending.url,for:id) } else { nil }
            importing = false
            self.picked = nil
            if let made { picture = made } else { core.notice = "This photo couldn’t be opened. Try another one." }
        }
    }

    private func revise(body: String? = nil, quote: String? = nil) {
        let old = draft
        core.edit { $0.update(Draft(body:body ?? old.body,quote:quote ?? old.quote,quoteID:quote == nil ? old.quoteID : nil,
                                      feedback:quote == nil ? old.feedback : nil),in:key) }
    }

    private func send() {
        guard core.ready, !sending else { return }
        let value = draft
        guard written.count <= 8000 else { core.notice = "This message is too long. Shorten it and send it again."; return }
        var fields: JSON = ["channel_id":id,"text":written]
        if picture != nil { fields["image_path"] = ChannelPicture.file(id).path }
        if !value.quote.isEmpty, let quote = value.quoteID { fields["quote_item"] = quote }
        sending = true
        core.call("channel_post",fields,showResultMessage:false,failure:{ error in
            sending = false
            switch error.text("code") {
            case "busy": core.notice = "Many messages are still waiting to be sent. Try again in a few minutes."
            case "too_large": core.notice = "This is too large to send. Choose another photo or shorten the text."
            default: core.notice = "Couldn’t send the message. Try again."
            }
        }) { _ in
            sending = false
            if picture != nil { ChannelPicture.remove(id); picture = nil }
            core.edit { $0.acknowledge(value,in:key) }
            sent()
        }
    }
}

/// Asks for a few words when something is marked as done, and tells who did it.
private struct MarkDialogs: ViewModifier {
    @Binding var marking: FeedbackItem?
    @Binding var asked: FeedbackItem?
    @Binding var words: String
    let mark: (FeedbackItem) -> Void

    private static let longest = 200
    static func short(_ text: String) -> String {
        var short = text
        while short.unicodeScalars.count > longest { short.removeLast() }
        return short
    }

    private static func facts(_ done: FeedbackItem.Done) -> String {
        [done.name,done.time,done.sending ? "Not sent yet" : ""].filter { !$0.isEmpty }.joined(separator:"\n")
    }

    func body(content: Content) -> some View {
        content
            .alert("Mark as done",isPresented:Binding(get:{ marking != nil },set:{ if !$0 { marking = nil } }),presenting:marking) { item in
                TextField("In Android 40",text:$words)
                Button("Mark as done") { mark(item) }
                Button("Cancel",role:.cancel) {}
            } message: { _ in Text("You can add a few words, for example which version it’s in. Everyone in this channel sees them.") }
            .onChange(of:words) { _,now in
                let short = Self.short(now)
                if short != now { words = short }
            }
            .alert("Marked as done",isPresented:Binding(get:{ asked != nil },set:{ if !$0 { asked = nil } }),presenting:asked) { _ in
                Button("OK",role:.cancel) {}
            } message: { item in Text(verbatim:item.done.map(Self.facts) ?? "") }
    }
}

private struct DoneLabel: View {
    let done: FeedbackItem.Done
    let show: () -> Void

    var body: some View {
        Button(action:show) {
            HStack(alignment:.firstTextBaseline,spacing:5) {
                Text("✅").shown().accessibilityHidden(true)
                if done.text.isEmpty { Words("Done") } else { Text(verbatim:done.text).multilineTextAlignment(.leading) }
                if done.sending { Words("Sending…").foregroundStyle(.secondary) }
            }.font(.footnote).contentShape(Rectangle())
        }.buttonStyle(.plain).accessibilityHint("Shows who marked it as done, and when")
    }
}

private struct ChannelItem: View {
    let item: FeedbackItem
    let write: () -> Void
    let showDone: () -> Void
    @State private var picture: UIImage?

    var body: some View {
        VStack(alignment:.leading,spacing:8) {
            if item.image != nil {
                NavigationLink {
                    if let picture {
                        ZoomedPhoto(image:picture) {}.ignoresSafeArea(edges:.bottom).screen("Screenshot")
                            .navigationBarTitleDisplayMode(.inline)
                    }
                } label: {
                    Group {
                        if let picture { Image(uiImage:picture).resizable().scaledToFit() } else { ProgressView() }
                    }.frame(maxWidth:.infinity).frame(height:260)
                }.buttonStyle(.plain).disabled(picture == nil).accessibilityLabel("Screenshot")
            }
            if !item.text.isEmpty { Text(verbatim:item.text).textSelection(.enabled) }
            Text(verbatim:item.about).font(.caption).foregroundStyle(.secondary)
            HStack {
                if let answer = item.sender.answer {
                    Button(answer,action:write).font(.subheadline)
                }
                Spacer()
                Text(verbatim:item.time).shown().font(.caption2).foregroundStyle(.secondary)
            }
            if let done = item.done { DoneLabel(done:done,show:showDone) }
        }
        .padding(12).background(Color(uiColor:.systemBackground),in:RoundedRectangle(cornerRadius:16))
        .task(id:item.image) {
            guard let path = item.image else { return }
            picture = await Task.detached(priority:.userInitiated) { Self.read(path) }.value
        }
    }

    nonisolated private static func read(_ path: String) -> UIImage? {
        guard let source = CGImageSourceCreateWithURL(URL(fileURLWithPath:path) as CFURL,nil),
              let image = CGImageSourceCreateThumbnailAtIndex(source,0,[kCGImageSourceCreateThumbnailFromImageAlways:true,
                  kCGImageSourceCreateThumbnailWithTransform:true,kCGImageSourceThumbnailMaxPixelSize:2400] as CFDictionary)
        else { return nil }
        return UIImage(cgImage:image)
    }
}
