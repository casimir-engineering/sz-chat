import SwiftUI

/// Somebody as they were tapped. The name and picture known there are on screen at once.
struct PersonRef: Identifiable {
    let conversation: String
    /// Empty: the other person of a chat of two.
    var member = ""
    var name = ""
    var avatar: JSON = [:]
    var id: String { conversation + "\n" + member }
}

struct PersonProfile: View {
    let person: PersonRef
    let message: (String) -> Void
    /// Opened from the chat of two itself, so there is always one to go to.
    var ownChat = false
    @EnvironmentObject private var core: Friends
    @State private var facts: JSON = [:]

    /// A friend's picture is known from the list of chats.
    private var avatar: JSON {
        [facts.object("avatar"),person.avatar].first { !$0.isEmpty } ??
            core.list.rows("rows").first { !person.member.isEmpty && $0.text("conversation_id") == person.member }?.object("avatar") ?? [:]
    }

    var body: some View {
        let name = facts.text("name").nonempty ?? person.name
        let here = facts.text("group_name")
        let chat = ownChat ? person.conversation : facts.text("conversation_id")
        let friendsID = facts.text("friends_id")
        let other = !facts.flag("self") && !facts.flag("blocked")
        List {
            Section {
                VStack(spacing:10) {
                    PersonPicture(avatar:avatar)
                    Text(verbatim:name).font(.title2.bold()).multilineTextAlignment(.center)
                    if !here.isEmpty && here != name {
                        Text("In this group: \(here)").foregroundStyle(.secondary).multilineTextAlignment(.center)
                    }
                    if !chat.isEmpty && other {
                        Button { message(chat) } label: { Label("Message",systemImage:"bubble.left").shown() }.buttonStyle(.borderless)
                    }
                }.frame(maxWidth:.infinity).padding(.vertical,8)
            }
            if person.member.isEmpty { TranslateChat(id:person.conversation) }
            let username = facts.text("username"), phone = facts.text("phone")
            let more = facts.rows("details").filter { !$0.text("label").isEmpty && !$0.text("value").isEmpty }.prefix(12)
            if !(username + phone + friendsID).isEmpty || !more.isEmpty {
                Section {
                    if !username.isEmpty { CopyRow(title:"Username",value:username) }
                    if !phone.isEmpty { CopyRow(title:"Phone",value:phone) }
                    ForEach(Array(more.enumerated()),id:\.offset) { _,line in CopyRow(label:line.text("label"),value:line.text("value")) }
                    if !friendsID.isEmpty { CopyRow(title:"Friends ID",value:"@" + friendsID) }
                }
            }
            if chat.isEmpty && other && (facts.flag("requested") || !friendsID.isEmpty) {
                if facts.flag("requested") { Section { Words("You’ve asked to be friends.").foregroundStyle(.secondary) } }
                else {
                    Section {
                        NavigationLink { AddFriend(id:friendsID) } label: { Label("Add friend",systemImage:"person.badge.plus").shown() }
                    }
                }
            }
        }
        .screen("Profile of a person",title:ownChat ? "Contact info" : "").navigationBarTitleDisplayMode(.inline)
        // A sharper picture can arrive while the page is open.
        .task(id:core.ready ? core.list["plugins_revision"] as? Int ?? 0 : -1) {
            guard core.ready else { return }
            if !facts.isEmpty { do { try await Task.sleep(for:.milliseconds(500)) } catch { return } }
            var fields: JSON = ["conversation_id":person.conversation]
            if !person.member.isEmpty { fields["member_id"] = person.member }
            core.call("person",fields,showResultMessage:false,failure:{ _ in }) { facts = $0 }
        }
    }
}

struct PersonSheet: View {
    let person: PersonRef
    let message: (String) -> Void
    @EnvironmentObject private var core: Friends
    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var phase

    var body: some View {
        NavigationStack {
            PersonProfile(person:person,message:message).toolbar { Button(words:"Done") { dismiss() } }
        }
        .overlay { if phase != .active { Color(uiColor:.systemBackground).ignoresSafeArea() } }
        .onChange(of:core.ready) { _,ready in if !ready { dismiss() } }
    }
}

/// A large picture. A tap shows all of it.
struct PersonPicture: View {
    let avatar: JSON
    @State private var whole = false
    @Environment(\.scenePhase) private var phase

    private var path: String { avatar.text("kind") == "image" ? avatar.text("path") : "" }

    var body: some View {
        Group {
            let picture = Avatar(row:["avatar":avatar],size:132)
            // A disabled button would be pale.
            if path.isEmpty { picture } else { Button { whole = true } label: { picture }.buttonStyle(.plain).accessibilityLabel("Photo") }
        }
            .coveredSheet(isPresented:$whole) {
                NavigationStack {
                    ZStack {
                        if let image = ChatPictures.image(path,side:2048) { ZoomedPhoto(image:image) {} }
                    }
                    .ignoresSafeArea().background(Color.black.ignoresSafeArea())
                    .screen("Photo",title:"").navigationBarTitleDisplayMode(.inline).toolbarColorScheme(.dark,for:.navigationBar)
                    .toolbar { Button(words:"Done") { whole = false } }
                }
                .overlay { if phase != .active { Color(uiColor:.systemBackground).ignoresSafeArea() } }
            }
    }
}

struct CopyRow: View {
    var title: StaticString?
    /// Or words that came with the value.
    var label = ""
    let value: String
    @State private var copied = false

    var body: some View {
        HStack {
            VStack(alignment:.leading,spacing:3) {
                if !label.isEmpty { Text(verbatim:label).font(.footnote).foregroundStyle(.secondary) }
                if let title { Words(title).font(.footnote).foregroundStyle(.secondary) }
                Text(verbatim:value)
            }.accessibilityElement(children:.combine)
            Spacer()
            Button { MessageClipboard.copy(value); copied = true } label: {
                Text(copied ? "Copied" : "Copy").shown()
            }.buttonStyle(.borderless)
        }
        .task(id:copied) {
            guard copied, (try? await Task.sleep(for:.seconds(2))) != nil else { return }
            copied = false
        }
    }
}
