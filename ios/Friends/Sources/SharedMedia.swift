import SwiftUI
import UniformTypeIdentifiers

// The photos, files, links and voice messages of one chat, on a page of their own.
// Looking at them marks nothing as read.

enum SharedKind: String, CaseIterable, Identifiable {
    case media, files, links, voice
    var id: String { rawValue }
    var label: String { ["Media","Files","Links","Voice"][Self.allCases.firstIndex(of:self)!] }
    var none: String { ["No photos or videos","No files","No links","No voice messages"][Self.allCases.firstIndex(of:self)!] + " in this chat" }

    /// What can be in a chat at all: with an older library a group of friends has nothing but text.
    static func all(_ chat: String) -> [SharedKind] {
        GroupChat.rawID(chat) != nil && !Friends.shared.offered.contains("groups.files") ? [.links] : allCases
    }
}

/// One entry for each file, or for each address in a message.
struct SharedItem: Identifiable {
    let item: JSON
    let day: String
    var link: URL?
    /// What a tap on the link opens. One that can be mistaken for another asks first.
    var tap: URL?
    var key: String { item.text("item_id") }
    var id: String { key + "|" + (link?.absoluteString ?? "") }
    /// Asks for a file that isn’t here.
    var get: String? { item.rows("actions").map { $0.text("action") }.first { ["accept_offer","fetch_from_friend"].contains($0) } }

    @MainActor static func entries(_ kind: SharedKind, _ items: [JSON]) -> [SharedItem] {
        items.flatMap { item -> [SharedItem] in
            let day = ChatTime.day((item["timestamp_ms"] as? NSNumber)?.intValue ?? 0)
            guard kind == .links else { return [SharedItem(item:item,day:day)] }
            let card = SharedCard(item)
            // What the sender hid stays hidden here too, until it was shown in the chat.
            let shown = ShownWords.shared.items.contains(item.text("item_id"))
            var links = MessageWords.read(card?.caption ?? MessageContent(item).body).parts.flatMap { part in
                part.links.filter { link in shown || !part.hidden.contains { $0.start < link.end && link.start < $0.end } }
            }
            if let url = card?.url { links.append(MessageLink(start:0,end:0,address:url.absoluteString)) }
            var seen = Set<URL>()
            return links.compactMap { found in
                guard let url = MessageLink.url(found.address), ["http","https"].contains(url.scheme?.lowercased() ?? ""), seen.insert(url).inserted else { return nil }
                return SharedItem(item:item,day:day,link:url,tap:found.tap)
            }
        }
    }
}

/// What a chat holds of one kind, newest first. The library answers a page at a time, and once: it is asked again when something changes.
@MainActor final class SharedList: ObservableObject {
    @Published private(set) var entries = [SharedItem]()
    @Published private(set) var more = true
    @Published private(set) var failed = false
    private let chat: String
    let kind: SharedKind
    private var items: [JSON]?
    private var next: String?
    private var asking = false
    /// Something changed while a page was on its way.
    private var stale = false

    init(_ chat: String, _ kind: SharedKind) { self.chat = chat; self.kind = kind }

    var moving: Bool { items?.contains { !$0.object("progress").isEmpty } == true }

    private func page(_ before: String?, _ most: Int) async -> (items: [JSON], next: String?)? {
        var fields: JSON = ["conversation_id":chat,"kind":kind.rawValue,"limit":most]
        if let before { fields["before"] = before }
        let answer: JSON? = await withCheckedContinuation { done in
            Friends.shared.call("conversation_media",fields,showResultMessage:false,failure:{ _ in done.resume(returning:nil) }) { done.resume(returning:$0) }
        }
        return answer.map { (messages($0.rows("items")),$0.flag("more") ? $0.text("cursor").nonempty : nil) }
    }

    /// A group's messages have a form of their own.
    private func messages(_ found: [JSON]) -> [JSON] {
        guard let group = GroupChat.rawID(chat) else { return found }
        let times = Dictionary(found.map { ($0.text("history_id"),$0["timestamp_ms"] ?? 0) }) { a,_ in a }
        return (GroupChat.snapshot(["group_id":group,"state":"active","messages":found])?.rows("items") ?? [])
            .filter { $0.text("kind") != "event" }
            .map { $0.merging(["timestamp_ms":times[$0.text("history_id")] ?? 0]) { _,time in time } }
    }

    private func show(_ found: [JSON], _ cursor: String?) {
        var seen = Set<String>()
        items = found.filter { seen.insert($0.text("item_id")).inserted }
        next = cursor
        more = cursor != nil
        entries = SharedItem.entries(kind,items ?? [])
    }

    func further() async {
        guard !asking, more else { return }
        asking = true
        failed = false
        let before = entries.count
        // A page of messages can hold nothing that is shown here.
        while more && (items == nil || entries.count == before) {
            guard let page = await page(next,60) else { failed = true; break }
            show((items ?? []) + page.items,page.next)
        }
        asking = false
        if stale { await refresh() }
    }

    /// What is there already as it is now: something is being downloaded, was deleted, or came in.
    func refresh() async {
        guard let before = items?.count else { return }
        guard !asking else { stale = true; return }
        asking = true
        stale = false
        var fresh = [JSON](), cursor: String?, whole = true
        repeat {
            guard let page = await page(cursor,min(max(before - fresh.count,20),100)) else { whole = false; break }
            fresh += page.items
            cursor = page.next
        } while cursor != nil && fresh.count < before
        if whole { show(fresh,cursor) }
        asking = false
    }
}

/// The way to them from the page of a person, a group or a chat.
struct SharedMediaRow: View {
    let chat: String
    let title: String
    @EnvironmentObject private var core: Friends

    var body: some View {
        if core.offered.contains("conversation.media") && !ChannelChat.isRef(chat) {
            let links = SharedKind.all(chat) == [.links]
            Section {
                NavigationLink { SharedMediaPage(chat:chat,title:title).modifier(OpensMessageLinks()) } label: {
                    Label(links ? "Links" : "Media, files and links",systemImage:links ? "link" : "photo.on.rectangle").shown()
                }
            }
        }
    }
}

struct SharedMediaPage: View {
    let chat: String
    let title: String
    @EnvironmentObject private var core: Friends
    @Environment(\.openURL) private var openURL
    @State private var kind: SharedKind
    @State private var lists: [SharedKind:SharedList]
    @State private var opened: SharedItem?

    init(chat: String, title: String) {
        self.chat = chat
        self.title = title
        let kinds = SharedKind.all(chat)
        _kind = State(initialValue:kinds[0])
        _lists = State(initialValue:Dictionary(uniqueKeysWithValues:kinds.map { ($0,SharedList(chat,$0)) }))
    }

    var body: some View {
        VStack(spacing:0) {
            if lists.count > 1 {
                Picker(selection:$kind) {
                    ForEach(SharedKind.allCases) { Text(verbatim:$0.label).shown().tag($0) }
                } label: { EmptyView() }.pickerStyle(.segmented).padding(.horizontal,16).padding(.vertical,8)
            }
            if let list = lists[kind] {
                SharedPage(list:list,title:title,open:open,show:show,get:get).id(kind)
            }
        }
        .screen("Media, files and links",title:title).navigationBarTitleDisplayMode(.inline)
        .onReceive(core.$list.dropFirst().debounce(for:.milliseconds(700),scheduler:DispatchQueue.main)) { _ in refresh() }
        .task(id:kind) {
            while !Task.isCancelled {
                do { try await Task.sleep(for:.milliseconds(1200)) } catch { return }
                if lists[kind]?.moving == true { await lists[kind]?.refresh() }
            }
        }
        .opensFile(Binding(get:{ opened != nil },set:{ if !$0 { opened = nil } }),path:opened.flatMap { MessageContent($0.item).path },
                   name:opened.map { MessageContent($0.item).name } ?? "",gallery:(lists[kind]?.entries ?? []).reversed().map(\.item))
        .onDisappear { VoicePlayer.shared.stop() }
    }

    private func refresh() {
        guard core.ready, let list = lists[kind] else { return }
        Task { await list.refresh() }
    }

    private func show(_ entry: SharedItem) { core.showInChat.send(ChatDestination(conversation:chat,message:entry.key)) }

    private func get(_ entry: SharedItem) {
        guard let call = entry.get else { return }
        core.call(call,["transfer_id":entry.item.text("transfer_id")],showResultMessage:false,failure:{ _ in
            core.notice = "Couldn’t download this. Try again."
        }) { _ in refresh() }
    }

    private func open(_ entry: SharedItem) {
        if let link = entry.tap ?? entry.link { openURL(link); return }
        let message = MessageContent(entry.item)
        if message.path != nil { opened = entry } else if entry.get != nil { get(entry) } else { show(entry) }
    }
}

private struct SharedPage: View {
    @ObservedObject var list: SharedList
    let title: String
    let open: (SharedItem) -> Void
    let show: (SharedItem) -> Void
    let get: (SharedItem) -> Void
    @EnvironmentObject private var core: Friends

    private struct Day: Identifiable { let id: String; var entries: [SharedItem] }
    private var days: [Day] {
        list.entries.reduce(into:[]) { all,entry in
            if all.last?.id == entry.day { all[all.count - 1].entries.append(entry) } else { all.append(Day(id:entry.day,entries:[entry])) }
        }
    }

    var body: some View {
        Group {
            if list.entries.isEmpty && !list.more && !list.failed {
                ContentUnavailableView(list.kind.none,systemImage:["photo","doc","link","waveform"][SharedKind.allCases.firstIndex(of:list.kind)!]).shown()
            } else if list.kind == .media {
                ScrollView {
                    LazyVGrid(columns:[GridItem(.adaptive(minimum:108),spacing:2)],spacing:2,pinnedViews:.sectionHeaders) {
                        ForEach(days) { day in
                            Section {
                                ForEach(day.entries) { entry in
                                    Button { open(entry) } label: { SharedPicture(item:entry.item,waits:entry.get != nil) }
                                        .buttonStyle(.plain).contextMenu { menu(entry) }
                                }
                            } header: { heading(day.id).padding(.horizontal,12).padding(.vertical,8).background(.bar) }
                        }
                    }
                    end
                }
            } else {
                List {
                    ForEach(days) { day in
                        Section { ForEach(day.entries) { entry in row(entry).contextMenu { menu(entry) } } } header: { heading(day.id) }
                    }
                    end.listRowSeparator(.hidden)
                }.listStyle(.plain)
            }
        }
        .frame(maxWidth:.infinity,maxHeight:.infinity)
    }

    private func heading(_ day: String) -> some View {
        Text(verbatim:day).shown().font(.subheadline.weight(.semibold)).foregroundStyle(.secondary)
            .frame(maxWidth:.infinity,alignment:.leading).accessibilityAddTraits(.isHeader)
    }

    /// Below the last one. The next ones come as soon as it is in sight.
    @ViewBuilder private var end: some View {
        if list.failed {
            VStack(spacing:6) {
                Words("Couldn’t load them.").foregroundStyle(.secondary)
                Button(words:"Try again") { Task { await list.further() } }
            }.frame(maxWidth:.infinity).padding(20)
        } else if list.more {
            ProgressView().frame(maxWidth:.infinity).padding(20).id(list.entries.count)
                .task(id:core.ready ? list.entries.count : -1) { if core.ready { await list.further() } }
        }
    }

    private func line(_ item: JSON) -> String {
        let from = item.text("direction") == "out" ? "You" : MessageContent(item).sender.nonempty ?? title
        return [from,ChatTime.clock((item["timestamp_ms"] as? NSNumber)?.intValue ?? 0)].filter { !$0.isEmpty }.joined(separator:" · ")
    }

    @ViewBuilder private func menu(_ entry: SharedItem) -> some View {
        Button { show(entry) } label: { Label("Show in chat",systemImage:"bubble.left").shown() }
        if let link = entry.link {
            Button { MessageClipboard.copy(link.absoluteString) } label: { Label("Copy link",systemImage:"link").shown() }
        } else {
            let message = MessageContent(entry.item)
            if let path = message.path, PrivateMedia.directory(of:path) != nil {
                if ["photo","video"].contains(message.media) {
                    Button {
                        MessageClipboard.save(path) { saved in
                            core.notice = saved ? "Saved to Photos" : "Couldn’t save. Allow SZ Chat to add photos in iPhone Settings → Privacy & Security → Photos."
                        }
                    } label: { Label("Save to Photos",systemImage:"square.and.arrow.down").shown() }
                }
                Button { MessageShare.open(path) } label: { Label("Share",systemImage:"square.and.arrow.up").shown() }
            }
        }
    }

    @ViewBuilder private func row(_ entry: SharedItem) -> some View {
        let item = entry.item
        if let link = entry.link { Button { open(entry) } label: { SharedLink(address:link,item:item,line:line(item)) }.buttonStyle(.plain) }
        else if list.kind == .voice {
            VStack(alignment:.leading,spacing:6) {
                Text(verbatim:line(item)).font(.footnote).foregroundStyle(.secondary)
                VoiceBubble(id:item.text("item_id"),path:MessageContent(item).path,seconds:Double(item["duration_ms"] as? Int ?? 0) / 1000,outgoing:false,
                            fetch:entry.get == nil ? nil : { get(entry) })
            }.padding(.vertical,2)
        } else { Button { open(entry) } label: { SharedFile(item:item,line:line(item)) }.buttonStyle(.plain) }
    }
}

/// How much of a file has arrived, nil when nothing is on its way.
private func part(_ item: JSON) -> Double?? {
    let progress = item.object("progress")
    return progress.isEmpty ? nil : .some(progress.flag("determinate") ? progress["fraction"] as? Double : nil)
}

private struct SharedPicture: View {
    let item: JSON
    let waits: Bool
    @State private var image: UIImage?

    var body: some View {
        let message = MessageContent(item)
        let video = message.media == "video"
        let progress = part(item)
        let small = ChatPictures.image(item.object("thumbnail").text("path"))
        let seconds = Double(item["duration_ms"] as? Int ?? 0) / 1000
        Color.secondary.opacity(0.15).aspectRatio(1,contentMode:.fit)
            .overlay {
                if let image = image ?? small { Image(uiImage:image).resizable().scaledToFill() }
                else if progress == nil && !waits && message.path == nil { Image(systemName:message.icon).shown().font(.title2).foregroundStyle(.secondary) }
            }
            .clipped()
            .overlay {
                if let progress {
                    sign {
                        if let part = progress {
                            Circle().trim(from:0,to:min(max(part,0.03),1)).stroke(style:StrokeStyle(lineWidth:2.5,lineCap:.round)).rotationEffect(.degrees(-90)).padding(5)
                        } else { ProgressView().tint(.white) }
                    }
                } else if waits { sign { Image(systemName:"arrow.down").shown().fontWeight(.semibold) } }
                else if video && message.path != nil { sign { Image(systemName:"play.fill").shown() } }
            }
            .overlay(alignment:.bottomTrailing) {
                if video && seconds > 0 {
                    Text(verbatim:voiceTime(seconds)).shown().font(.caption2).foregroundStyle(.white).padding(.horizontal,6).padding(.vertical,2)
                        .background(.black.opacity(0.5),in:Capsule()).padding(4)
                }
            }
            .contentShape(Rectangle())
            .task(id:message.path) {
                guard let path = message.path else { return }
                image = video ? await FilmPicture.load(path) : message.picture == nil ? nil : await BubblePictures.load(path)
            }
            .accessibilityElement(children:.ignore).accessibilityAddTraits(.isButton)
            .accessibilityLabel((video ? "Video" : "Photo") + (waits ? ", not downloaded" : ""))
    }

    private func sign<Content: View>(@ViewBuilder _ content: () -> Content) -> some View {
        content().foregroundStyle(.white).frame(width:38,height:38).background(.black.opacity(0.5),in:Circle())
    }
}

private struct SharedFile: View {
    let item: JSON
    let line: String

    var body: some View {
        let file = item.object("file")
        let name = file.text("name").nonempty ?? "File"
        let here = ["received","delivered"].contains(item.text("state"))
        HStack(spacing:12) {
            RoundedRectangle(cornerRadius:8).fill(.tint.opacity(0.14)).frame(width:46,height:46)
                .overlay {
                    // A small picture of a text is an empty sheet.
                    if UTType(filenameExtension:URL(fileURLWithPath:name).pathExtension)?.conforms(to:.text) != true,
                       let image = ChatPictures.image(item.object("thumbnail").text("path")) { Image(uiImage:image).resizable().scaledToFill() }
                    else {
                        Text(verbatim:String(URL(fileURLWithPath:name).pathExtension.prefix(4)).uppercased().nonempty ?? "FILE")
                            .font(.caption2.bold()).foregroundStyle(.tint).lineLimit(1)
                    }
                }.clipShape(RoundedRectangle(cornerRadius:8))
            VStack(alignment:.leading,spacing:2) {
                Text(verbatim:name).lineLimit(2)
                Text(verbatim:[file.text("size_label"),here ? "" : item.text("status_label"),line].filter { !$0.isEmpty }.joined(separator:" · "))
                    .font(.footnote).foregroundStyle(.secondary).lineLimit(2)
                if case .some(.some(let part)) = part(item) { ProgressView(value:min(max(part,0),1)) }
            }
            Spacer(minLength:0)
        }.contentShape(Rectangle())
    }
}

private struct SharedLink: View {
    let address: URL
    let item: JSON
    let line: String

    var body: some View {
        let host = (address.host ?? "").replacingOccurrences(of:"^www\\.",with:"",options:.regularExpression)
        let card = SharedCard(item).flatMap { $0.url == address ? $0 : nil }
        HStack(spacing:12) {
            RoundedRectangle(cornerRadius:8).fill(.tint.opacity(0.14)).frame(width:46,height:46)
                .overlay { Text(verbatim:host.prefix(1).uppercased()).font(.title3.bold()).foregroundStyle(.tint) }
            VStack(alignment:.leading,spacing:2) {
                Text(verbatim:card?.title ?? host).fontWeight(.medium).lineLimit(2)
                Text(verbatim:address.absoluteString).font(.subheadline).foregroundStyle(.tint).lineLimit(2)
                Text(verbatim:line).font(.footnote).foregroundStyle(.secondary).lineLimit(1)
            }
            Spacer(minLength:0)
        }.contentShape(Rectangle())
    }
}
