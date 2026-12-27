import SwiftUI

enum MainTab: CaseIterable {
    case chats, contacts, settings, profile

    var title: StaticString {
        switch self {
        case .chats: "Chats"
        case .contacts: "Contacts"
        case .settings: "Settings"
        case .profile: "Profile"
        }
    }
    var sign: String {
        switch self {
        case .chats: "bubble.left.and.bubble.right"
        case .contacts: "person.2"
        case .settings: "gearshape"
        case .profile: "person.crop.circle"
        }
    }
}

/// The main pages. Each keeps what is open on it; one that was never shown isn’t built.
final class MainTabs: ObservableObject {
    static let shared = MainTabs()
    @Published private(set) var tab = MainTab.chats
    @Published private(set) var built: Set<MainTab> = [.chats]
    @Published var contacts: [ChatDestination] = []
    /// The linked app whose people are to be shown there.
    @Published var contactsOf: String?

    func show(_ next: MainTab) {
        built.insert(next)
        if tab != next { tab = next }
    }

    func showContacts(of app: String) {
        contacts = []
        contactsOf = app
        show(.contacts)
    }

    /// To the chats, for one that opens there. Another one that is open elsewhere closes.
    func showChats() {
        contacts = []
        show(.chats)
    }
}

extension View {
    /// Stays as it is while another main page is shown.
    func mainPage(_ page: MainTab, _ shown: MainTab) -> some View {
        opacity(page == shown ? 1 : 0).allowsHitTesting(page == shown).accessibilityHidden(page != shown)
            .environment(\.mainPageShown,page == shown)
    }
}

/// The bar at the bottom of the main pages. It belongs to the page, so what is opened from there lies over it.
struct MainBar: View {
    @EnvironmentObject private var core: Friends
    @ObservedObject private var tabs = MainTabs.shared
    @Environment(\.colorScheme) private var scheme
    @State private var typing = false

    /// Friend requests count, muted and archived chats don’t.
    private var unread: Int {
        let state = core.local
        return (core.groupRows + core.chatRows + core.linkedRows).reduce(0) { sum,row in
            let id = row.text("conversation_id")
            guard !row.flag("muted"), !row.flag("chat_deleted"), !state.archived.contains(id) else { return sum }
            let count = row["unread_count"] as? Int ?? 0
            return sum + (count > 0 ? count : row.flag("unread") || state.markedUnread(id) || row.text("request_direction") == "incoming" ? 1 : 0)
        }
    }

    var body: some View {
        let unread = unread
        Group {
            // The keyboard needs the room.
            if !typing {
                bar(unread).frame(maxWidth:500).padding(.horizontal,16).padding(.top,6).padding(.bottom,2)
            }
        }
        .frame(maxWidth:.infinity)
        .onReceive(NotificationCenter.default.publisher(for:UIResponder.keyboardWillShowNotification)) { _ in typing = true }
        .onReceive(NotificationCenter.default.publisher(for:UIResponder.keyboardWillHideNotification)) { _ in typing = false }
    }

    @ViewBuilder private func bar(_ unread: Int) -> some View {
        let row = HStack(spacing:0) {
            ForEach(MainTab.allCases,id:\.self) { entry($0,unread:$0 == .chats ? unread : 0) }
        }.padding(4).frame(height:64)
        if #available(iOS 26,*) { row.glassEffect(.regular,in:.capsule) }
        else {
            row.background(.regularMaterial,in:Capsule())
                .overlay(Capsule().strokeBorder(Color.primary.opacity(0.08),lineWidth:0.5))
                .shadow(color:.black.opacity(scheme == .dark ? 0 : 0.12),radius:8,y:2)
        }
    }

    private func entry(_ one: MainTab, unread: Int) -> some View {
        let chosen = tabs.tab == one
        return Button { tabs.show(one) } label: {
            VStack(spacing:3) {
                Group {
                    if one == .profile {
                        Avatar(row:["avatar":core.profile.object("picture").object("avatar")],size:25)
                            .overlay { if chosen { Circle().strokeBorder(.tint,lineWidth:1.5).padding(-2.5) } }
                    } else {
                        Image(systemName:one.sign).shown().symbolVariant(chosen ? .fill : .none).font(.system(size:21))
                    }
                }.frame(height:27)
                    .overlay(alignment:.topTrailing) {
                        if unread > 0 {
                            Text(verbatim:unread > 999 ? "999+" : String(unread)).shown().font(.system(size:12,weight:.medium)).foregroundStyle(.white)
                                .padding(.horizontal,5).frame(minWidth:18,minHeight:18).background(Color(uiColor:.systemRed),in:Capsule())
                                .fixedSize().alignmentGuide(.trailing) { $0.width / 2 }.offset(y:-3)
                        }
                    }
                Words(one.title).font(.system(size:10,weight:chosen ? .semibold : .medium)).lineLimit(1)
            }
            .foregroundStyle(chosen ? AnyShapeStyle(.tint) : AnyShapeStyle(Color.primary.opacity(0.75)))
            .frame(maxWidth:.infinity,maxHeight:.infinity)
            .background { if chosen { Capsule().fill(Color.primary.opacity(0.07)) } }
            .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(unread > 0 ? "\(one.title), \(unread) unread" : "\(one.title)")
        .accessibilityAddTraits(chosen ? .isSelected : [])
    }
}

/// How friends see this person, and how they find them.
struct OwnProfile: View {
    @EnvironmentObject private var core: Friends
    @State private var editing = false
    @State private var name = ""
    @State private var saving = false
    @State private var account = ""
    @State private var picturing = false
    @State private var code = false

    var body: some View {
        let id = core.profile.object("id").text("friends_id")
        let displayName = core.profile.object("name").text("value")
        Form {
            Section {
                VStack(spacing:14) {
                    ProfilePhotoPicker(avatar:core.profile.object("picture").object("avatar"),account:id,ask:$picturing)
                    if !displayName.isEmpty { Text(name:displayName).font(.title2.bold()).multilineTextAlignment(.center) }
                    ProfileRow(named:!displayName.isEmpty,
                               picture:!core.ready || id.isEmpty ? nil : { picturing = true },
                               code:{ code = true },
                               name:saving || id.isEmpty ? nil : {
                                   account = id
                                   name = displayName
                                   editing = true
                               })
                }
                .frame(maxWidth:.infinity)
                .listRowInsets(EdgeInsets()).listRowBackground(Color.clear)
            }
            Section {
                if !core.ownID.isEmpty { LabeledContent("Friends ID",value:core.ownID) }
            } footer: { FriendsIDNote() }
            InviteLink()
        }
        .screen("Profile")
        .scanButton()
        .navigationDestination(isPresented:$code) { MyFriendsQR() }
        .alert("Display name",isPresented:$editing) {
            TextField("Display name",text:$name).textInputAutocapitalization(.words)
            Button("Save") {
                guard core.ready, account == core.profile.object("id").text("friends_id") else { return }
                saving = true
                core.call("set_name",["name":name.trimmingCharacters(in:.whitespacesAndNewlines)],failure:{
                    saving = false
                    core.notice = $0.text("message").nonempty ?? "Couldn’t save your name."
                },done:{ _ in saving = false })
            }.disabled(name.trimmingCharacters(in:.whitespacesAndNewlines).count > 40)
            Button("Cancel",role:.cancel) {}
        }
    }
}
