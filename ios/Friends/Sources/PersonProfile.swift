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
    @State private var starting = false
    @State private var problem: String?

    /// A friend's picture is known from the list of chats.
    private var avatar: JSON {
        [facts.object("avatar"),person.avatar].first { !$0.isEmpty } ??
            core.list.rows("rows").first { !person.member.isEmpty && $0.text("conversation_id") == person.member }?.object("avatar") ?? [:]
    }

    private var row: JSON { core.list.rows("rows").first { $0.text("conversation_id") == person.conversation } ?? [:] }

    var body: some View {
        let name = facts.text("name").nonempty ?? person.name
        let here = facts.text("group_name")
        let chat = ownChat ? person.conversation : facts.text("conversation_id")
        let friendsID = facts.text("friends_id")
        let other = !facts.flag("self") && !facts.flag("blocked")
        List {
            Section {
                VStack(spacing:10) {
                    PersonPicture(avatar:avatar,name:name)
                    Text(name:name).font(.title.weight(.medium)).multilineTextAlignment(.center)
                    if !here.isEmpty && here != name {
                        Text("In this group: \(here)").foregroundStyle(.secondary).multilineTextAlignment(.center)
                    }
                    if ownChat || !chat.isEmpty && other {
                        InfoActions(mute:ownChat ? person.conversation : nil,before:row) {
                            if !chat.isEmpty && other { Button { message(chat) } label: { Label("Message",systemImage:"bubble.left").shown() } }
                        }
                    } else if starting || facts.flag("starting") {
                        Words("Opening the chat…").foregroundStyle(.secondary).frame(minHeight:58).padding(.top,6)
                    } else if facts.flag("can_start") && other {
                        Button(action:start) { Label("Message",systemImage:"bubble.left").shown() }.buttonStyle(InfoButton()).padding(.top,6).disabled(!core.ready)
                    }
                    if let problem = problem ?? facts.text("error").nonempty {
                        Text(verbatim:problem).foregroundStyle(.red).multilineTextAlignment(.center)
                    }
                }.infoHeader()
            }
            if person.member.isEmpty {
                SharedMediaRow(chat:person.conversation,title:name)
                TranslateChat(id:person.conversation)
            }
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
            if chat.isEmpty && other && !facts.flag("can_start") && !facts.flag("starting") && (facts.flag("requested") || !friendsID.isEmpty) {
                if facts.flag("requested") { Section { Words("You’ve asked to be friends.").foregroundStyle(.secondary) } }
                else {
                    Section {
                        NavigationLink { AddFriend(id:friendsID) } label: { Label("Add friend",systemImage:"person.badge.plus").shown() }
                    }
                }
            }
        }
        // Asked for here: it opens as soon as it is there.
        .onChange(of:chat) { _,chat in if starting && !chat.isEmpty { starting = false; message(chat) } }
        .onChange(of:facts.text("error")) { _,error in if !error.isEmpty { starting = false } }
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

    private func start() {
        starting = true
        problem = nil
        core.call("start_chat",["conversation_id":person.conversation,"member_id":person.member],showResultMessage:false,failure:{ _ in
            starting = false
            problem = "Couldn’t open the chat. Try again."
        }) { reply in
            if let there = reply.text("conversation_id").nonempty { starting = false; message(there) }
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

/// The picture of somebody else. A tap shows all of it.
struct PersonPicture: View {
    let avatar: JSON
    let name: String

    var body: some View {
        RoundPicture(path:avatar.text("kind") == "image" ? avatar.text("path") : "",name:name,size:100) { Avatar(row:["avatar":avatar],size:100) }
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
