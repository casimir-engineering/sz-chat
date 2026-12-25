import Foundation

// Many folders and chats put in order in one go: worked out first, shown to the person as a whole, then done and undone as one.

/// One folder of a plan, as the model gives it. `parent`: the folder it goes into.
struct PlannedFolder {
    let name: String
    let parent: String?
    let chats: [String]

    /// With the references of the chats as they are. Nil if it isn’t a plan.
    static func read(_ raw: Any) throws -> [PlannedFolder]? {
        let list = raw as? [Any] ?? (raw as? String).flatMap { try? JSONSerialization.jsonObject(with:Data($0.utf8)) as? [Any] }
        return try list?.map { one in
            guard let row = one as? JSON else { throw ToolFailure("Each folder of the plan is an object with name, in and chats.") }
            if let odd = row.keys.first(where:{ !["name","in","chats"].contains($0) }) {
                throw ToolFailure("A folder of the plan has no field \(odd). It has: name, in, chats.")
            }
            guard let name = row.text("name").line.nonempty else { throw ToolFailure("A folder of the plan has no name.") }
            let chats = row["chats"].flatMap { $0 is NSNull ? nil : $0 }
            guard let held = chats == nil ? [] : chats as? [Any] else { throw ToolFailure("chats must be a list of references.") }
            return PlannedFolder(name:name,parent:row.text("in").line.nonempty,chats:try held.map {
                guard let text = $0 as? String else { throw ToolFailure("chats must hold references.") }
                return text
            })
        }
    }
}

/// A line of the plan on the card. `chats`: the names of those that come in.
struct PlanRow {
    let depth: Int
    let name: String
    let new: Bool
    let chats: [String]
}

@MainActor final class FolderPlan {
    /// `folder` is nil for one that is made. `parent`: a name in this plan or of a folder that is there.
    struct Step {
        let name: String
        let folder: ChatFolder?
        let parent: String?
        let moves: Bool
        let add: [String]
    }

    private let base: FolderBook
    let steps: [Step]
    /// What leaves folders that are there: folder to chats.
    let leave: [String: Set<String>]
    /// The folders it made, by name.
    private var created = [String: String]()
    /// The folders it has made so far.
    var newFolders: Set<String> { Set(created.values) }

    private static func key(_ name: String) -> String { name.trimmingCharacters(in:.whitespaces).lowercased() }
    private func key(_ name: String) -> String { Self.key(name) }

    init(_ base: FolderBook, _ given: [PlannedFolder], take: Bool, find: (String) throws -> ChatFolder) throws {
        self.base = base
        let key = Self.key
        guard (1...200).contains(given.count) else { throw ToolFailure("Give 1 to 200 folders.") }
        var planned = [String: PlannedFolder]()
        for one in given {
            if planned[key(one.name)] != nil {
                throw ToolFailure("The folder \(one.name) is in the plan twice. Every name can be there only once, also in different folders. Choose names such as “\(one.name) (\(one.parent ?? "other"))”.")
            }
            planned[key(one.name)] = one
        }
        func there(_ name: String) -> ChatFolder? { base.folders.first { key($0.name) == key(name) } }
        var parents = [String: String]()
        for one in given {
            if let wanted = one.parent { parents[key(one.name)] = try planned[key(wanted)]?.name ?? there(wanted)?.name ?? find(wanted).name }
        }
        if !parents.isEmpty && !base.nested { throw ToolFailure("Folders can’t be inside folders here yet. Give a plan without in.") }
        /// The one above, by the plan or as it is now.
        func above(_ name: String) -> String? { parents[key(name)] ?? base.folder(there(name)?.parent)?.name }
        func depth(_ name: String) throws -> Int {
            var at = above(name), steps = 0
            while let next = at {
                steps += 1
                if steps > 100 { throw ToolFailure("The folder \(name) would be inside itself.") }
                at = above(next)
            }
            return steps
        }
        var all = [(step: Step,depth: Int)]()
        for one in given {
            guard let title = ChatFolder.title(one.name) else { throw ToolFailure("A name has 1 to 80 letters: \(one.name)") }
            let old = there(one.name), parent = parents[key(one.name)]
            var seen = old?.ids ?? []
            all.append((Step(name:old?.name ?? title,folder:old,parent:parent,
                             moves:old != nil && parent != nil && base.folder(old?.parent)?.name != parent,
                             add:one.chats.filter { seen.insert($0).inserted }),try depth(one.name)))
        }
        steps = all.enumerated().sorted { ($0.element.depth,$0.offset) < ($1.element.depth,$1.offset) }.map(\.element.step)
        var stay = [String: Set<String>]()
        for one in given { for chat in one.chats { stay[chat,default:[]].insert(key(one.name)) } }
        var leave = [String: Set<String>]()
        if take {
            for folder in base.folders {
                let gone = folder.ids.filter { stay[$0].map { !$0.contains(key(folder.name)) } ?? false }
                if !gone.isEmpty { leave[folder.id] = gone }
            }
        }
        self.leave = leave
    }

    var made: Int { steps.filter { $0.folder == nil }.count }
    var chats: Set<String> { Set(steps.flatMap(\.add)) }
    var empty: Bool { leave.isEmpty && !steps.contains { $0.folder == nil || $0.moves || !$0.add.isEmpty } }

    /// The whole plan as a tree. Folders that only hold others of the plan are there too.
    func rows(_ title: (String) -> String) -> [PlanRow] {
        let steps = Dictionary(self.steps.map { (key($0.name),$0) },uniquingKeysWith:{ first,_ in first })
        var order = [String](), names = [String: String](), parents = [String: String]()
        func show(_ name: String) {
            let at = key(name)
            guard names[at] == nil else { return }
            let parent = steps[at]?.parent ?? base.folder(base.folders.first { key($0.name) == at }?.parent)?.name
            if let parent { show(parent); parents[at] = key(parent) }
            names[at] = name
            order.append(at)
        }
        self.steps.forEach { show($0.name) }
        func under(_ parent: String?, _ depth: Int) -> [PlanRow] {
            order.filter { parents[$0] == parent }.flatMap { at in
                [PlanRow(depth:depth,name:names[at] ?? "",new:steps[at].map { $0.folder == nil } ?? false,chats:(steps[at]?.add ?? []).map(title))]
                    + under(at,depth + 1)
            }
        }
        return under(nil,0)
    }

    /// Does it all through `apply`, which gives the folders as they are afterwards. If a part fails, `back` takes back the parts before it.
    func run(_ apply: ([JSON]) async throws -> FolderBook) async throws {
        var now = base
        func id(_ name: String) throws -> String {
            guard let found = created[key(name)] ?? now.folders.first(where:{ key($0.name) == key(name) })?.id else {
                throw ToolFailure("The folder \(name) isn’t there any more.")
            }
            return found
        }
        // A folder gets its ID when it is made, so those inside it come after it.
        var left = steps.filter { $0.folder == nil }
        while !left.isEmpty {
            let waiting = Set(left.map { key($0.name) })
            let ready = left.filter { $0.parent.map { !waiting.contains(key($0)) } ?? true }
            guard !ready.isEmpty else { throw ToolFailure("These folders would be inside each other.") }
            let before = Set(now.folders.map(\.id))
            let actions = try ready.map { step -> JSON in
                var action: JSON = ["op":"create","name":step.name,"chat_ids":step.add]
                if let parent = step.parent { action["parent_id"] = try id(parent) }
                return action
            }
            now = try await apply(actions)
            for step in ready {
                if let made = now.folders.first(where:{ !before.contains($0.id) && key($0.name) == key(step.name) }) { created[key(step.name)] = made.id }
            }
            left = left.filter { step in !ready.contains { $0.name == step.name } }
        }
        var rest = [JSON]()
        for step in steps {
            guard let folder = step.folder else { continue }
            if step.moves, let parent = step.parent { rest.append(FolderBook.place(folder.id,try id(parent))) }
            if !step.add.isEmpty { rest.append(["op":"add","folder_id":folder.id,"chat_ids":step.add]) }
        }
        for (folder,chats) in leave { rest.append(["op":"remove","folder_id":folder,"chat_ids":chats.sorted()]) }
        for start in stride(from:0,to:rest.count,by:500) { _ = try await apply(Array(rest[start..<min(start + 500,rest.count)])) }
    }

    /// The way back from `now`, as one change. What the person did with these folders in between stays.
    /// A chat that isn’t `there` any more can’t be put back.
    func back(_ now: FolderBook, there: (String) -> Bool) -> [JSON] {
        var actions = [JSON]()
        // One whose making wasn’t confirmed is known by its name.
        func made(_ step: Step) -> String? {
            created[key(step.name)] ?? now.folders.first { key($0.name) == key(step.name) && base.folder($0.id) == nil }?.id
        }
        let ours = Set(steps.filter { $0.folder == nil }.compactMap(made))
        let moved = Set(steps.compactMap(\.folder?.id))
        // The last move first, so that no folder is put into one that is still in it.
        var order = Dictionary(grouping:now.folders,by:\.parent).mapValues { $0.map(\.id) }
        for step in steps.reversed() {
            guard let old = step.folder, let live = now.folder(old.id) else { continue }
            if step.moves, let above = now.folder(live.parent), key(above.name) == key(step.parent ?? "") {
                let parent = now.folder(old.parent)?.id
                order[live.parent]?.removeAll { $0 == live.id }
                var beside = order[parent] ?? []
                // Behind the nearest one that stood before it.
                let before = base.inside(old.parent).prefix { $0.id != live.id }
                let place = before.compactMap { one in beside.firstIndex(of:one.id) }.max().map { $0 + 1 } ?? 0
                beside.insert(live.id,at:place)
                order[parent] = beside
                actions.append(FolderBook.place(live.id,parent,place,tab:old.tab))
            }
            let gone = step.add.filter(live.ids.contains)
            if !gone.isEmpty { actions.append(["op":"remove","folder_id":live.id,"chat_ids":gone]) }
        }
        for (folder,chats) in leave {
            guard let live = now.folder(folder) else { continue }
            let again = chats.filter { !live.ids.contains($0) && there($0) }
            if !again.isEmpty { actions.append(["op":"add","folder_id":live.id,"chat_ids":again.sorted()]) }
        }
        // The innermost first. One that the person has used or renamed since stays, without the chats from here.
        for step in steps.reversed() where step.folder == nil {
            guard let live = now.folder(made(step)) else { continue }
            let used = live.name != step.name || live.ids.contains { !step.add.contains($0) }
                || now.inside(live.id).contains { !ours.contains($0.id) && !moved.contains($0.id) }
            if !used { actions.append(["op":"delete","folder_id":live.id]); continue }
            let gone = step.add.filter(live.ids.contains)
            if !gone.isEmpty { actions.append(["op":"remove","folder_id":live.id,"chat_ids":gone]) }
        }
        return actions
    }
}
