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

    /// A request is no chat yet. It is answered or withdrawn instead.
    static func deletes(_ row: JSON) -> Bool {
        !row.text("conversation_id").hasPrefix("request:") && row.text("request_direction").isEmpty && row.object("waiting").text("kind") != "request"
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
            if let folder = place.folder { FolderSettings(id:folder,done:removed) }
            else if ChannelChat.isRef(id) { ChannelInfo(id:id,row:row,message:message,done:removed) }
            else if GroupChat.rawID(id) != nil { GroupInfo(id:id,row:row,message:write) }
            else if !place.member.isEmpty {
                PersonProfile(person:PersonRef(conversation:id,member:place.member,name:place.name),message:write)
            } else if LinkedChat.isRef(id) {
                if row.flag("group") || core.visibleChat(id).flag("group") { ChatMembersPage(id:id,row:row,members:members,message:write) }
                else {
                    PersonProfile(person:PersonRef(conversation:id,name:core.visibleChat(id).object("header").text("title").nonempty ?? row.text("title"),
                                                   avatar:row.object("avatar")),message:write,ownChat:true)
                }
            } else { ConversationDetails(id:id,message:message,onRemoved:removed) }
        }
        .onAppear { if !over && !id.isEmpty && place.member.isEmpty { core.open(id,by:open.screen,since:open.path,reading:false) } }
        .onChange(of:core.folderAccount) { _,_ in dismiss() }
    }
}

private struct ChannelInfo: View {
    let id: String
    let row: JSON
    let message: () -> Void
    /// The channel is no longer among the chats.
    let done: () -> Void
    @EnvironmentObject private var core: Friends
    @Environment(\.dismiss) private var dismiss
    @State private var name = ""
    @State private var leaving = false

    var body: some View {
        let chat = core.visibleChat(id)
        let title = chat.object("header").text("title").nonempty ?? row.text("title")
        List {
            Section {
                VStack(spacing:10) {
                    ChannelIcon(size:132)
                    Text(name:title.nonempty ?? name).font(.title2.bold()).multilineTextAlignment(.center)
                    Button(action:message) { Label("Message",systemImage:"bubble.left").shown() }.buttonStyle(.borderless)
                }.frame(maxWidth:.infinity).padding(.vertical,8)
            }
            TranslateChat(id:id)
            MuteChat(id:id,before:row)
            Section { Button(words:"Remove from chats",role:.destructive) { leaving = true } }
        }
        .screen("Channel info").navigationBarTitleDisplayMode(.inline)
        .modifier(LeaveChannel(id:id,name:title.nonempty ?? name,asking:$leaving))
        .onChange(of:title,initial:true) { _,title in if !title.isEmpty { name = title } }
        // Also when it was removed on another device.
        .onChange(of:core.shows(id)) { _,shown in
            guard !shown && core.appsReady else { return }
            done()
            dismiss()
        }
    }
}

/// Asked in the list and on the channel’s page.
struct LeaveChannel: ViewModifier {
    let id: String
    let name: String
    @Binding var asking: Bool
    @EnvironmentObject private var core: Friends

    func body(content: Content) -> some View {
        content.alert("Remove \(name) from your chats?",isPresented:$asking) {
            Button("Remove",role:.destructive) {
                core.call("channel_remove",["channel_id":ChannelChat.raw(id)]) { _ in
                    core.edit { $0.forget(id) }
                    PastedPicture.forget(id,account:core.folderAccount)
                }
            }
            Button("Cancel",role:.cancel) {}
        } message: { Text("To read it again, scan its QR code.") }
    }
}
