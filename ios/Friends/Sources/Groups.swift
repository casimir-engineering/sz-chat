import SwiftUI

private final class InviteSearch: ObservableObject {
    @Published private(set) var displayedTerm = ""
    @Published private(set) var rows: [InviteDirectory.Friend] = []
    @Published private(set) var allowed = Set<String>()
    private var directory = InviteDirectory([])
    private var query = ""
    private var indexed = UUID()
    private var searched = UUID()
    private let queue = DispatchQueue(label:"app.shenzhen.messenger.invite",qos:.userInitiated)

    func populate(_ rows: [JSON]) {
        let revision = UUID()
        indexed = revision
        queue.async {
            let directory = InviteDirectory(rows)
            DispatchQueue.main.async {
                guard self.indexed == revision else { return }
                self.directory = directory
                if directory.ids != self.allowed { self.allowed = directory.ids }
                self.search(self.query)
            }
        }
    }

    func search(_ term: String) {
        query = term
        let revision = UUID()
        searched = revision
        let directory = directory
        queue.async {
            let result = directory.matching(term)
            DispatchQueue.main.async {
                if self.searched == revision { self.displayedTerm = term; self.rows = result }
            }
        }
    }
}

struct NewGroup: View {
    @EnvironmentObject private var core: Friends
    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var phase
    let open: (String) -> Void
    @StateObject private var search = InviteSearch()
    @State private var title = ""
    @State private var query = ""
    @State private var selected: Set<String> = []
    @State private var onlySelected = false
    @State private var direct = false
    @State private var token = UUID().uuidString
    @State private var submitting = false
    @State private var confirming = false
    @State private var problem: String?
    private var directMode: Bool { direct || !core.supportsOwnerGroups }
    private var contacts: [InviteDirectory.Friend] {
        onlySelected ? search.rows.filter { selected.contains($0.id) } : search.rows
    }

    private func create() {
        guard !submitting else { return }
        let revision = token
        let ids = selected
        let contacts = core.list.rows("rows")
        let name = title
        let direct = directMode
        submitting = true
        DispatchQueue.global(qos:.userInitiated).async {
            let fields = GroupChat.creation(name,ids:ids,contacts:contacts,token:revision,direct:direct)
            DispatchQueue.main.async {
                guard let fields, token == revision, ids == selected, core.ready else {
                    submitting = false
                    problem = "Your selection has changed. Review the invited friends and try again."
                    return
                }
                send(fields)
            }
        }
    }

    private func send(_ fields: JSON) {
        core.call("create_group", fields, failure:{ error in
            submitting = false
            problem = GroupChat.reason(error.text("code")) ??
                (directMode ? "Check that everyone in the direct group is already friends." :
                 "Couldn’t create this group. Review your selection and try again.")
        }, done:{ result in
            let id = "group:" + result.text("group_id")
            dismiss()
            if GroupChat.rawID(id) != nil { open(id) }
        })
    }

    var body: some View {
        NavigationStack {
            List {
                Section {
                    TextField("Group name", text:$title).autocorrectionDisabled()
                    if core.supportsOwnerGroups { Toggle(words:"Direct group", isOn:$direct) }
                } footer: {
                    VStack(alignment:.leading,spacing:5) {
                        Text(directMode ? GroupChat.directNote : "Choose at least two friends. " + GroupChat.ownerNote)
                        if directMode && selected.count > 7 {
                            Text("Remove \(selected.count - 7) people or turn off Direct group.").foregroundStyle(.red)
                        }
                    }
                }
                Section {
                    PickSearch(query:$query,count:search.allowed.count,prompt:"Search friends")
                    let matches = contacts
                    if onlySelected && !selected.isEmpty {
                        Button(words:"Clear selection", role:.destructive) { selected.removeAll() }
                    } else if !directMode && matches.count > 1 {
                        Button("Select all \(matches.count) shown") { selected.formUnion(matches.map(\.id)) }
                            .disabled(search.displayedTerm != query)
                    }
                    if matches.isEmpty {
                        if query.isEmpty { Words("No friends to invite yet").foregroundStyle(.secondary) } else { NothingFound() }
                    }
                    ForEach(matches) { person in
                        let chosen = selected.contains(person.id)
                        Button {
                            if chosen { selected.remove(person.id) }
                            else { selected.insert(person.id) }
                        } label: {
                            HStack {
                                Avatar(row:person.row)
                                Text(verbatim:person.row.text("title")).foregroundStyle(Color.primary)
                                Spacer()
                                Image(systemName:chosen ? "checkmark.circle.fill" : "circle").shown()
                                    .font(.title2).foregroundStyle(chosen ? Color.accentColor : .secondary)
                            }
                        }
                        .accessibilityAddTraits(chosen ? .isSelected : [])
                        .disabled(!chosen && directMode && selected.count >= 7)
                    }
                } header: {
                    HStack {
                        Text("\(selected.count) selected")
                        Spacer()
                        if !selected.isEmpty || onlySelected {
                            Button(onlySelected ? "All friends" : "Review") {
                                onlySelected.toggle()
                                query = ""
                            }
                        }
                    }
                }
            }
            .disabled(submitting)
            .screen("New Group")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement:.cancellationAction) { Button(words:"Cancel") { dismiss() }.disabled(submitting) }
                ToolbarItem(placement:.confirmationAction) {
                    Button(words:"Create") { confirming = true }
                        .disabled(submitting || !GroupChat.valid(title,count:selected.count,direct:directMode))
                }
            }
            .onChange(of:title) { _,_ in token = UUID().uuidString }
            .onChange(of:directMode) { _,_ in token = UUID().uuidString }
            .onChange(of:selected) { _, value in
                token = UUID().uuidString
                if value.isEmpty { onlySelected = false }
            }
            .onChange(of:query) { _, text in search.search(text) }
            .onReceive(core.$list) { search.populate($0.rows("rows")) }
            .onChange(of:search.allowed) { _, ids in selected.formIntersection(ids) }
            .alert("Invite \(selected.count) friends to “\(title)”?",isPresented:$confirming) {
                Button("Create and invite") { create() }
                Button("Cancel",role:.cancel) {}
            } message: {
                Text(directMode ? GroupChat.directNote : GroupChat.ownerNote)
            }
        }
        .interactiveDismissDisabled(submitting)
        .alert("New Group", isPresented:Binding(get:{ problem != nil },set:{ if !$0 { problem = nil } })) {
            Button("OK") { problem = nil }
        } message: { Text(problem ?? "") }
        .overlay { if phase != .active { Color(uiColor:.systemBackground).ignoresSafeArea() } }
        .onChange(of:core.ready) { _, ready in if !ready { dismiss() } }
        .onChange(of:core.notice) { _, error in if error != nil { dismiss() } }
    }
}

/// The page behind a group’s picture and name.
struct GroupInfo: View {
    let id: String
    /// The group in the list, known before the rest of it is.
    let row: JSON
    let message: (String) -> Void
    @EnvironmentObject private var core: Friends

    @State private var query = ""
    @State private var pages: GroupRoster?
    @State private var loading = false
    @State private var pageError = false
    @State private var revision = UUID()
    @State private var adding = false
    @State private var removing: JSON?
    @State private var leaving = false
    @State private var busy = false
    @State private var problem: String?
    private var chat: JSON { core.chat.text("conversation_id") == id ? core.chat : [:] }
    private var roster: GroupRoster { pages ?? GroupRoster(chat) }
    private var guest: Bool { chat.text("distribution") == "owner" && !chat.flag("is_creator") }

    private func loadPage() {
        guard !loading, let fields = roster.request else { return }
        loading = true
        pageError = false
        let ticket = revision
        core.call("group_members", fields, failure:{ _ in
            guard ticket == revision else { return }
            loading = false
            pageError = true
        }, done:{ reply in
            guard ticket == revision else { return }
            var result = roster
            if result.append(reply,for:id) { pages = result }
            else { pageError = true }
            loading = false
        })
    }

    private var over: Bool { chat.text("group_state") == "unavailable" }

    private func offers(_ feature: String) -> Bool {
        core.managesMembers && (chat["features"] as? [String] ?? []).contains(feature)
    }

    /// Who is in the group and how far they are. The pages loaded so far belong to it.
    private var standing: String {
        chat.text("audience_label") + chat.rows("members").map { "\n\($0.text("conversation_id")) \(Self.state($0)) \($0.flag("left"))" }.joined()
    }

    private func change(_ call: String, _ fields: JSON, or failure: String) {
        guard let group = GroupChat.rawID(id) else { return }
        busy = true
        core.call(call,fields.merging(["group_id":group]) { a,_ in a },showResultMessage:false,failure:{ error in
            busy = false
            problem = error.text("message").nonempty ?? GroupChat.reason(error.text("code")) ?? failure
        }) { _ in busy = false }
    }

    private static func state(_ member: JSON) -> String {
        if member.flag("needs_update") { return "Needs to update SZ Chat first" }
        return member.flag("declined") ? "Declined" : member.flag("creator") ? "Creator" : member.flag("joined") ? "Joined" : "Invited"
    }

    var body: some View {
        List {
            let members = roster.people.filter { !$0.flag("left") && (!guest || $0.flag("self") || $0.flag("creator")) }.filter { PickMatch.matches(query,$0.flag("self") ? "You" : $0.text("name")) }
            Section {
                GroupIdentity(id:id,chat:chat,row:row) { message(id) }
                if guest {
                    Words("Only you and the creator appear here. Other members can see who wrote each message.")
                        .font(.footnote).foregroundStyle(.secondary)
                } else if roster.more {
                    Text("Showing \(roster.people.count) people. Search covers loaded pages.")
                        .font(.footnote).foregroundStyle(.secondary)
                }
            }
            TranslateChat(id:id)
            // Nothing comes any more in a group that is over.
            if core.mutesGroups && (chat.isEmpty || !over) { MuteChat(id:id,before:row.flag("muted")) }
            if chat.isEmpty { ProgressView().frame(maxWidth:.infinity).listRowBackground(Color.clear) }
            else { Section(guest ? "Creator and you" : "Members") {
                PickSearch(query:$query,count:roster.people.count)
                if offers("add") { Button { adding = true } label: { Label("Add people",systemImage:"person.badge.plus").shown() } }
                ForEach([chat.text("members_note"),chat.text("files_note")].filter { !$0.isEmpty },id:\.self) { note in
                    Text(verbatim:note).font(.footnote).foregroundStyle(.secondary)
                }
                if members.isEmpty && !query.isEmpty { NothingFound() }
                ForEach(members.indices, id:\.self) { i in
                    let member = members[i]
                    let label = Label {
                        VStack(alignment:.leading, spacing:4) {
                            Text(verbatim:member.flag("self") ? "You" : member.text("name"))
                            Text(Self.state(member)).font(.caption).foregroundStyle(.secondary)
                        }
                    } icon: { Image(systemName:member.flag("joined") ? "person.fill.checkmark" : "person").shown() }
                    let removable = offers("remove") && member.flag("can_remove")
                    if member.text("conversation_id").isEmpty { label } else {
                        NavigationLink {
                            PersonProfile(person:PersonRef(conversation:id,member:member.text("conversation_id"),
                                                           name:member.text("name")),message:message)
                        } label: { label }
                        .swipeActions(edge:.trailing,allowsFullSwipe:false) { if removable { remove(member).tint(.red) } }
                        .contextMenu { if removable { remove(member) } }
                    }
                }
            } }
            if roster.more {
                Button {
                    loadPage()
                } label: {
                    HStack {
                        Text(pageError ? "Try loading more people again" : "Load more people")
                        if loading { ProgressView() }
                    }
                }
                .disabled(loading)
            }
            let leave = chat.object("leave")
            if offers("leave") && !leave.text("label").isEmpty {
                Section { Button(role:.destructive) { leaving = true } label: { Text(verbatim:leave.text("label")) } }
            }
        }
        .disabled(busy)
        .coveredSheet(isPresented:$adding) {
            AddMembers(id:id,name:chat.object("header").text("title"),
                       taken:Set(roster.people.filter { !$0.flag("left") }.map { $0.text("conversation_id") } + (chat["cannot_add"] as? [String] ?? [])),
                       note:chat.text("cannot_add_note"))
        }
        .modifier(AskInOwnWords(ask:removing?.object("remove_confirm") ?? [:],asking:Binding(get:{ removing != nil },set:{ if !$0 { removing = nil } }),
                                subject:removing) { member in
            change("change_members",["remove":[member.text("conversation_id")]],or:"Couldn’t remove \(member.text("name")). Try again.")
        })
        .modifier(AskInOwnWords(ask:chat.object("leave").object("confirm"),asking:$leaving,subject:leaving ? chat : nil) { _ in
            change("leave_group",[:],or:"That didn’t work. Try again.")
        })
        .alert("Group",isPresented:Binding(get:{ problem != nil },set:{ if !$0 { problem = nil } })) {
            Button("OK") { problem = nil }
        } message: { Text(problem ?? "") }
        .onChange(of:standing) { _,_ in
            pages = nil
            revision = UUID()
            loading = false
            pageError = false
        }
        .screen("Group info").navigationBarTitleDisplayMode(.inline)
    }

    private func remove(_ member: JSON) -> some View {
        Button(role:.destructive) { removing = member } label: { Label("Remove",systemImage:"person.badge.minus").shown() }
    }
}

/// A question whose words come with what it is about.
private struct AskInOwnWords: ViewModifier {
    let ask: JSON
    @Binding var asking: Bool
    let subject: JSON?
    let act: (JSON) -> Void

    func body(content: Content) -> some View {
        content.alert(ask.text("title"),isPresented:$asking,presenting:subject) { subject in
            Button(ask.text("confirm_label").nonempty ?? "OK",role:ask.flag("destructive") ? .destructive : nil) { act(subject) }
            Button(ask.text("cancel_label").nonempty ?? "Cancel",role:.cancel) {}
        } message: { _ in Text(verbatim:ask.text("body")) }
    }
}

/// Friends to invite to a group that is there already.
private struct AddMembers: View {
    let id: String
    let name: String
    /// Those who are in already, or can’t be.
    let taken: Set<String>
    /// Who of them can’t be added yet, and why.
    let note: String
    @EnvironmentObject private var core: Friends
    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var phase
    @StateObject private var search = InviteSearch()
    @State private var query = ""
    @State private var selected: Set<String> = []
    @State private var busy = false
    @State private var problem: String?

    private func add() {
        guard let group = GroupChat.rawID(id) else { return }
        busy = true
        core.call("change_members",["group_id":group,"add":selected.sorted()],showResultMessage:false,failure:{ error in
            busy = false
            problem = error.text("message").nonempty ?? GroupChat.reason(error.text("code")) ?? "Couldn’t add them. Try again."
        }) { _ in dismiss() }
    }

    var body: some View {
        NavigationStack {
            List {
                Section {
                    PickSearch(query:$query,count:search.allowed.count,prompt:"Search friends")
                    let friends = search.rows
                    if friends.isEmpty {
                        if query.isEmpty { Words("No friends to add").foregroundStyle(.secondary) } else { NothingFound() }
                    }
                    ForEach(friends) { person in
                        let chosen = selected.contains(person.id)
                        Button { if chosen { selected.remove(person.id) } else { selected.insert(person.id) } } label: {
                            HStack {
                                Avatar(row:person.row)
                                Text(verbatim:person.row.text("title")).foregroundStyle(Color.primary)
                                Spacer()
                                Image(systemName:chosen ? "checkmark.circle.fill" : "circle").shown()
                                    .font(.title2).foregroundStyle(chosen ? Color.accentColor : .secondary)
                            }
                        }
                        .accessibilityAddTraits(chosen ? .isSelected : [])
                    }
                } footer: {
                    VStack(alignment:.leading,spacing:5) {
                        Words("They see only what is written after they join.")
                        if !note.isEmpty { Text(verbatim:note) }
                    }
                }
            }
            .disabled(busy)
            .screen("Add people").navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement:.cancellationAction) { Button(words:"Cancel") { dismiss() }.disabled(busy) }
                ToolbarItem(placement:.confirmationAction) { Button(words:"Add") { add() }.disabled(busy || selected.isEmpty) }
            }
            .onChange(of:query) { _,text in search.search(text) }
            .onReceive(core.$list) { list in
                search.populate(list.rows("rows").filter { !taken.contains($0.text("conversation_id")) })
            }
            .onChange(of:search.allowed) { _,ids in selected.formIntersection(ids) }
        }
        .interactiveDismissDisabled(busy)
        .alert("Add people",isPresented:Binding(get:{ problem != nil },set:{ if !$0 { problem = nil } })) {
            Button("OK") { problem = nil }
        } message: { Text(problem ?? "") }
        .overlay { if phase != .active { Color(uiColor:.systemBackground).ignoresSafeArea() } }
        .onChange(of:core.ready) { _,ready in if !ready { dismiss() } }
    }
}

/// A group’s picture and name. Its creator changes them here.
private struct GroupIdentity: View {
    let id: String
    let chat: JSON
    let row: JSON
    let message: () -> Void
    @EnvironmentObject private var core: Friends
    @State private var painting = false
    @State private var naming = false
    @State private var name = ""
    /// The name typed is kept when it couldn’t be saved.
    @State private var unsaved = false
    @State private var busy = false
    @State private var problem: String?

    private func change(_ fields: JSON, done: @escaping (String?) -> Void) {
        guard let group = GroupChat.rawID(id) else { return }
        core.call("change_group",fields.merging(["group_id":group]) { a,_ in a },showResultMessage:false,failure:{ error in
            done(GroupChat.reason(error.text("code")) ?? "")
        }) { _ in done(nil) }
    }

    var body: some View {
        let header = core.visibleChat(id).object("header")
        let title = header.text("title").nonempty ?? row.text("title")
        let features = core.changesGroups && chat.text("group_state") != "unavailable" ? chat["features"] as? [String] ?? [] : []
        let avatar = chat.isEmpty ? row.object("avatar") : chat.object("avatar")
        let picture = { Avatar(row:["conversation_id":id,"avatar":avatar],size:$0) }
        VStack(spacing:10) {
            RoundPicture(path:avatar.text("kind") == "image" ? avatar.text("path") : "",name:title,size:132,
                         change:features.contains("picture") ? { painting = true } : nil) { picture(132) }
            Text(verbatim:title).font(.title2.bold()).multilineTextAlignment(.center)
            Text(verbatim:header.text("subtitle")).foregroundStyle(.secondary).multilineTextAlignment(.center)
            HStack(spacing:20) {
                Button(action:message) { Label("Message",systemImage:"bubble.left").shown() }
                if features.contains("rename") {
                    Button(words:"Rename group") {
                        if !unsaved { name = title }
                        naming = true
                    }
                }
            }
        }
        .buttonStyle(.borderless).disabled(busy).frame(maxWidth:.infinity).padding(.vertical,8)
        .coveredSheet(isPresented:$painting) {
            PictureSheet(name:title,own:!avatar.isEmpty,picture:picture) { photo,done in
                change(["picture":Friends.choice(photo)]) { done($0 == nil) }
            }
        }
        .alert("Rename group",isPresented:$naming) {
            TextField("Group name",text:$name)
            Button("Cancel",role:.cancel) { unsaved = false }
            Button("Save") {
                unsaved = true
                busy = true
                change(["title":name.trimmingCharacters(in:.whitespacesAndNewlines)]) { failed in
                    busy = false
                    unsaved = failed != nil
                    problem = failed.map { $0.nonempty ?? "Couldn’t rename the group. Try again." }
                }
            }.disabled(!GroupChat.valid(name,count:2,direct:false))
        } message: { Text("Everyone in the group sees this name.") }
        .onChange(of:name) { _,text in if text.unicodeScalars.count > 80 { name = text.cut(80) } }
        .alert("Group",isPresented:Binding(get:{ problem != nil },set:{ if !$0 { problem = nil } })) {
            Button("OK") { problem = nil }
        } message: { Text(problem ?? "") }
    }
}

struct GroupInvitation: View {
    @EnvironmentObject private var core: Friends
    let id: String
    let review: () -> Void
    @State private var confirming = false
    @State private var waiting = false
    var body: some View {
        VStack(spacing:12) {
            Image(systemName:"person.3.fill").shown().font(.largeTitle).foregroundStyle(.tint)
            Words("Group invitation").font(.headline)
            if core.chat.text("distribution") == "owner" {
                Text(verbatim:core.chat.text("audience_label")).font(.subheadline.bold())
                Text(GroupChat.guestNote).font(.callout)
                Button(words:"Group details",action:review)
            } else {
                Words("Everyone must accept before chatting. After setup you can chat directly without the creator online.")
                    .font(.callout)
                Button(words:"Review members",action:review)
            }
            HStack {
                Button(words:"Decline", role:.destructive) { confirming = true }.buttonStyle(.bordered)
                Button(words:"Join group") { respond("accept_group") }.buttonStyle(.borderedProminent)
            }
            .disabled(waiting)
        }
        .multilineTextAlignment(.center).padding().background(.regularMaterial, in:RoundedRectangle(cornerRadius:16))
        .alert("Decline this group invitation?", isPresented:$confirming) {
            Button("Decline", role:.destructive) { respond("decline_group") }
            Button("Cancel",role:.cancel) {}
        }
        .onChange(of:core.notice) { _,_ in waiting = false }
    }
    private func respond(_ action: String) {
        guard let raw = GroupChat.rawID(id), core.chat.text("group_state") == "invited" else { return }
        waiting = true
        core.call(action, ["group_id":raw]) { _ in waiting = false }
    }
}
