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
                                    Text(agent.scope.set ? agent.scope.summary : "No ongoing access")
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
                    Words("Switching clears the current conversation, key and temporary access. Each agent keeps its own model and ongoing access.")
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
                } message: { _ in Text("This removes the agent and its access. Your chats and folders stay intact.") }
        }
    }
}

struct ContextPicker: View {
    @Binding var context: AssistantContext
    @ObservedObject var session: AssistantSession
    let profile: AssistantProfile
    @EnvironmentObject private var core: Friends
    @Environment(\.dismiss) private var dismiss
    @State private var keep: Bool
    @State private var draft: AssistantContext
    @State private var problem: String?
    @State private var confirm = false
    @State private var folderQuery = ""

    init(context: Binding<AssistantContext>, session: AssistantSession, profile: AssistantProfile) {
        _context = context
        self.session = session
        self.profile = profile
        let durable = profile.scope.set && !context.wrappedValue.set
        _keep = State(initialValue:durable)
        _draft = State(initialValue:durable ? profile.scope : context.wrappedValue)
    }

    private var choices: [ChatChoice] { core.agentChoices }

    private func save(_ scope: AssistantContext) {
        session.save(profile,name:profile.name,model:profile.model,grant:scope,core:core) { error in
            if let error { problem = error } else { context = AssistantContext(); dismiss() }
        }
    }

    var body: some View {
        NavigationStack {
            List {
                Section {
                    Picker("Access duration",selection:$keep) {
                        Words("Next prompt").tag(false)
                        Words("Until revoked").tag(true)
                    }.pickerStyle(.segmented)
                    Toggle(words:"All chats",isOn:$draft.all)
                    Toggle(words:"Chat titles",isOn:$draft.titles)
                    Toggle(words:"Latest previews",isOn:$draft.excerpts)
                    Toggle(words:"All folder names",isOn:$draft.folders)
                    if !keep && !session.turns.isEmpty { Toggle(words:"Last 12 messages in this chat",isOn:$draft.history) }
                } footer: {
                    VStack(alignment:.leading,spacing:6) {
                        Words("Leave titles and previews off for anonymous chat labels. Folder names include membership for selected chats only.")
                        Text(keep ? "All chats and folders include future matches. Saving clears your key and conversation." :
                                "Next prompt adds to ongoing access once. You’ll review the data before sending.")
                    }
                }
                if let problem { Text(problem).foregroundStyle(.red) }
                if profile.scope.set {
                    Button(words:"Revoke ongoing access",role:.destructive) { save(AssistantContext()) }
                }
                if !draft.all {
                    if let book = core.folderBook, !book.folders.isEmpty {
                        Section(words:"Folders") {
                            let shown = book.folders.filter { PickMatch.matches(folderQuery,$0.name) }
                            PickSearch(query:$folderQuery,count:book.folders.count,prompt:"Search folders")
                            if shown.isEmpty { NothingFound() }
                            ForEach(shown) { folder in
                                Button {
                                    if !draft.folderIDs.insert(folder.id).inserted { draft.folderIDs.remove(folder.id) }
                                } label: {
                                    HStack {
                                        Image(systemName:"folder").shown()
                                        Text(verbatim:folder.name).foregroundStyle(.primary)
                                        Spacer()
                                        if draft.folderIDs.contains(folder.id) { Image(systemName:"checkmark").shown() }
                                    }
                                }.accessibilityAddTraits(draft.folderIDs.contains(folder.id) ? .isSelected : [])
                            }
                        }
                    }
                    ChatSelectionRows(choices:choices,selected:$draft.selected)
                }
            }.disabled(session.saving)
                .screen("Agent access",title:profile.name + " access").navigationBarTitleDisplayMode(.inline)
                .onChange(of:keep) { _,persistent in draft = persistent ? profile.scope : context }
                .toolbar {
                    ToolbarItem(placement:.cancellationAction) { Button(words:"Cancel") { dismiss() } }
                    ToolbarItem(placement:.confirmationAction) {
                        Button(keep ? "Save" : "Done") {
                            if keep { confirm = true }
                            else { context = draft; dismiss() }
                        }.disabled(session.saving)
                    }
                }
                .alert(draft.set ? "Allow \(profile.name) until revoked?" : "Revoke access for \(profile.name)?",isPresented:$confirm) {
                    Button(draft.set ? "Save access" : "Revoke") { save(draft) }
                    Button("Cancel",role:.cancel) {}
                } message: {
                    Text(verbatim:[draft.accessDetails,"This clears your key and conversation. You’ll review every request."]
                        .filter { !$0.isEmpty }.joined(separator:"\n\n"))
                }
        }
    }
}
