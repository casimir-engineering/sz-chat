import SwiftUI

/// The picture of a row in the list. A tap on it opens what is known of the chat, the rest of the row opens the chat.
struct RowPicture<Picture: View>: View {
    /// Nil where there is no page, and while chats are being selected.
    let open: (() -> Void)?
    @ViewBuilder let picture: Picture

    var body: some View {
        if let open {
            Button(action:open) { picture.contentShape(Circle()) }.buttonStyle(.borderless).accessibilityHidden(true)
        } else { picture }
    }
}

extension View {
    /// For VoiceOver a row is one element, so its page is an action of the row.
    @ViewBuilder func rowPage(_ name: LocalizedStringKey, _ open: (() -> Void)?) -> some View {
        if let open { accessibilityAction(named:name,open) } else { self }
    }
}

/// Keeps a chat open for as long as its screen exists, also below other pages.
final class OpenChat: ObservableObject {
    let id: String
    let screen = UUID()
    let path = Friends.shared.path
    init(_ id: String) { self.id = id }
    deinit {
        let (id,screen) = (id,screen)
        DispatchQueue.main.async { Friends.shared.close(id,by:screen) }
    }
}

/// The page behind the picture or the title of a chat, a folder or a channel. It opens and closes as a chat does.
struct InfoPage: View {
    let place: ChatDestination
    /// The chat is open below this page.
    private let over: Bool
    private let removed: () -> Void
    private let message: () -> Void
    @EnvironmentObject private var core: Friends
    @Environment(\.dismiss) private var dismiss
    @StateObject private var open: OpenChat
    @StateObject private var members: ChatMembers
    init(_ place: ChatDestination, over: Bool = false, members: ChatMembers? = nil, removed: @escaping () -> Void = {},
         message: @escaping () -> Void) {
        self.place = place
        self.over = over
        self.removed = removed
        self.message = message
        _open = StateObject(wrappedValue:OpenChat(place.conversation))
        _members = StateObject(wrappedValue:members ?? ChatMembers())
    }

    static func has(_ row: JSON) -> Bool {
        let id = row.text("conversation_id")
        return id != "you" && !id.hasPrefix("request:") && row.text("request_direction") != "incoming"
    }

    private var row: JSON {
        (core.groupRows + core.list.rows("rows")).first { $0.text("conversation_id") == place.conversation } ?? [:]
    }

    /// To this chat, or to the one with a member whose profile is open.
    private func write(_ chat: String) {
        if chat == place.conversation { message() } else { core.alertDestination.send(chat) }
    }

    var body: some View {
        let id = place.conversation
        Group {
            if let channel = place.channel { ChannelInfo(id:channel,message:message) }
            else if let folder = place.folder { FolderSettings(id:folder,done:removed) }
            else if GroupChat.rawID(id) != nil { GroupInfo(id:id,row:row,message:write) }
            else if LinkedChat.isRef(id) {
                if row.flag("group") || core.visibleChat(id).flag("group") { ChatMembersPage(id:id,row:row,members:members,message:write) }
                else {
                    PersonProfile(person:PersonRef(conversation:id,name:core.visibleChat(id).object("header").text("title").nonempty ?? row.text("title"),
                                                   avatar:row.object("avatar")),message:write,ownChat:true)
                }
            } else { ConversationDetails(id:id,message:message,onRemoved:removed) }
        }
        .onAppear { if !over && !id.isEmpty { core.open(id,by:open.screen,since:open.path,reading:false) } }
        .onChange(of:core.folderAccount) { _,_ in dismiss() }
    }
}

private struct ChannelInfo: View {
    let id: String
    let message: () -> Void
    @EnvironmentObject private var core: Friends
    @Environment(\.dismiss) private var dismiss
    @State private var last: FeedbackChannel?
    @State private var leaving = false

    var body: some View {
        let now = core.channels.first { $0.id == id }
        let channel = now ?? last
        List {
            Section {
                VStack(spacing:10) {
                    ChannelIcon(size:132)
                    Text(verbatim:channel?.name ?? "").font(.title2.bold()).multilineTextAlignment(.center)
                    Button(action:message) {
                        if channel?.canPost == true { Label("Message",systemImage:"bubble.left").shown() }
                        else { Label("Read",systemImage:"bubble.left").shown() }
                    }.buttonStyle(.borderless)
                }.frame(maxWidth:.infinity).padding(.vertical,8)
            }
            Section { Button(words:"Remove from chats",role:.destructive) { leaving = true } }
        }
        .screen("Channel info").navigationBarTitleDisplayMode(.inline)
        .modifier(LeaveChannel(id:id,name:channel?.name ?? "",asking:$leaving))
        .onChange(of:now,initial:true) { before,now in
            if let now { last = now } else if before != nil { dismiss() }
        }
    }
}

/// Asked in the channel’s own menu and on its page.
struct LeaveChannel: ViewModifier {
    let id: String
    let name: String
    @Binding var asking: Bool
    var done: () -> Void = {}
    @EnvironmentObject private var core: Friends

    func body(content: Content) -> some View {
        content.alert("Remove \(name) from your chats?",isPresented:$asking) {
            Button("Remove",role:.destructive) {
                core.call("channel_remove",["channel_id":id]) { _ in
                    core.edit { $0.forget(FeedbackChannel.draft(id)) }
                    ChannelPicture.remove(id)
                    done()
                }
            }
            Button("Cancel",role:.cancel) {}
        } message: { Text("To read it again, scan its QR code.") }
    }
}
