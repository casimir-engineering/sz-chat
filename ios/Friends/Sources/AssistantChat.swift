import SwiftUI

struct AssistantChat: View {
    @EnvironmentObject private var core: Friends
    @Environment(\.accessibilityReduceMotion) private var reduced
    @Environment(\.dismiss) private var dismiss
    @ObservedObject var session: AssistantSession
    @ObservedObject private var router = Translation.shared
    @State private var prompt = ""
    @State private var context = AssistantContext()
    @State private var settings = false
    @State private var choosing = false
    @State private var picking = false
    @State private var clearing = false
    /// Whether that is about every message or only the next.
    @State private var lasting = false
    @State private var confirmDelete = false
    @State private var confirmUndo = false
    /// What was written waits here for the key it needs.
    @State private var unsent = false
    @State private var changesKey = false
    @State private var nextKey = ""
    @State private var shortcuts: [AssistantInstruction] = []
    @State private var applied = ""
    @State private var newGroup = false
    @State private var groupChat: String?
    @FocusState private var focused: Bool

    /// Opened to write something at once.
    private let writing: Bool

    init(session: AssistantSession, selected: Set<String> = [], writing: Bool = false) {
        self.session = session
        self.writing = writing
        _context = State(initialValue:AssistantContext(selected:selected))
    }

    var body: some View {
        transcript
            .background(Wallpaper(chat:true).ignoresSafeArea())
            .safeAreaInset(edge:.bottom) { composer }
            .screen("Assistant",title:session.active?.name ?? "Assistant").navigationBarTitleDisplayMode(.inline)
            .scanButton()
            .toolbar {
                ToolbarItem(placement:.principal) {
                    Button { choosing = true } label: {
                        HStack(spacing:5) {
                            Text(verbatim:session.active?.name ?? "Assistant").font(.headline).lineLimit(1).modifier(FeedbackCover())
                            Image(systemName:"chevron.down").shown().font(.caption.bold())
                        }.foregroundStyle(.primary)
                    }.accessibilityLabel("Switch agent").disabled(session.applying || session.saving)
                }
                ToolbarItem(placement:.topBarTrailing) {
                    Menu {
                        Button { choosing = true } label: { Label("Manage agents",systemImage:"person.2").shown() }
                        Button { lasting = true; picking = true } label: { Label("Chat access",systemImage:"lock.shield").shown() }
                        Button { settings = true } label: { Label("Assistant settings", systemImage:"gearshape").shown() }
                        if core.canUndoAssistant {
                            Button { confirmUndo = true } label: { Label("Undo all assistant changes", systemImage:"arrow.uturn.backward").shown() }
                        }
                        Button(role:.destructive) { clearing = true } label: { Label("Clear chat", systemImage:"trash").shown() }
                    } label: { Image(systemName:"ellipsis.circle").shown() }.accessibilityLabel("Assistant menu").disabled(session.applying)
                }
            }
            .coveredSheet(isPresented:$choosing) { AgentChooser(session:session) }
            .coveredSheet(isPresented:$settings,onDismiss:{
                if unsent && !session.key.isEmpty { send() }
                unsent = false
            }) { AssistantSettings(session:session) }
            .coveredSheet(isPresented:$picking) { [lasting] in
                if let profile = session.active { ContextPicker(context:$context,session:session,profile:profile,lasting:lasting) }
            }
            .coveredSheet(isPresented:$newGroup) { NewGroup { groupChat = $0 } }
            .navigationDestination(item:$groupChat) { Chat(id:$0) }
            .alert("Clear this chat?",isPresented:$clearing) {
                Button("Clear chat",role:.destructive) {
                    session.clear(core:core)
                    context = AssistantContext()
                    prompt = ""
                    applied = ""
                    shortcuts = []
                }
                Button("Cancel",role:.cancel) {}
            } message: { Text("What you and this agent wrote is deleted from this device.") }
            .alert("Delete the listed folders?",isPresented:$confirmDelete) {
                Button("Apply and delete folders",role:.destructive) { apply() }
                Button("Cancel",role:.cancel) {}
            } message: { Text("Chats stay in place.") }
            .alert("Undo all assistant changes?",isPresented:$confirmUndo) {
                Button("Undo all changes",role:.destructive) {
                    core.undoAllAssistant { error in
                        if let error { session.problem = error }
                        else { shortcuts = []; applied = "Changes undone" }
                    }
                }
                Button("Cancel",role:.cancel) {}
            } message: { Text("Restores folders, drafts and settings. Later manual edits stay in place.") }
            .onChange(of:session.epoch) { _,_ in
                context = AssistantContext()
                applied = ""
                prompt = ""
                shortcuts = []
                settings = false
                picking = false
                choosing = false
            }
            .onChange(of:session.returned) { _,text in
                guard let text else { return }
                if prompt.isEmpty { prompt = text }
                session.returned = nil
            }
            .alert("OpenRouter key",isPresented:$changesKey) {
                SecureField("OpenRouter key",text:$nextKey)
                Button("Cancel",role:.cancel) { nextKey = "" }
                Button("Save") {
                    let kept = router.keep(nextKey.trimmingCharacters(in:.whitespacesAndNewlines))
                    nextKey = ""
                    if kept { session.resetPlan() } else { session.problem = "Couldn’t save the key. Try again." }
                }.disabled(!Translation.valid(nextKey.trimmingCharacters(in:.whitespacesAndNewlines)))
            } message: { Text("The assistant, translations and pictures you generate use its credit.") }
            .onAppear {
                if session.key.isEmpty { router.readKey() }
                if writing && !session.key.isEmpty { focused = true }
            }
            .onChange(of:"\(session.active?.id ?? "") \(core.vault == nil)",initial:true) { _,_ in session.restore(core:core) }
            .onChange(of:core.folderAccount) { _,_ in dismiss() }
    }

    private var transcript: some View {
        ScrollViewReader { proxy in
            ScrollView {
                VStack(spacing:7) {
                    if session.turns.isEmpty {
                        MessageBubble(item:["kind":"message", "direction":"in",
                                            "text":"Ask a question or organize your chats. What you write here goes to OpenRouter and the company behind the model. Use the paperclip to share chats too."])
                        if session.active == nil {
                            Button(words:"Reload agents") { session.refresh(core:core) }
                        } else if session.key.isEmpty {
                            Button(words:"Set up OpenRouter") { settings = true }.buttonStyle(.borderedProminent)
                        }
                    }
                    ForEach(session.turns) { turn in
                        MessageBubble(item:["kind":"message", "direction":turn.outgoing ? "out":"in",
                                            "text":turn.text, "time_label":turn.time.formatted(date:.omitted,time:.shortened)])
                    }
                    if session.busy && !session.applying {
                        HStack(spacing:8) {
                            ProgressView().controlSize(.small)
                            Words("Thinking…")
                            Button(words:"Stop") { session.dismiss() }
                        }.font(.subheadline).padding(10).background(.regularMaterial,in:Capsule())
                    }
                    if let plan = session.plan {
                        review(plan).transition(.opacity.combined(with:.offset(y:8)))
                    }
                    if let problem = session.problem { notice(problem) }
                    if !applied.isEmpty || !shortcuts.isEmpty {
                        VStack(alignment:.leading,spacing:10) {
                            if !applied.isEmpty { Label(applied,systemImage:"checkmark.circle.fill").font(.headline) }
                            ForEach(shortcuts) { item in
                                if item.control == .newGroup {
                                    Button(item.review) { newGroup = true }
                                } else {
                                    NavigationLink { destination(item) } label: {
                                        Label(item.review, systemImage:"arrow.right.circle")
                                    }
                                }
                            }
                            if core.canUndoAssistant { Button(words:"Undo all assistant changes") { confirmUndo = true } }
                        }.padding(12).background(.regularMaterial,in:RoundedRectangle(cornerRadius:16))
                    }
                    Color.clear.frame(height:1).id("latest")
                }.padding(10)
                    .animation(reduced ? nil : .easeOut(duration:0.2),value:scrollKey)
            }.scrollDismissesKeyboard(.interactively)
                .onChange(of:scrollKey, initial:true) { previous, next in
                    withAnimation(reduced || previous == next ? nil : .easeOut(duration:0.2)) {
                        proxy.scrollTo(session.plan == nil ? "latest" : "review",anchor:session.plan == nil ? .bottom : .top)
                    }
                }
        }
    }

    private var scrollKey: String {
        "\(session.turns.count).\(session.busy).\(session.plan?.id.uuidString ?? "").\(session.problem ?? "").\(applied)"
    }

    private func notice(_ error: String) -> some View {
        VStack(alignment:.leading,spacing:6) {
            Text(error)
            if session.refusedKey { Button(words:"Enter another key") { changesKey = true } }
        }.font(.callout).padding(10).background(.regularMaterial,in:RoundedRectangle(cornerRadius:14))
    }

    private func review(_ plan: AssistantPlan) -> some View {
        VStack(alignment:.leading,spacing:10) {
            Label("Needs your input",systemImage:"checklist").shown().font(.headline)
            ForEach(plan.review.indices,id:\.self) { index in
                Text(verbatim:plan.review[index]).fixedSize(horizontal:false,vertical:true)
            }
            HStack {
                Button(words:"Apply") {
                    if plan.deletes { confirmDelete = true } else { apply() }
                }.buttonStyle(.borderedProminent)
                Button(words:"Dismiss") { session.dismiss() }.buttonStyle(.bordered)
            }.disabled(core.editingFolders || session.busy)
        }.frame(maxWidth:.infinity,alignment:.leading).padding(14)
            .background(.regularMaterial,in:RoundedRectangle(cornerRadius:18)).id("review")
    }

    private func apply() {
        guard let plan = session.plan else { return }
        session.apply(plan,core:core) { items in
            shortcuts = items
            applied = plan.actions.isEmpty && items.count == plan.instructions.count ? "Ready to open" : "Changes applied"
        }
    }

    @ViewBuilder private func destination(_ action: AssistantInstruction) -> some View {
        switch action.control {
        case .settings: Profile()
        case .profile: OwnProfile()
        case .appearance: AppearancePane()
        case .updates: AppUpdateSettings()
        case .notifications: NotificationsSettings()
        case .devices: LinkedDevices()
        case .relay: RelaySettings()
        case .folders: FolderManager()
        case .addFriend: AddFriend()
        case .chat,.call:
            if let id = action.ids.first, core.choices.contains(where:{ $0.id == id }) { Chat(id:id) }
            else { Words("This chat is unavailable.") }
        case .search: AssistantSearch(query:action.value)
        default: EmptyView()
        }
    }

    private var composer: some View {
        VStack(spacing:5) {
            if let grant = session.active?.scope, grant.set {
                Button { lasting = true; picking = true } label: {
                    HStack(spacing:6) {
                        Text("Can read: " + grant.summary).foregroundStyle(Color.secondary).lineLimit(1)
                        Words("Change")
                        Spacer(minLength:0)
                    }
                }.padding(.horizontal,6).font(.subheadline)
            }
            if context.set {
                HStack {
                    Button { lasting = false; picking = true } label: {
                        Label("With this message: " + context.summary,systemImage:"bubble.left.and.bubble.right").lineLimit(1)
                    }
                    Spacer()
                    Button { context = AssistantContext() } label: { Image(systemName:"xmark.circle.fill").shown() }
                        .accessibilityLabel("Clear attachments")
                }.padding(.horizontal,6).font(.subheadline)
            }
            HStack(alignment:.bottom) {
                Button { lasting = false; picking = true } label: { Image(systemName:"paperclip").shown().font(.title2).padding(6) }
                    .accessibilityLabel("Choose chats").disabled(session.applying || session.active == nil || session.saving)
                ChatMessageField(text:$prompt,focused:$focused)
                Button(action:send) { Image(systemName:"arrow.up.circle.fill").shown().font(.largeTitle) }
                    .disabled(prompt.trimmingCharacters(in:.whitespacesAndNewlines).isEmpty || session.busy || session.plan != nil)
                    .accessibilityLabel("Send")
            }
        }.padding(8).background(.bar)
    }

    private func send() {
        if session.key.isEmpty { router.readKey() }
        guard !session.key.isEmpty || !router.keyClosed else { session.problem = Translation.closed + " Try again."; return }
        guard !session.key.isEmpty else { focused = false; unsent = true; settings = true; return }
        guard !prompt.contains(session.key), !session.model.contains(session.key) else {
            session.problem = "Remove your API key from the message or model name."
            return
        }
        let controls = AssistantControl.allCases.filter {
            switch $0 {
            case .relay: return core.supportsMesh
            case .call: return core.supportsCalls
            case .newGroup: return core.supportsGroups
            default: return true
            }
        }
        guard let profile = session.active, let book = core.folderBook else { core.refreshFolders(); session.refresh(core:core); return }
        let choices = core.agentChoices
        let ids = profile.scope.resolved(in:book,choices:choices).union(context.resolved(in:book,choices:choices))
        guard ids.count <= 2000 else {
            session.problem = "Over 2,000 chats. Choose fewer chats or folders."
            return
        }
        guard let request = AssistantRequest(prompt:prompt,agent:profile,account:core.folderAccount,book:book,once:context,
                                             choices:choices,history:session.turns,options:controls) else {
            session.problem = "Check your chats, model and message length."
            core.refreshFolders()
            return
        }
        session.send(request,core:core)
        if session.busy && !session.applying {
            applied = ""
            shortcuts = []
            prompt = ""
            context = AssistantContext()
        }
    }
}

private struct AssistantSearch: View {
    let query: String
    @StateObject private var model = HistorySearchModel()
    @EnvironmentObject private var core: Friends
    var body: some View {
        List { HistoryResults(model:model) }
            .task { await model.update(query,in:nil,core:core) }
            .screen("Messages").navigationBarTitleDisplayMode(.inline)
            .scanButton()
    }
}

struct AssistantSettings: View {
    @ObservedObject var session: AssistantSession
    @Environment(\.dismiss) private var dismiss
    @State private var model = ""
    @State private var opened = false
    @State private var problem: String?
    @EnvironmentObject private var core: Friends
    var body: some View {
        NavigationStack {
            Form {
                Section {
                    TextField("Model",text:$model).textInputAutocapitalization(.never).autocorrectionDisabled()
                    NavigationLink(words:"Choose a model") { ModelPicker(model:$model) }
                } header: { Words("Model") } footer: {
                    Words("What you write to the assistant, and the chats you share with it, go to OpenRouter and the company behind the model.")
                }
                RouterKey()
                if let problem { Text(problem).foregroundStyle(.red) }
            }.screen("Assistant settings").navigationBarTitleDisplayMode(.inline)
                .onAppear {
                    // Not again on the way back from the list of models.
                    guard !opened else { return }
                    opened = true
                    model = session.model
                }
                .toolbar {
                    ToolbarItem(placement:.cancellationAction) { Button(words:"Cancel") { dismiss() } }
                    ToolbarItem(placement:.confirmationAction) {
                        Button(words:"Done") {
                            guard model != session.model, let profile = session.active else { dismiss(); return }
                            session.save(profile,name:profile.name,model:model,grant:profile.scope,core:core) { error in
                                if let error { problem = error } else { dismiss() }
                            }
                        }.disabled(session.saving || session.busy || !model.contains("/") || !session.key.isEmpty && model.contains(session.key))
                    }
                }
        }
    }
}
