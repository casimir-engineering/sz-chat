import SwiftUI
import UIKit

/// A channel this person can read. Kept apart from chats: nothing here reaches the Assistant, folders or search.
struct FeedbackChannel: Identifiable, Hashable {
    let id: String
    let name: String
    let unread: Int
    let preview: String
    let timestamp: Int

    init?(_ row: JSON) {
        guard !row.text("id").isEmpty, !row.text("name").isEmpty else { return nil }
        id = row.text("id")
        name = row.text("name")
        unread = (row["unread"] as? NSNumber)?.intValue ?? 0
        let latest = row.object("latest")
        preview = latest.isEmpty ? "" : latest.text("text").isEmpty ? "Screenshot" : latest.text("text")
        timestamp = (latest["timestamp_ms"] as? NSNumber)?.intValue ?? 0
    }
}

struct FeedbackItem: Identifiable, Equatable {
    let id: String
    let n: Int
    let text: String
    let about: String
    let received: Int
    let image: String?
    let friendsID: String
    let person: String
    /// The chat with them, if they're a friend.
    let chat: String

    init?(_ row: JSON) {
        guard !row.text("id").isEmpty, let n = (row["n"] as? NSNumber)?.intValue else { return nil }
        id = row.text("id")
        self.n = n
        text = row.text("text")
        let app = row.object("app")
        let version = app.text("version") + (app.text("build").isEmpty ? "" : " (\(app.text("build")))")
        about = [row.text("screen"),version,row.text("device"),row.text("system")].filter { !$0.isEmpty }.joined(separator:" · ")
        received = (row["received_at_ms"] as? NSNumber)?.intValue ?? 0
        image = row.text("image_path").isEmpty ? nil : row.text("image_path")
        friendsID = row.object("reply_to").text("friends_id")
        person = row.object("reply_to").text("name")
        chat = row.object("reply_to").text("conversation_id")
    }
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

    private var channel: FeedbackChannel? { core.channels.first { $0.id == id } }

    var body: some View {
        ScrollView {
            LazyVStack(alignment:.leading,spacing:12) {
                if more, let first = items.first {
                    ProgressView().frame(maxWidth:.infinity).padding(8).id(first.n).onAppear { load(before:first.n) }
                }
                ForEach(items) { item in
                    ChannelItem(item:item) { if item.chat.isEmpty { writing = item.friendsID } else { chat = item.chat } }
                        .contextMenu {
                            Button(role:.destructive) { deleting = item } label: { Label("Delete",systemImage:"trash").shown() }
                        }
                }
            }.padding(12)
        }
        .defaultScrollAnchor(.bottom)
        .background(Wallpaper(chat:true).ignoresSafeArea())
        .overlay {
            if items.isEmpty {
                if failed {
                    ContentUnavailableView {
                        Label("Couldn’t load feedback",systemImage:"exclamationmark.bubble").shown()
                    } actions: { Button(words:"Try again") { load() } }
                } else if loading || more { ProgressView() }
                else { ContentUnavailableView("No feedback yet",systemImage:"exclamationmark.bubble").shown() }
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
        .alert("Delete this feedback?",isPresented:Binding(get:{ deleting != nil },set:{ if !$0 { deleting = nil } }),
               presenting:deleting) { item in
            Button("Delete",role:.destructive) { delete(item) }
            Button("Cancel",role:.cancel) {}
        } message: { _ in Text("It’s deleted for everyone who reads this channel.") }
        .alert("Remove \(channel?.name ?? "") from your chats?",isPresented:$leaving) {
            Button("Remove",role:.destructive) { core.call("channel_remove",["channel_id":id]) { _ in dismiss() } }
            Button("Cancel",role:.cancel) {}
        } message: { Text("To read it again, scan its QR code.") }
        .onChange(of:core.feedbackRevision,initial:true) { _,_ in
            load()
            if earlier, let first = items.first { load(before:first.n) }
        }
        .onChange(of:phase) { _,_ in markRead() }
        .onChange(of:core.ready) { _,ready in if !ready { items = [] } }
    }

    private func load(before: Int = 0) {
        if before > 0 { guard !asking else { return }; asking = true }
        core.call("channel_items",["channel_id":id,"before":before,"limit":50],showResultMessage:false,failure:{ _ in
            asking = false
            loading = false
            failed = true
        }) { result in
            let page = result.rows("items").compactMap(FeedbackItem.init)
            asking = false
            failed = false
            loading = result.flag("loading")
            if before > 0 {
                items = page + items.filter { item in item.n >= before }
                more = result.flag("more")
                earlier = page.isEmpty && more
            } else {
                // Older ones stay as loaded; from the first of this page on, it is what there is.
                let older = page.first.map { first in items.filter { $0.n < first.n } } ?? []
                items = older + page
                if older.isEmpty { more = result.flag("more") }
                markRead()
            }
        }
    }

    private func markRead() {
        guard phase == .active, let last = items.last, channel?.unread ?? 0 > 0 else { return }
        core.call("channel_read",["channel_id":id,"n":last.n],showResultMessage:false,failure:{ _ in },done:nil)
    }

    private func delete(_ item: FeedbackItem) {
        core.call("channel_delete",["channel_id":id,"item":item.id],showResultMessage:false,failure:{ _ in
            core.notice = "Couldn’t delete it. Check your connection and try again."
        }) { _ in items.removeAll { $0.id == item.id } }
    }
}

private struct ChannelItem: View {
    let item: FeedbackItem
    let write: () -> Void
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
                if !item.friendsID.isEmpty {
                    let name = item.person.isEmpty ? item.friendsID : item.person
                    Button(item.chat.isEmpty ? "Add \(name) to answer" : "Message \(name)",action:write).font(.subheadline)
                }
                Spacer()
                Text(verbatim:ChatTime.day(item.received) + " " + ChatTime.clock(item.received)).shown().font(.caption2).foregroundStyle(.secondary)
            }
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
