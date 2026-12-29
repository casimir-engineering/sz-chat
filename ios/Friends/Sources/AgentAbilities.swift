import SwiftUI

/// What the person can turn off for an agent. A tool belongs to the one that the table names in `switch`; those without it
/// are always there. All are on until the person turns one off.
enum AgentAbility: String, CaseIterable, Identifiable {
    case read, write, sort, web, settings
    var id: String { rawValue }

    var title: StaticString {
        switch self {
        case .read: "Read chats you choose"
        case .write: "Write and change messages"
        case .sort: "Folders and pictures"
        case .web: "Look things up on the web"
        case .settings: "Change settings of the app"
        }
    }
    var note: StaticString? {
        switch self {
        case .read: "None until you choose them."
        case .write: "Also delete messages and chats, call, and block or remove friends. It asks you first."
        case .sort: "Also pin, mute, archive and mark chats as read."
        case .web: "What it searches for goes to DuckDuckGo or Bing."
        case .settings: nil
        }
    }
    /// For the model.
    var told: String {
        switch self {
        case .read: "reading chats"
        case .write: "writing, changing and deleting messages, calls, and blocking or removing friends"
        case .sort: "changing folders and pictures, and pinning, muting, archiving chats or marking them as read"
        case .web: "the web"
        case .settings: "changing settings of the app"
        }
    }
}

extension AgentRights {
    func can(_ ability: AgentAbility) -> Bool { !off.contains(ability.rawValue) }

    /// What the model has to know about what is off.
    var situation: String {
        let gone = AgentAbility.allCases.filter { !can($0) }
        return gone.isEmpty ? "" : " The person turned off for you: \(gone.map(\.told).joined(separator:"; ")). This counts more than what is said above about "
            + "what you can do. If a task needs that, say that they can turn it on in Assistant settings."
    }
}

extension ToolBox {
    /// Without the tools of what is off.
    func without(_ off: Set<String>) -> ToolBox {
        guard !off.isEmpty else { return self }
        var box = self
        box.tools = tools.filter { !off.contains($0.ability) }.map { off.contains(AgentAbility.web.rawValue) ? $0.withoutWeb : $0 }
        box.groups = [:]
        for (name,about) in groups {
            let left = box.tools.filter { $0.group == name }
            if left.isEmpty { continue }
            // What is said about the whole group would promise too much.
            box.groups[name] = left.count == tools.filter({ $0.group == name }).count ? about : left.map(\.name).joined(separator:", ")
        }
        if box.groups.isEmpty { box.tools.removeAll { $0.name == "more_tools" } }
        return box
    }
}

/// The switches. `searches`: it may search without asking. `reads`: which chats it can read now, if there are any.
struct AbilitySwitches: View {
    @Binding var off: Set<String>
    @Binding var searches: Bool
    var reads = ""

    var body: some View {
        Section(words:"What it can do") {
            ForEach(AgentAbility.allCases) { ability in
                VStack(alignment:.leading,spacing:3) {
                    Toggle(words:ability.title,isOn:Binding(get:{ !off.contains(ability.rawValue) },set:{ on in
                        if on { off.remove(ability.rawValue) } else { off.insert(ability.rawValue) }
                    }))
                    Group {
                        if ability == .read && !reads.isEmpty { if !off.contains(ability.rawValue) { Text(verbatim:reads) } }
                        else if let note = ability.note { Words(note) }
                    }.font(.footnote).foregroundStyle(.secondary)
                }
                .findable("What it can do",first:ability == AgentAbility.allCases.first).findable("\(ability.title)")
                if ability == .web && searches && !off.contains(ability.rawValue) {
                    HStack {
                        Words("Allowed without asking you: search the web")
                        Spacer(minLength:8)
                        Button(words:"Ask me again") { searches = false }.buttonStyle(.borderless)
                    }.font(.subheadline)
                }
            }
        }
    }
}

/// A new agent: its name and what it can do.
struct NewAgent: View {
    @ObservedObject var session: AssistantSession
    let done: () -> Void
    @EnvironmentObject private var core: Friends
    @Environment(\.dismiss) private var dismiss
    @State private var name = ""
    @State private var off = Set<String>()
    @State private var problem: String?
    /// The agent is there already, only its switches couldn't be saved.
    @State private var made: String?
    @FocusState private var focused: Bool

    private var fits: Bool { (1...48).contains(name.trimmingCharacters(in:.whitespacesAndNewlines).unicodeScalars.count) }

    var body: some View {
        NavigationStack {
            Form {
                if let problem { Text(problem).foregroundStyle(.red) }
                Section { TextField("Name",text:$name).focused($focused).disabled(made != nil) }
                AbilitySwitches(off:$off,searches:.constant(false))
            }.disabled(session.saving)
                .screen("New agent").navigationBarTitleDisplayMode(.inline)
                .onAppear { focused = true }
                .toolbar {
                    ToolbarItem(placement:.cancellationAction) { Button(words:"Cancel") { dismiss() } }
                    ToolbarItem(placement:.confirmationAction) { Button(words:"Create",action:create).disabled(session.saving || !fits) }
                }
        }
    }

    private func create() {
        if let made { keep(made); return }
        let before = Set(session.agents.map(\.id))
        session.save(nil,name:name,model:AssistantSession.defaultModel,grant:AssistantContext(),core:core) { error in
            if let error { problem = error; return }
            guard let new = session.agents.first(where:{ !before.contains($0.id) }) else { done(); return }
            keep(new.id)
        }
    }

    private func keep(_ agent: String) {
        var rights = AgentRights(core,agent)
        if rights.set(off) { done(); return }
        made = agent
        problem = "The agent is there, but what you turned off is still on. Tap Create to try again."
    }
}
