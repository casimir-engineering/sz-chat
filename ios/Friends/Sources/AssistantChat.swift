import SwiftUI

struct AssistantChat: View {
    /// Choosing chats: for the next message only, or for what the agent can always read.
    private struct Picking: Identifiable { let lasting: Bool; var id: Bool { lasting } }
    @EnvironmentObject private var core: Friends
    @Environment(\.accessibilityReduceMotion) private var reduced
    @Environment(\.dismiss) private var dismiss
    @ObservedObject var session: AssistantSession
    @ObservedObject private var router = Translation.shared
    @AppStorage("assistantTold") private var told = false
    @State private var settings = false
    @State private var choosing = false
    @State private var picking: Picking?
    @State private var clearing = false
    @State private var confirmUndo = false
    /// What was written waits here for the key it needs.
    @State private var unsent = false
    @State private var changesKey = false
    @State private var nextKey = ""
    @State private var opened = false
    @State private var looking: PreviewStart?
    @State private var attaching = false
    /// What the agent's model can take. Nil while that isn't known.
    @State private var takes: ModelTakes?
    @FocusState private var focused: Bool

    private let selected: Set<String>
    /// Opened to write something at once.
    private let writing: Bool
    /// The chat it was opened from. It may read that one for the next message, and no other that was chosen before.
    private let from: String?
    /// Opened to clear it. It still asks.
    private let clears: Bool

    init(session: AssistantSession, selected: Set<String> = [], writing: Bool = false, from: String? = nil, clears: Bool = false) {
        self.session = session
        self.from = from
        self.clears = clears
        self.selected = selected
        self.writing = writing
    }

    private var idle: Bool { !session.busy && !session.saving && session.active != nil }

    var body: some View {
        transcript
            .background(Wallpaper(chat:true).ignoresSafeArea())
            .safeAreaInset(edge:.bottom) { composer }
            .modifier(BarOnPhoto())
            .screen("Assistant",title:session.active?.name ?? "Assistant").navigationBarTitleDisplayMode(.inline)
            .scanButton()
            .toolbar {
                ToolbarItem(placement:.principal) {
                    Button { choosing = true } label: {
                        VStack(spacing:1) {
                            HStack(spacing:5) {
                                Text(verbatim:session.active?.name ?? "Assistant").font(.headline).lineLimit(1).modifier(FeedbackCover())
                                Image(systemName:"chevron.down").shown().font(.caption.bold())
                            }.foregroundStyle(Color.primary)
                            if session.busy { Words(session.pause == nil ? "Working…" : "Waiting for you").font(.caption).foregroundStyle(Color.secondary) }
                        }
                    }.accessibilityLabel("Switch agent").disabled(!idle)
                }
                ToolbarItem(placement:.topBarTrailing) {
                    Menu {
                        Button { choosing = true } label: { Label("Manage agents",systemImage:"person.2").shown() }
                        Button { pick(true) } label: { Label("What it can read",systemImage:"lock.shield").shown() }
                        Button { settings = true } label: { Label("Assistant settings", systemImage:"gearshape").shown() }
                        if core.canUndoAssistant {
                            Button { confirmUndo = true } label: { Label("Undo earlier assistant changes", systemImage:"arrow.uturn.backward").shown() }
                        }
                        Button(role:.destructive) { clearing = true } label: { Label("Clear chat", systemImage:"trash").shown() }
                    } label: { Image(systemName:"ellipsis.circle").shown() }.accessibilityLabel("Assistant menu").disabled(!idle)
                }
            }
            .coveredSheet(isPresented:$choosing) { AgentChooser(session:session) }
            .coveredSheet(isPresented:$settings,onDismiss:{
                if unsent && !session.key.isEmpty { send() }
                unsent = false
            }) { AssistantSettings(session:session) }
            .coveredSheet(item:$picking) { next in
                if let profile = session.active { ContextPicker(session:session,profile:profile,lasting:next.lasting,core:core) }
            }
            .fullScreenCover(item:$looking) { start in
                SendPreview(start:start,pictures:$session.pictures,words:$session.draft,title:session.active?.name ?? "Assistant",ready:idle && !empty && !waits) {
                    guard looking != nil else { return }
                    looking = nil
                    Task { await ScreenCover.settled(); send() }
                }.modifier(FeedbackCover())
            }
            .modifier(AssistantAttaching(session:session,open:$attaching))
            .task(id:"\(session.model) \(hasFiles)") {
                guard hasFiles else { return }
                let model = session.model, found = await RouterModels.shared.takes(model)
                if model == session.model { takes = found }
            }
            .navigationDestination(item:$session.page) { AgentPageView(page:$0) }
            .alert("Clear this chat?",isPresented:$clearing) {
                Button("Clear chat",role:.destructive) { session.clear(core:core) }
                Button("Cancel",role:.cancel) {}
            } message: { Text("What you and this agent wrote is deleted from this device.") }
            .alert("Undo earlier assistant changes?",isPresented:$confirmUndo) {
                Button("Undo all",role:.destructive) { core.undoAllAssistant { session.problem = $0 ?? "Assistant changes undone." } }
                Button("Cancel",role:.cancel) {}
            } message: { Text("This takes back what your agents changed before the last update of SZ Chat. Your own later changes stay.") }
            .alert("OpenRouter key",isPresented:$changesKey) {
                SecureField("OpenRouter key",text:$nextKey).textContentType(.oneTimeCode)
                Button("Cancel",role:.cancel) { nextKey = "" }
                Button("Save") {
                    let kept = router.keep(nextKey.trimmingCharacters(in:.whitespacesAndNewlines))
                    nextKey = ""
                    if kept { session.settled() } else { session.problem = "Couldn’t save the key. Try again." }
                }.disabled(!Translation.valid(nextKey.trimmingCharacters(in:.whitespacesAndNewlines)))
            } message: { Text("The assistant, translations and pictures you generate use its credit.") }
            .onAppear {
                session.shown = true
                guard !opened else { return }
                opened = true
                if session.key.isEmpty { router.readKey() }
                if let from { session.once = AssistantContext(selected:[from],titles:true,excerpts:true) }
                if !selected.isEmpty {
                    session.once.selected.formUnion(selected)
                    session.once.titles = true
                    session.once.excerpts = true
                }
                if clears { Task { try? await Task.sleep(for:.milliseconds(500)); if idle { clearing = true } } }
                if writing && !session.key.isEmpty && !session.busy { focused = true }
            }
            .onDisappear { session.shown = false }
            .onChange(of:session.pause?.id) { _,next in if next != nil { focused = false } }
            .onChange(of:"\(session.active?.id ?? "") \(core.vault == nil)",initial:true) { _,_ in session.restore(core:core) }
            .onChange(of:core.folderAccount) { _,_ in dismiss() }
            .task(id:core.pluginsRevision) { await session.loadOlder(core) }
    }

    private var transcript: some View {
        ScrollViewReader { proxy in
            ScrollView {
                VStack(spacing:7) {
                    if session.turns.isEmpty { welcome }
                    ForEach(session.turns) { turn in
                        if let count = turn.pictures { SentPictures(pictures:session.sent[turn.id] ?? [],count:count,away:session.away.contains(turn.id)) }
                        if turn.files != nil { SentFiles(files:session.attached(turn),takes:known) }
                        if turn.pictures == nil && turn.files == nil || !turn.text.isEmpty {
                            MessageBubble(item:["kind":"message", "direction":turn.outgoing ? "out":"in",
                                                "text":turn.text, "time_label":turn.time.formatted(date:.omitted,time:.shortened)])
                        }
                        ForEach(session.lines.filter { $0.after == turn.id }) { line in DoneRow(line:line) { session.undo(line) } }
                    }
                    if let pause = session.pause {
                        PauseCard(pause:pause).id(pause.id).transition(.opacity.combined(with:.offset(y:8)))
                    } else if session.busy {
                        HStack(spacing:8) {
                            ProgressView().controlSize(.small)
                            Words("Working…")
                        }.font(.subheadline).padding(10).background(.regularMaterial,in:Capsule()).frame(maxWidth:.infinity,alignment:.leading)
                    }
                    if let problem = session.problem { notice(problem) }
                    Color.clear.frame(height:1).id("latest")
                }.padding(10)
                    .animation(reduced ? nil : .easeOut(duration:0.2),value:scrollKey)
            }.scrollDismissesKeyboard(.interactively).defaultScrollAnchor(.bottom)
                .onChange(of:scrollKey, initial:true) { previous, next in
                    withAnimation(reduced || previous == next ? nil : .easeOut(duration:0.2)) { proxy.scrollTo("latest",anchor:.bottom) }
                }
        }
    }

    private var scrollKey: String {
        "\(session.turns.count).\(session.lines.count).\(session.busy).\(session.pause?.id.uuidString ?? "").\(session.once.coversChats || session.using.coversChats).\(session.problem ?? "")"
    }

    private var welcome: some View {
        VStack(alignment:.leading,spacing:10) {
            Text(verbatim:"Tell me what to do in SZ Chat: " + tasks + ". I ask you before anything reaches other people or can’t be undone.")
            if !told {
                Words("What you write and the pictures and files you add here go to OpenRouter and the company that runs the model, together with this conversation, the names of your folders and the chats you let me read. We ask them not to keep it.")
                    .font(.subheadline).foregroundStyle(.secondary)
                if can(.web) { Words("What I look up on the web goes to DuckDuckGo or Bing and to the pages I open.").font(.subheadline).foregroundStyle(.secondary) }
            }
            if session.active == nil { Button(words:"Reload agents") { session.refresh(core:core) } }
            else {
                if session.key.isEmpty { Button(words:"Set up OpenRouter") { settings = true }.buttonStyle(.borderedProminent) }
                if can(.read), reads.hasPrefix("Can’t") { Button(words:"Choose chats I can read") { pick(false) } }
            }
        }.fixedSize(horizontal:false,vertical:true).padding(14).background(.regularMaterial,in:RoundedRectangle(cornerRadius:18))
            .frame(maxWidth:.infinity,alignment:.leading)
    }

    private var tasks: String {
        var all = [String]()
        if can(.sort) { all.append("sort chats into folders") }
        all += can(.read) ? ["find a message","sum up a chat"] : ["find a chat"]
        if can(.web) { all.append("look something up on the web") }
        if can(.settings) { all.append("change a setting") }
        if can(.write) { all.append("write to a friend") }
        return all.count < 2 ? all.joined() : all.dropLast().joined(separator:", ") + " or " + all.last!
    }

    private func notice(_ error: String) -> some View {
        VStack(alignment:.leading,spacing:6) {
            Text(error)
            if session.refusedKey { Button(words:"Enter another key") { changesKey = true } }
        }.font(.callout).padding(10).background(.regularMaterial,in:RoundedRectangle(cornerRadius:14))
            .frame(maxWidth:.infinity,alignment:.leading)
    }

    private func can(_ ability: AgentAbility) -> Bool { session.active.map { AgentRights(core,$0.id).can(ability) } ?? true }

    /// Which chats it can read, or first the switch for that.
    private func pick(_ lasting: Bool) {
        if can(.read) { picking = Picking(lasting:lasting) } else { settings = true }
    }

    private var reads: String { session.active.map { AgentRights.reading(core,$0) } ?? "" }

    /// A single chat goes by its name.
    private func words(_ access: AssistantContext) -> String {
        guard !access.all, access.folderIDs.isEmpty, access.selected.count == 1,
              let chat = session.chats(core).first(where:{ access.selected.contains($0.id) }) else { return access.summary }
        return chat.title
    }

    private var composer: some View {
        let using = session.using.live(core), once = session.once.live(core)
        return VStack(spacing:7) {
            // What it can read, and for how long. A tap opens the page for exactly that.
            if session.active != nil, !reads.hasPrefix("Can’t") || !using.coversChats && !(can(.read) && once.coversChats) {
                row(reads) { pick(!reads.hasPrefix("Can’t")) }
            }
            if using.coversChats {
                let named = session.apart ? session.active.map { AgentRights(core,$0.id).summary(using,core) } : nil
                row("This message only: " + (named ?? words(using)),nil)
            } else if can(.read), once.coversChats {
                HStack(spacing:10) {
                    row("Next message only: " + words(once)) { pick(false) }
                    Button { session.once = AssistantContext() } label: { Image(systemName:"xmark.circle.fill").shown().foregroundStyle(Color.secondary) }
                        .accessibilityLabel("Don’t let it read these").disabled(!idle)
                }
            }
            if !session.pictures.isEmpty || !session.files.isEmpty || !session.reading.isEmpty {
                let shares = known.map { FileShare.of(session.files,$0) }
                ScrollView(.horizontal) {
                    HStack(spacing:6) {
                        ForEach(session.pictures) { picture in
                            FieldPicture(image:picture.small) { looking = PreviewStart(first:picture.id) } remove: { session.remove(picture) }
                        }
                        ForEach(Array(session.files.enumerated()),id:\.element.id) { place,file in
                            FileCard(name:file.name,note:shares?[place].note) { session.remove(file) }
                                .background(Color.secondary.opacity(0.15),in:RoundedRectangle(cornerRadius:11)).frame(maxWidth:270).fixedSize(horizontal:true,vertical:false)
                        }
                        if !session.reading.isEmpty { ProgressView().frame(width:44,height:72).accessibilityLabel("Reading") }
                    }.padding(.horizontal,8)
                }.scrollIndicators(.hidden).fixedSize(horizontal:false,vertical:true)
            }
            HStack(alignment:.bottom) {
                Button { focused = false; attaching = true } label: { Image(systemName:"paperclip").shown().font(.title2).padding(6) }
                    .accessibilityLabel("Attach photos or files").disabled(!idle)
                ChatMessageField(text:$session.draft,focused:$focused,paste:session.active == nil ? nil : { session.paste($0,core:core) },styles:false)
                if session.busy {
                    Button { session.stop() } label: { Image(systemName:"stop.circle.fill").shown().font(.largeTitle) }.accessibilityLabel("Stop")
                } else {
                    Button(action:send) { Image(systemName:"arrow.up.circle.fill").shown().font(.largeTitle) }
                        .disabled(!idle || empty || waits)
                        .accessibilityLabel("Send")
                }
            }
        }.padding(8).background(.bar)
    }

    private var empty: Bool { session.draft.trimmingCharacters(in:.whitespacesAndNewlines).isEmpty && session.pictures.isEmpty && session.files.isEmpty }
    private var hasFiles: Bool { !session.files.isEmpty || session.turns.contains { $0.files != nil } }
    private var known: ModelTakes? { takes?.model == session.model ? takes : nil }
    /// Something is still being read, or what goes along of it isn't known yet.
    private var waits: Bool { !session.reading.isEmpty || !session.files.isEmpty && known == nil }

    private func row(_ text: String, _ change: (() -> Void)?) -> some View {
        Button { change?() } label: {
            HStack(spacing:8) {
                Text(text).foregroundStyle(Color.secondary).lineLimit(2).multilineTextAlignment(.leading)
                Spacer(minLength:0)
                if change != nil { Words("Change") }
            }.contentShape(Rectangle())
        }.disabled(change == nil || !idle).padding(.horizontal,6).font(.subheadline)
    }

    private func send() {
        if session.key.isEmpty { router.readKey() }
        guard !session.key.isEmpty || !router.keyClosed else { session.problem = Translation.closed + " Try again."; return }
        guard !session.key.isEmpty else { focused = false; unsent = true; settings = true; return }
        let prompt = session.draft.trimmingCharacters(in:.whitespacesAndNewlines)
        guard idle, !empty, !waits else { return }
        guard prompt.count <= 8000 else { session.problem = "Use up to 8,000 characters."; return }
        guard !prompt.contains(session.key), !prompt.contains("sk-or-v1-"), !session.model.contains(session.key) else {
            session.problem = "Your message contains an OpenRouter key. Remove it before you send."
            return
        }
        guard core.folderBook != nil || !core.supportsFolders else { core.refreshFolders(); session.problem = "Your chats aren’t ready yet. Try again in a moment."; return }
        if !session.pictures.isEmpty, RouterModels.known(session.model)?.sees == false { session.problem = AssistantPictures.blind; return }
        told = true
        session.ask(prompt,core:core)
    }
}

/// The page the agent opened when it was done.
private struct AgentPageView: View {
    let page: AgentPage
    @EnvironmentObject private var core: Friends
    @Environment(\.dismiss) private var dismiss
    @State private var made: String?

    var body: some View {
        switch page.name {
        case "chat": if let chat = page.chat { Chat(id:chat) }
        case "folders": FolderManager()
        case "search": AssistantSearch(query:page.words)
        case "appearance": AppearancePane()
        case "devices": LinkedDevices()
        case "notifications": NotificationsSettings()
        case "mesh relay": RelaySettings()
        case "translation": TranslationSettings()
        case "storage": DataAndStorage()
        case "updates": AppUpdateSettings()
        case "add friends": AddFriend()
        case "new group":
            if let made { Chat(id:made) } else { NewGroup { made = $0 } }
        default: Profile()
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
    @State private var off = Set<String>()
    @State private var searches = false
    @State private var opened = false
    @State private var problem: String?
    @EnvironmentObject private var core: Friends
    var body: some View {
        NavigationStack {
            Form {
                Section {
                    TextField("Model",text:$model).textInputAutocapitalization(.never).autocorrectionDisabled().findable("Model")
                    NavigationLink(words:"Choose a model") { ModelPicker(model:$model) }
                } header: { Words("Model") } footer: {
                    Words("What you write to the assistant, the pictures and files you add and the chats you let it read go to OpenRouter and the company that runs the model.")
                }
                RouterKey()
                if let agent = session.active {
                    let reads = AgentRights.reading(core,agent,on:true)
                    AbilitySwitches(off:$off,searches:$searches,reads:reads.hasPrefix("Can’t") ? "" : reads)
                }
                if let problem { Text(problem).foregroundStyle(.red) }
            }.leadsToRow().screen("Assistant settings").navigationBarTitleDisplayMode(.inline)
                .onAppear {
                    // Not again on the way back from the list of models.
                    guard !opened else { return }
                    opened = true
                    model = session.model
                    if let agent = session.active {
                        let rights = AgentRights(core,agent.id)
                        off = rights.off
                        searches = rights.searches
                    }
                }
                .toolbar {
                    ToolbarItem(placement:.cancellationAction) { Button(words:"Cancel") { dismiss() } }
                    ToolbarItem(placement:.confirmationAction) {
                        Button(words:"Done") {
                            guard let profile = session.active else { dismiss(); return }
                            var rights = AgentRights(core,profile.id)
                            guard rights.off == off && rights.searches == searches || rights.set(off,searches:searches) else { problem = "Couldn’t save this. Try again."; return }
                            guard model != session.model else { dismiss(); return }
                            session.save(profile,name:profile.name,model:model,grant:profile.scope,core:core) { error in
                                if let error { problem = error } else { dismiss() }
                            }
                        }.disabled(session.saving || session.busy || !model.contains("/") || !session.key.isEmpty && model.contains(session.key))
                    }
                }
        }
    }
}
