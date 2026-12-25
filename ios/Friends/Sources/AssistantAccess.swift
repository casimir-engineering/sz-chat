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
                    Words("Each agent has its own conversation, model and chats it can see.")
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
                } message: { _ in Text("What you wrote with this agent is deleted too. Your chats and folders stay.") }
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

    init(context: Binding<AssistantContext>, session: AssistantSession, profile: AssistantProfile, lasting: Bool) {
        _context = context
        self.session = session
        self.profile = profile
        _keep = State(initialValue:lasting)
        _draft = State(initialValue:lasting ? profile.scope : context.wrappedValue)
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
                    Picker("Can read",selection:$keep) {
                        Words("Next message").tag(false)
                        Words("Always").tag(true)
                    }.pickerStyle(.segmented)
                    Toggle(words:"All chats",isOn:$draft.all)
                    Toggle(words:"Chat titles",isOn:$draft.titles)
                    Toggle(words:"Latest previews",isOn:$draft.excerpts)
                    Toggle(words:"All folder names",isOn:$draft.folders)
                } footer: {
                    VStack(alignment:.leading,spacing:6) {
                        Words("Leave titles and previews off for anonymous chat labels. Folder names include membership for selected chats only.")
                        Text(keep ? "Chats that come later, or that you add to a folder later, are included too." :
                                "This applies to your next message only, on top of what the agent can always see.")
                    }
                }
                if let problem { Text(problem).foregroundStyle(.red) }
                if profile.scope.set {
                    Button(words:"Stop all access",role:.destructive) { save(AssistantContext()) }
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
                .alert(draft.set ? "Let \(profile.name) always read this?" : "Stop all access for \(profile.name)?",isPresented:$confirm) {
                    Button(draft.set ? "Allow" : "Stop access") { save(draft) }
                    Button("Cancel",role:.cancel) {}
                } message: {
                    Text(verbatim:[draft.accessDetails,!draft.set ? "" : "This goes to OpenRouter and the company behind the model with each message you write to this agent."]
                        .filter { !$0.isEmpty }.joined(separator:"\n\n"))
                }
        }
    }
}
