import SwiftUI

// The search on the page Settings: results from the first letter, each with the pages above it. A tap opens the page at the row
// and marks it for a moment. What can be found is in SettingsTable.swift.

/// The row a result leads to. Its page gets it in the environment, and rows with `findable` know themselves by their title.
final class FoundRow: ObservableObject {
    let title: String
    /// It is on the screen.
    fileprivate(set) var here = false
    @Published fileprivate(set) var lit = false
    init(_ title: String) { self.title = title }
}

private struct FoundRowKey: EnvironmentKey { static let defaultValue: FoundRow? = nil }

extension EnvironmentValues {
    var foundRow: FoundRow? {
        get { self[FoundRowKey.self] }
        set { self[FoundRowKey.self] = newValue }
    }
}

extension View {
    /// The row a result of the search can lead to, by the title it has in SettingsTable. `first` is false for the further rows
    /// of a section that is found as a whole.
    func findable(_ title: String, first: Bool = true) -> some View { modifier(Findable(title:title,first:first)) }

    /// For a button that has no row of its own.
    func markable(_ title: String) -> some View { modifier(Markable(title:title)) }

    /// For the list of a page: goes to the row the search led to, and marks it.
    func leadsToRow() -> some View { modifier(LeadsToRow()) }
}

private struct Findable: ViewModifier {
    let title: String
    let first: Bool
    @Environment(\.foundRow) private var row

    func body(content: Content) -> some View {
        if let row, row.title == title {
            if first { content.id(title).onAppear { row.here = true }.listRowBackground(Mark(row:row)) }
            else { content.listRowBackground(Mark(row:row)) }
        } else { content }
    }

    private struct Mark: View {
        @ObservedObject var row: FoundRow
        var body: some View { Color(uiColor:.secondarySystemGroupedBackground).overlay(Color.accentColor.opacity(row.lit ? 0.2 : 0)) }
    }
}

private struct Markable: ViewModifier {
    let title: String
    @Environment(\.foundRow) private var row

    func body(content: Content) -> some View {
        if let row, row.title == title { content.overlay { Mark(row:row) }.onAppear { row.here = true } } else { content }
    }

    private struct Mark: View {
        @ObservedObject var row: FoundRow
        var body: some View { RoundedRectangle(cornerRadius:16).fill(Color.primary.opacity(row.lit ? 0.25 : 0)).allowsHitTesting(false) }
    }
}

private struct LeadsToRow: ViewModifier {
    @Environment(\.foundRow) private var row
    @State private var done = false

    func body(content: Content) -> some View {
        if let row {
            ScrollViewReader { proxy in
                content.task {
                    guard !done else { return }
                    // Some rows come a moment later. After five seconds nobody waits for them any more.
                    for _ in 0..<100 {
                        proxy.scrollTo(row.title,anchor:.center)
                        if row.here { break }
                        guard (try? await Task.sleep(for:.milliseconds(50))) != nil else { return }
                    }
                    done = true
                    guard row.here else { return }
                    await Task.yield()
                    proxy.scrollTo(row.title,anchor:.center)
                    // The page slides in first.
                    try? await Task.sleep(for:.milliseconds(400))
                    withAnimation(.easeOut(duration:0.15)) { row.lit = true }
                    try? await Task.sleep(for:.milliseconds(1_250))
                    withAnimation(.easeOut(duration:0.4)) { row.lit = false }
                }
            }
        } else { content }
    }
}

/// A result that was tapped.
struct FoundPlace: Hashable, Identifiable {
    let place: SettingsPlace
    let row: String?
    let id = UUID()
}

struct FoundPage: View {
    let found: FoundPlace
    @State private var row: FoundRow?

    init(_ found: FoundPlace) {
        self.found = found
        _row = State(initialValue:found.row.map(FoundRow.init))
    }

    var body: some View { page.environment(\.foundRow,row) }

    @ViewBuilder private var page: some View {
        let session = Friends.shared.assistant
        switch found.place {
        case .settings: Profile(searches:false)
        case .profile: OwnProfile()
        case .devices: LinkedDevices()
        case .folders: FolderManager()
        case .apps: LinkedApps()
        case .assistant: AssistantChat(session:session,clears:found.row != nil)
        case .appearance: AppearancePane()
        case .background: ChatBackgroundPage()
        case .updates: AppUpdateSettings()
        case .translation: TranslationSettings()
        case .notifications: NotificationsSettings()
        case .privacy: FriendsPrivacy()
        case .storage: DataAndStorage()
        case .arriving: ArrivingFiles()
        case .relays: RelaySettings()
        case .licenses: Licenses()
        case .agents: AgentChooser(session:session)
        case .reading: if let agent = session.active { ContextPicker(session:session,profile:agent,lasting:true,core:.shared) }
        case .assistantSettings: AssistantSettings(session:session)
        }
    }
}

struct SettingsResults: View {
    let words: String
    let open: (FoundPlace) -> Void
    @EnvironmentObject private var core: Friends
    @ObservedObject var session: AssistantSession
    @ObservedObject var storage: StorageUse
    @ObservedObject private var translation = Translation.shared
    @ObservedObject private var updates = AppUpdates.shared
    @ObservedObject private var permissions = Permissions.shared
    @AppStorage("appearance") private var mode = Appearance.system
    @AppStorage(ChatBackground.key) private var background = ""

    var body: some View {
        let found = SettingsEntry.find(words,in:settingsTable(core,session:session,storage:storage,translation:translation,updates:updates,
                                                              permissions:permissions,mode:mode,photo:ChatBackground.isPhoto(background)))
        ScrollViewReader { proxy in
            List {
                if found.isEmpty { NothingFound() }
                ForEach(found) { one in
                    Button { open(FoundPlace(place:one.place,row:one.row)) } label: {
                        HStack(spacing:16) {
                            Image(systemName:one.place.sign).shown().foregroundStyle(.tint).frame(minWidth:28)
                            VStack(alignment:.leading,spacing:3) {
                                Text(marked(one.title)).foregroundStyle(Color.primary).shown()
                                if !one.path.isEmpty {
                                    Text(verbatim:one.path.joined(separator:" › ")).font(.footnote).foregroundStyle(Color.secondary).shown()
                                }
                            }
                        }
                    }
                }
            }
            .scrollDismissesKeyboard(.immediately)
            .onChange(of:words) { _,_ in if let first = found.first { proxy.scrollTo(first.id,anchor:.top) } }
        }
    }

    /// The letters that were typed in the accent color.
    private func marked(_ title: String) -> AttributedString {
        var text = AttributedString(title)
        for word in SettingsEntry.typed(words) {
            var before: Character = " "
            for at in title.indices {
                defer { before = title[at] }
                guard !before.isLetter && !before.isNumber, PickMatch.fold(String(title[at...])).hasPrefix(word) else { continue }
                let start = title.distance(from:title.startIndex,to:at)
                let from = text.index(text.startIndex,offsetByCharacters:start)
                text[from..<text.index(from,offsetByCharacters:min(word.count,title.count - start))].foregroundColor = .accentColor
            }
        }
        return text
    }
}
