import SwiftUI

struct AgentChooser: View {
    @ObservedObject var session: AssistantSession
    @EnvironmentObject private var core: Friends
    @Environment(\.dismiss) private var dismiss
    @State private var creating = false
    @State private var deleting: AssistantProfile?
    @State private var name = ""
    @State private var problem: String?
    @State private var query = ""

    var body: some View {
        NavigationStack {
            List {
                Section {
                    let shown = session.agents.filter { PickMatch.matches(query,$0.name) }
                    PickSearch(query:$query,count:session.agents.count)
                    if shown.isEmpty && !query.isEmpty { NothingFound() }
                    ForEach(shown) { agent in
                        Button {
                            session.select(agent)
                            dismiss()
                        } label: {
                            HStack {
                                Image(systemName:"sparkles").shown().frame(width:30,height:30)
                                VStack(alignment:.leading,spacing:3) {
                                    Text(verbatim:agent.name).foregroundStyle(.primary)
                                    Text(AgentRights.reading(core,agent))
                                        .font(.footnote).foregroundStyle(.secondary).lineLimit(2)
                                }
                                Spacer()
                                if agent == session.active { Image(systemName:"checkmark").shown().foregroundStyle(.tint) }
                            }.contentShape(Rectangle())
                        }.buttonStyle(.plain).swipeActions {
                            Button(role:.destructive) { deleting = agent } label: { Label("Delete",systemImage:"trash").shown() }
                        }
                    }
                    Button { creating = true } label: { Label("New agent",systemImage:"plus").shown() }
                } footer: {
                    Words("Each agent has its own conversation, model and chats it can read.")
                }
                if let agent = session.active {
                    Button(words:"Delete this agent",role:.destructive) { deleting = agent }
                }
                if let problem { Text(problem).foregroundStyle(.red) }
            }.disabled(session.saving)
                .screen("Agents").navigationBarTitleDisplayMode(.inline)
                .toolbar { Button(words:"Done") { dismiss() } }
                .alert("New agent",isPresented:$creating) {
                    TextField("Name",text:$name)
                    Button("Create") {
                        session.save(nil,name:name,model:AssistantSession.defaultModel,grant:AssistantContext(),core:core) { error in
                            if let error { problem = error } else { dismiss() }
                        }
                    }.disabled(!(1...48).contains(name.trimmingCharacters(in:.whitespacesAndNewlines).unicodeScalars.count))
                    Button("Cancel",role:.cancel) {}
                }
                .alert("Delete “\(deleting?.name ?? "")”?", isPresented:Binding(
                    get:{ deleting != nil }, set:{ if !$0 { deleting = nil } }),presenting:deleting) { agent in
                    Button("Delete agent",role:.destructive) {
                        session.delete(agent,core:core) { error in
                            if let error { problem = error } else { dismiss() }
                        }
                    }
                    Button("Cancel",role:.cancel) {}
                } message: { _ in Text("This deletes the agent and your conversation with it. What it changed stays changed.") }
        }
    }
}

/// Which chats an agent can read, and for how long. `lasting`: what the person came for. They can change it here, and keep
/// what they ticked.
struct ContextPicker: View {
    private enum Reach { case all, chosen, none }
    @ObservedObject var session: AssistantSession
    let profile: AssistantProfile
    @EnvironmentObject private var core: Friends
    @Environment(\.dismiss) private var dismiss
    @State private var lasting: Bool
    @State private var ticked: AssistantContext
    @State private var reach: Reach
    /// The length was changed here, so what counts for both came together.
    @State private var joined = false
    @State private var chose = false
    @State private var problem: String?
    @State private var folderQuery = ""
    private let rights: AgentRights

    init(session: AssistantSession, profile: AssistantProfile, lasting: Bool, core: Friends) {
        self.session = session
        self.profile = profile
        rights = AgentRights(core,profile.id)
        let start = (lasting ? rights.whole(profile.scope) : session.once).live(core)
        _lasting = State(initialValue:lasting)
        _ticked = State(initialValue:start)
        _reach = State(initialValue:start.all ? .all : start.coversChats || !lasting ? .chosen : .none)
    }

    /// What it can read until that is turned off. In earlier versions less was given, so that has to be confirmed first.
    private var always: AssistantContext {
        let whole = rights.whole(profile.scope).live(core)
        return rights.kept.reads && whole.coversChats && (whole.titles || whole.excerpts) ? whole : AssistantContext()
    }

    private func set(_ until: Bool) {
        guard until != lasting else { return }
        lasting = until
        let whole = rights.whole(profile.scope).live(core), next = session.once.live(core)
        // The first time, what already counts for the other length comes along.
        if !joined {
            let more = until ? whole : next
            ticked.selected.formUnion(more.selected)
            ticked.folderIDs.formUnion(more.folderIDs)
        }
        joined = true
        if chose { return }
        // All chats until it is turned off doesn't become all chats for the next message: that would open more than was chosen.
        ticked.all = next.all || until && whole.all
        reach = ticked.all ? .all : ticked.coversChats ? .chosen : reach == .all ? .none : reach
    }

    var body: some View {
        let choices = session.chats(core), folders = core.folderBook?.folders ?? []
        let hasLinked = choices.contains { LinkedChat.isRef($0.id) }
        // For the next message only, what it can read anyway is shown as such and stays as it is.
        let already = lasting ? AssistantContext() : always
        // All chats, but not those of linked apps: the person said so, or wasn't asked yet.
        let partly = (lasting ? rights.whole(profile.scope) : always).all && rights.kept.linked != .yes && hasLinked
        let full = already.all && !partly
        let open = Set(choices.map(\.id).filter { id in
            already.includes(id,folders) && (!LinkedChat.isRef(id) || rights.kept.linked == .yes || rights.kept.chats.contains(id))
        })
        let picked = AssistantContext(selected:ticked.selected.subtracting(open),folderIDs:ticked.folderIDs.subtracting(already.folderIDs),titles:true,excerpts:true)
        let count = choices.filter { !open.contains($0.id) && picked.includes($0.id,folders) }.count
        let tooMany = reach == .chosen && (ticked.selected.count > 2000 || ticked.folderIDs.count > 512 || count > 2000)

        NavigationStack {
            List {
                Section(words:"How long") {
                    HowLong(short:"Next message only",lasting:Binding(get:{ lasting },set:set))
                        .listRowInsets(EdgeInsets()).listRowBackground(Color.clear)
                }
                if let problem { Text(problem).foregroundStyle(.red) }
                if full {
                    Words("It can already read all your chats. To change that, choose “Until I turn it off”.")
                } else {
                    Section {
                        choice("All chats",.all,lasting && partly ? (rights.named(core) == 0 ? "Without your linked apps now. Tap to include them" : "Only \(rights.named(core)) from your linked apps now. Tap to include them all")
                               : lasting ? "Names and messages, also in linked apps and in chats you start later" : "Names and messages, also in linked apps") {
                            save(.all,picked,tapped:true)
                        }
                        choice("Chosen chats",.chosen,reach != .chosen ? "" : !picked.coversChats ? "Choose them below, then tap Save" : picked.summary.prefix(1).uppercased() + picked.summary.dropFirst()) {
                            reach = .chosen
                            chose = true
                            ticked.all = false
                        }
                        if already.coversChats {
                            let now = rights.summary(already,core)
                            choice("Only what’s already allowed",.none,now.prefix(1).uppercased() + now.dropFirst() + ", until you turn it off") { save(.none,picked) }
                        } else { choice("None of your chats",.none,"It can still do everything else") { save(.none,picked) } }
                    } footer: { Words("What it reads goes to OpenRouter and the company that runs the model.") }
                    if reach == .chosen {
                        if tooMany { Words("Choose up to 2,000 chats and 512 folders.").foregroundStyle(.red) }
                        if !folders.isEmpty { folderRows(folders,already,hasLinked) }
                        ChatSelectionRows(choices:choices,selected:$ticked.selected,allowed:open)
                    }
                }
            }.disabled(session.saving)
                .screen("What it can read").navigationBarTitleDisplayMode(.inline)
                .toolbar {
                    ToolbarItem(placement:.cancellationAction) { Button(words:"Cancel") { dismiss() } }
                    ToolbarItem(placement:.confirmationAction) {
                        Button(words:"Save") { if full { dismiss() } else { save(reach,picked) } }.disabled(session.saving || tooMany)
                    }
                }
        }
    }

    private func choice(_ label: StaticString, _ value: Reach, _ note: String, _ tap: @escaping () -> Void) -> some View {
        Button(action:tap) {
            HStack(spacing:12) {
                VStack(alignment:.leading,spacing:2) {
                    Words(label).foregroundStyle(Color.primary)
                    if !note.isEmpty { Text(note).font(.footnote).foregroundStyle(Color.secondary) }
                }
                Spacer(minLength:0)
                if reach == value { Image(systemName:"checkmark").shown().foregroundStyle(.tint) }
            }.contentShape(Rectangle())
        }.accessibilityAddTraits(reach == value ? .isSelected : [])
    }

    private func folderRows(_ folders: [ChatFolder], _ already: AssistantContext, _ hasLinked: Bool) -> some View {
        Section {
            let shown = folders.filter { PickMatch.matches(folderQuery,$0.name) }
            PickSearch(query:$folderQuery,count:folders.count,prompt:"Search folders")
            if shown.isEmpty { NothingFound() }
            ForEach(shown) { folder in
                let before = already.folderIDs.contains(folder.id), on = before || ticked.folderIDs.contains(folder.id)
                Button {
                    if !ticked.folderIDs.insert(folder.id).inserted { ticked.folderIDs.remove(folder.id) }
                } label: {
                    HStack(spacing:12) {
                        Image(systemName:on ? "checkmark.circle.fill" : "circle").shown().font(.title2)
                            .foregroundStyle(on && !before ? Color.accentColor : .secondary)
                        VStack(alignment:.leading,spacing:2) {
                            Text(verbatim:folder.name).foregroundStyle(Color.primary)
                            if before { Words("Already allowed").font(.footnote).foregroundStyle(Color.secondary) }
                        }
                        Spacer(minLength:0)
                    }.contentShape(Rectangle())
                }.disabled(before).accessibilityAddTraits(on ? .isSelected : [])
            }
        } header: { Words("Folders") } footer: {
            if lasting { Text("It can then also read chats that you add to the folder later" + (hasLinked ? ", and those of linked apps in it." : ".")) }
        }
    }

    /// `tapped`: on the line itself, not on Save.
    private func save(_ reach: Reach, _ picked: AssistantContext, tapped: Bool = false) {
        var given = AssistantContext()
        // Chats of linked apps that were chosen one by one stay, as long as all chats doesn't mean those.
        if reach == .all { given = AssistantContext(selected:lasting && !tapped ? rights.kept.chats : [],all:true,titles:true,excerpts:true) }
        else if reach == .chosen && picked.coversChats { given = picked }
        guard lasting else {
            session.once = given
            dismiss()
            return
        }
        // Only a tap on All chats, or one more folder, says something about the chats of linked apps. Save alone doesn't.
        let wider = given.all && (tapped || !profile.scope.all) || !given.folderIDs.subtracting(profile.scope.folderIDs).isEmpty
        Task {
            if let error = await session.allow(profile,given,wider:wider,core:core) { problem = error; return }
            if joined { session.once = AssistantContext() } // It was shown here together with the rest, so this choice replaces it.
            else if !given.all || AgentRights(core,profile.id).kept.linked == .yes { session.once = session.once.beyond(given) }
            dismiss()
        }
    }
}
