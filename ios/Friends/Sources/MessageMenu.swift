import Photos
import SwiftUI

/// What one can do with a message. Every conversation has the same menu, without what it can’t do.
struct MessageMenu: View {
    let item: JSON
    let features: ChatFeatures
    let canWrite: Bool
    let translating: Bool
    let act: (Action) -> Void

    enum Action { case info, reply, forward, copy, copyTranslation(String), translate, copyLink(String), select, save, react(String), edit, recall, delete }

    private func offers(_ action: String) -> Bool { item.rows("actions").contains { $0.text("action") == action } }

    private static func recallAction(_ item: JSON) -> JSON { item.rows("actions").first { $0.text("action") == "recall_message" } ?? [:] }
    /// What to ask before a message is taken back.
    static func recall(_ item: JSON) -> JSON { recallAction(item).object("confirm") }

    private func button(_ title: StaticString, _ image: String, role: ButtonRole? = nil, _ action: Action) -> some View {
        Button(role:role) { act(action) } label: { Label("\(title)",systemImage:image).shown() }
    }

    var body: some View {
        let kind = item.text("kind")
        if ["message", "transfer"].contains(kind) {
            let message = MessageContent(item)
            if features.react && !item.text("item_id").isEmpty {
                Menu {
                    ForEach(["👍","❤️","😂","😮","😢","🙏"],id:\.self) { emoji in
                        Button(emoji) { act(.react(emoji)) }
                    }
                } label: { Label("React",systemImage:"face.smiling").shown() }
            }
            if canWrite && features.quote && !message.title.isEmpty { button("Reply","arrowshape.turn.up.left",.reply) }
            if ForwardBatch([item]) != nil { button("Forward","arrowshape.turn.up.right",.forward) }
            if !message.body.isEmpty || message.picture != nil { button("Copy","doc.on.doc",.copy) }
            if let words = Translation.words(item) { button("Copy translation","character.bubble",.copyTranslation(words)) }
            if translating && Translation.onRequest(item) { button("Translate","character.bubble",.translate) }
            if SharedCard(item)?.url != nil { button("Copy link","link",.copyLink(item.object("card").text("url"))) }
            if let path = message.path, PrivateMedia.directory(of:path) != nil {
                if ["photo","video"].contains(message.media) { button("Save to Photos","square.and.arrow.down",.save) }
                ShareLink(item:URL(fileURLWithPath:path)) { Label("Share",systemImage:"square.and.arrow.up").shown() }
            }
            if offers("edit_message") { button("Edit","pencil",.edit) }
            button("Select","checkmark.circle",.select)
            if features.info { button("Info","info.circle",.info) }
            if features.deleteMessage { button("Delete","trash",role:.destructive,.delete) }
            if offers("recall_message") {
                Button(role:.destructive) { act(.recall) } label: {
                    Label(Self.recallAction(item).text("label").nonempty ?? "Delete for everyone",systemImage:"trash").shown()
                }
            }
        }
    }
}

enum MessageClipboard {
    static func copy(_ items: [JSON]) {
        let messages = items.map(MessageContent.init)
        if messages.count == 1, messages[0].body.isEmpty, let path = messages[0].picture,
           let image = UIImage(contentsOfFile:path) {
            UIPasteboard.general.image = image
            return
        }
        UIPasteboard.general.string = messages.map(\.title).filter { !$0.isEmpty }.joined(separator:"\n")
    }

    static func copy(_ text: String) { UIPasteboard.general.string = text }

    static func save(_ path: String, done: @escaping (Bool) -> Void) {
        guard PrivateMedia.shows(path) else { done(false); return }
        let file = URL(fileURLWithPath:path)
        let video = PrivateMedia.videos.contains(file.pathExtension.lowercased())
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

    /// Everyone is needed to find a person by name.
    func load(_ id: String, core: Friends, all: Bool = false) {
        guard !loading, !loaded || more || failed else { return }
        loading = true
        failed = false
        core.call("conversation_members",["conversation_id":id,"offset":people.count],showResultMessage:false,failure:{ [weak self] _ in
            self?.loading = false
            self?.failed = true
        }) { [weak self] reply in
            guard let self else { return }
            var seen = Set(people.map { $0.text("id") })
            let page = reply.rows("members").filter { seen.insert($0.text("id")).inserted }
            people += page
            more = reply.flag("more") && !page.isEmpty
            loading = false
            loaded = true
            if all && more { load(id,core:core,all:true) }
        }
    }
}

struct ChatMembersSheet: View {
    let id: String
    @ObservedObject var members: ChatMembers
    let message: (String) -> Void
    @EnvironmentObject private var core: Friends
    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var phase
    @State private var query = ""
    private var listed: Bool { ChatFeatures(core.chat,id:id).members }

    var body: some View {
        NavigationStack {
            List {
                let people = members.people.filter { PickMatch.matches(query,$0.flag("self") ? "You" : $0.text("name")) }
                let total = core.chat["member_count"] as? Int ?? 0
                if listed {
                    Section(core.chat.object("header").text("title")) {
                        if total > 0 { Text(verbatim:"\(total.formatted()) members") }
                    }
                } else { GroupFace(id:id,total:total) }
                TranslateChat(id:id)
                if !listed { MuteChat(id:id) }
                if listed { Section("Members") {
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
                                Text(verbatim:person.flag("self") ? "You" : person.text("name"))
                            }
                        }
                    }
                    if members.loading { ProgressView().frame(maxWidth:.infinity) }
                    else if members.failed { Button(words:"Try again") { members.load(id,core:core) } }
                    else if members.more { Button(words:"Load more people") { members.load(id,core:core) } }
                } }
            }
            .onAppear { if listed && !members.loaded { members.load(id,core:core) } }
            .onChange(of:query) { _,_ in members.load(id,core:core,all:true) }
            .screen(listed ? "Group members" : "Group info",title:listed ? ScreenCover.own("Members") : "")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { Button(words:"Done") { dismiss() } }
        }
        .overlay { if phase != .active { Color(uiColor:.systemBackground).ignoresSafeArea() } }
        .onChange(of:core.ready) { _, ready in if !ready { dismiss() } }
    }
}

private struct GroupFace: View {
    let id: String
    let total: Int
    @EnvironmentObject private var core: Friends

    var body: some View {
        let header = core.chat.object("header")
        let avatar = [header.object("avatar"),
                      core.list.rows("rows").first { $0.text("conversation_id") == id }?.object("avatar") ?? [:]].first { !$0.isEmpty }
        Section {
            VStack(spacing:10) {
                PersonPicture(avatar:avatar ?? [:])
                Text(verbatim:header.text("title")).font(.title2.bold()).multilineTextAlignment(.center)
                if total > 0 { Text(verbatim:"\(total.formatted()) members").foregroundStyle(.secondary) }
            }.frame(maxWidth:.infinity).padding(.vertical,8)
        }
    }
}

private struct MuteChat: View {
    let id: String
    @EnvironmentObject private var core: Friends
    @State private var wanted: Bool?
    @State private var failed = false

    var body: some View {
        let muted = core.chat.flag("muted")
        Section {
            Toggle(words:"Mute notifications",isOn:Binding(get:{ wanted ?? muted },set:change)).disabled(wanted != nil)
                .onChange(of:muted) { _,_ in wanted = nil }
        } footer: {
            if failed { Words("Couldn’t change this. Try again.").foregroundStyle(.red) }
        }
    }

    private func change(_ value: Bool) {
        wanted = value
        failed = false
        core.call("set_muted",["conversation_id":id,"muted":value],showResultMessage:false,failure:{ _ in
            wanted = nil
            failed = true
        }) { _ in if core.chat.flag("muted") == value { wanted = nil } }
    }
}

/// People to choose from while a name is being typed after @.
struct MentionStrip: View {
    let people: [JSON]
    let choose: (JSON) -> Void
    var body: some View {
        ScrollView(.horizontal) {
            HStack(spacing:8) {
                ForEach(people.indices,id:\.self) { index in
                    let person = people[index]
                    Button { choose(person) } label: {
                        HStack(spacing:6) {
                            Avatar(row:["avatar":person.object("avatar")],size:24)
                            Text(verbatim:person.text("name")).font(.subheadline).foregroundStyle(.primary).lineLimit(1)
                                .frame(maxWidth:200).fixedSize(horizontal:false,vertical:true)
                        }.padding(.horizontal,8).padding(.vertical,5).background(.background,in:Capsule())
                    }.buttonStyle(.plain)
                }
            }.padding(.horizontal,8)
        }.scrollIndicators(.hidden)
    }

    /// Names that begin with what was typed come first.
    static func matching(_ people: [JSON], _ term: String) -> [JSON] {
        let found = people.filter {
            !$0.flag("self") && (term.isEmpty || $0.text("name").localizedCaseInsensitiveContains(term))
        }
        func begins(_ person: JSON) -> Bool {
            person.text("name").split(separator:" ").contains { $0.lowercased().hasPrefix(term.lowercased()) }
        }
        return Array((found.filter(begins) + found.filter { !begins($0) }).prefix(30))
    }

    /// What was typed after the last @, or nil when no name is being typed.
    static func term(_ text: String) -> String? {
        guard let at = text.lastIndex(of:"@") else { return nil }
        if at > text.startIndex, !text[text.index(before:at)].isWhitespace { return nil }
        let name = text[text.index(after:at)...]
        return name.count <= 24 && !name.contains(where:\.isWhitespace) ? String(name) : nil
    }
}
