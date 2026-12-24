import PhotosUI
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
                                Text(verbatim:person.row.text("title")).foregroundStyle(.primary)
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

struct GroupMembers: View {
    let message: (String) -> Void
    @EnvironmentObject private var core: Friends
    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var phase

    @State private var query = ""
    @State private var pages: GroupRoster?
    @State private var loading = false
    @State private var pageError = false
    @State private var revision = UUID()
    private var roster: GroupRoster { pages ?? GroupRoster(core.chat) }
    private var guest: Bool { core.chat.text("distribution") == "owner" && !core.chat.flag("is_creator") }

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
            if result.append(reply,for:core.chat.text("conversation_id")) { pages = result }
            else { pageError = true }
            loading = false
        })
    }

    var body: some View {
        NavigationStack {
            List {
                let members = roster.people.filter { PickMatch.matches(query,$0.flag("self") ? "You" : $0.text("name")) }
                Section {
                    GroupIdentity()
                    if guest {
                        Words("Only you and the creator appear here. Other members can see who wrote each message.")
                            .font(.footnote).foregroundStyle(.secondary)
                    } else if roster.more {
                        Text("Showing \(roster.people.count) people. Search covers loaded pages.")
                            .font(.footnote).foregroundStyle(.secondary)
                    }
                }
                TranslateChat(id:core.chat.text("conversation_id"))
                Section(guest ? "Creator and you" : "Members") {
                    PickSearch(query:$query,count:roster.people.count)
                    if members.isEmpty && !query.isEmpty { NothingFound() }
                    ForEach(members.indices, id:\.self) { i in
                        let member = members[i]
                        let label = Label {
                            VStack(alignment:.leading, spacing:4) {
                                Text(verbatim:member.flag("self") ? "You" : member.text("name"))
                                Text(member.flag("declined") ? "Declined" : member.flag("creator") ? "Creator" : member.flag("joined") ? "Joined" : "Invited").font(.caption).foregroundStyle(.secondary)
                            }
                        } icon: { Image(systemName:member.flag("joined") ? "person.fill.checkmark" : "person").shown() }
                        if member.text("conversation_id").isEmpty { label } else {
                            NavigationLink {
                                PersonProfile(person:PersonRef(conversation:core.chat.text("conversation_id"),member:member.text("conversation_id"),
                                                               name:member.text("name")),message:message)
                            } label: { label }
                        }
                    }
                }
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
            }
            .onChange(of:core.chat.text("audience_label")) { _,_ in
                pages = nil
                revision = UUID()
                loading = false
                pageError = false
            }
            .onDisappear { revision = UUID() }
            .screen("Group members",title:ScreenCover.own(guest ? "Group details" : "Members"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { Button(words:"Done") { dismiss() } }
        }
        .overlay { if phase != .active { Color(uiColor:.systemBackground).ignoresSafeArea() } }
        .onChange(of:core.ready) { _, ready in if !ready { dismiss() } }
    }
}

/// A group’s picture and name. Its creator changes them here.
private struct GroupIdentity: View {
    @EnvironmentObject private var core: Friends
    @State private var picked: PhotosPickerItem?
    @State private var naming = false
    @State private var name = ""
    /// The name typed is kept when it couldn’t be saved.
    @State private var unsaved = false
    @State private var busy = false
    @State private var problem: String?

    private func change(_ fields: JSON, failed: String, done: @escaping (Bool) -> Void = { _ in }) {
        guard !busy, let group = GroupChat.rawID(core.chat.text("conversation_id")) else { return }
        busy = true
        core.call("change_group",fields.merging(["group_id":group]) { a,_ in a },showResultMessage:false,failure:{ error in
            busy = false
            problem = GroupChat.reason(error.text("code")) ?? failed
            done(false)
        }) { _ in busy = false; done(true) }
    }

    private func paint(_ photo: ProfilePhoto?) {
        change(["picture":Friends.choice(photo)],failed:"Couldn’t change the picture. Try again.")
    }

    var body: some View {
        let chat = core.chat
        let title = chat.object("header").text("title")
        let features = core.changesGroups ? chat["features"] as? [String] ?? [] : []
        let pictured = !chat.object("avatar").isEmpty
        VStack(spacing:10) {
            Avatar(row:["conversation_id":chat.text("conversation_id"),"avatar":chat.object("avatar")],size:96)
            Text(verbatim:title).font(.title2.bold()).multilineTextAlignment(.center)
            Text(verbatim:chat.text("audience_label")).foregroundStyle(.secondary)
            if features.contains("rename") {
                Button(words:"Rename group") {
                    if !unsaved { name = title }
                    naming = true
                }
            }
            if features.contains("picture") {
                HStack(spacing:20) {
                    PhotosPicker(selection:$picked,matching:.images) { Words(pictured ? "Change picture" : "Choose picture") }
                    if pictured { Button(words:"Remove picture") { paint(nil) } }
                }
            }
        }
        .buttonStyle(.borderless).disabled(busy).frame(maxWidth:.infinity).padding(.vertical,8)
        .task(id:picked) {
            guard let item = picked else { return }
            let photo = await item.portrait()
            guard !Task.isCancelled else { return }
            picked = nil
            if let photo { paint(photo) } else { problem = "Couldn’t open that picture. Choose another one." }
        }
        .alert("Rename group",isPresented:$naming) {
            TextField("Group name",text:$name)
            Button("Cancel",role:.cancel) { unsaved = false }
            Button("Save") {
                unsaved = true
                change(["title":name.trimmingCharacters(in:.whitespacesAndNewlines)],failed:"Couldn’t rename the group. Try again.") { unsaved = !$0 }
            }.disabled(!GroupChat.valid(name,count:2,direct:false))
        } message: { Text("Everyone in the group sees this name.") }
        .onChange(of:name) { _,text in if text.unicodeScalars.count > 80 { name = String(String.UnicodeScalarView(text.unicodeScalars.prefix(80))) } }
        .alert("Group",isPresented:Binding(get:{ problem != nil },set:{ if !$0 { problem = nil } })) {
            Button("OK") { problem = nil }
        } message: { Text(problem ?? "") }
    }
}

struct GroupInvitation: View {
    @EnvironmentObject private var core: Friends
    let id: String
    @Binding var members: Bool
    @State private var confirming = false
    @State private var waiting = false
    var body: some View {
        VStack(spacing:12) {
            Image(systemName:"person.3.fill").shown().font(.largeTitle).foregroundStyle(.tint)
            Words("Group invitation").font(.headline)
            if core.chat.text("distribution") == "owner" {
                Text(verbatim:core.chat.text("audience_label")).font(.subheadline.bold())
                Text(GroupChat.guestNote).font(.callout)
                Button(words:"Group details") { members = true }
            } else {
                Words("Everyone must accept before chatting. After setup you can chat directly without the creator online.")
                    .font(.callout)
                Button(words:"Review members") { members = true }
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
