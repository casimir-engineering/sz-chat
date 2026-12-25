import SwiftUI

struct RouterModel: Identifiable, Equatable {
    let id: String
    let name: String
    let maker: String
    var price: String
    var created = 0
    /// How much it reads at once, in tokens.
    var context: Int?
    /// It can look at pictures.
    var sees = false
    /// It reads PDFs itself.
    var reads = false
    /// About how many dollars it costs to choose one of a dozen pictures. Nil if it can’t see them or has no price.
    var look: Decimal?
    private var month: String {
        created == 0 ? "" : Date(timeIntervalSince1970:TimeInterval(created))
            .formatted(.dateTime.month(.abbreviated).year().locale(Locale(identifier:"en")))
    }
    var detail: String { [maker,month,price].filter { !$0.isEmpty }.joined(separator:" · ") }

    /// Models the assistant can use: they read and write text, and nothing else comes out.
    static func read(_ data: Data) -> [RouterModel]? {
        guard let rows = (try? JSONSerialization.jsonObject(with:data) as? JSON)?["data"] as? [JSON] else { return nil }
        let usable = rows.filter {
            let kinds = $0.object("architecture")
            return (kinds["output_modalities"] as? [String]) == ["text"]
                && (kinds["input_modalities"] as? [String] ?? []).contains("text")
                && $0.text("id").contains("/") && !$0.text("name").isEmpty
        }
        return list(usable) { price($0.object("pricing")) }
    }

    /// The newest first, each once.
    static func list(_ rows: [JSON], price: (JSON) -> String = { _ in "" }) -> [RouterModel] {
        var makers = [String:String]()
        for row in rows {
            let parts = split(row.text("name"))
            if !parts.maker.isEmpty { makers[family(row.text("id"))] = parts.maker }
        }
        var seen = Set<String>()
        return rows.compactMap { row in
            let id = row.text("id")
            guard seen.insert(id).inserted else { return nil }
            let parts = split(row.text("name"))
            let takes = row.object("architecture")["input_modalities"] as? [String] ?? [], sees = takes.contains("image")
            return RouterModel(id:id,name:parts.name,maker:parts.maker.isEmpty ? makers[family(id)] ?? "" : parts.maker,
                               price:price(row),created:(row["created"] as? NSNumber)?.intValue ?? 0,
                               context:(row["context_length"] as? NSNumber)?.intValue,
                               sees:sees,reads:takes.contains("file"),look:sees ? look(row.object("pricing")) : nil)
        }.sorted {
            if $0.created != $1.created { return $0.created > $1.created }
            let order = $0.maker.localizedStandardCompare($1.maker)
            return order == .orderedSame ? $0.name.localizedStandardCompare($1.name) == .orderedAscending : order == .orderedAscending
        }
    }

    private static func family(_ id: String) -> String { String(id.prefix { $0 != "/" }) }

    private static func split(_ full: String) -> (maker: String, name: String) {
        guard let mark = full.range(of:": ") else { return ("",full) }
        return (String(full[..<mark.lowerBound]),String(full[mark.upperBound...]))
    }

    private static func look(_ row: JSON) -> Decimal? {
        guard let read = Decimal(string:row.text("prompt")), let write = Decimal(string:row.text("completion")), read > 0, write > 0 else { return nil }
        return read * 6000 + write * 900
    }

    /// The list has the price of one token, as text.
    private static func price(_ row: JSON) -> String {
        guard let read = Decimal(string:row.text("prompt")), let write = Decimal(string:row.text("completion")),
              read >= 0, write >= 0 else { return "" }
        if read == 0 && write == 0 {
            // Some take money for each request instead.
            return (Decimal(string:row.text("request")) ?? 0) == 0 ? "Free" : ""
        }
        return "\(dollars(read * 1_000_000)) to read, \(dollars(write * 1_000_000)) to write"
    }

    private static func dollars(_ value: Decimal) -> String {
        let places = value > 0 && value < Decimal(string:"0.01")! ? 6 : 2
        let whole = value == Decimal(NSDecimalNumber(decimal:value).intValue)
        return "$" + value.formatted(.number.precision(.fractionLength(whole ? 0...0 : (places == 2 ? 2...2 : 0...places))))
    }
}

/// OpenRouter's public list. No key goes with it, and it is kept only until the app closes.
@MainActor class RouterModels: ObservableObject {
    static let shared = RouterModels()
    /// What the list says of a model, if it was read already.
    static func known(_ id: String) -> RouterModel? { shared.models?.first { $0.id == id } }
    @Published var models: [RouterModel]?
    @Published private(set) var failed = false
    private var loading = false
    /// What the prices mean, above the list.
    var note: StaticString { "Prices are for a million tokens, about 750,000 words. Long requests can cost more." }
    /// A name that isn't in the list can be used too.
    var typed: Bool { true }

    func fetch() async throws -> [RouterModel] { RouterModel.read(try await AssistantNetwork.models()) ?? [] }

    /// Whether a model can look at pictures. Nil if that isn't known, as the list can't be loaded or doesn't have it.
    func sees(_ id: String) async -> Bool? {
        if models == nil {
            await withTaskGroup(of:Void.self) { group in
                group.addTask {
                    await self.load()
                    while await self.loading, !Task.isCancelled { try? await Task.sleep(for:.milliseconds(100)) }
                }
                group.addTask { try? await Task.sleep(for:.seconds(6)) }
                await group.next()
                group.cancelAll()
            }
        }
        return Self.known(id)?.sees
    }

    func load() async {
        guard models == nil, !loading else { return }
        loading = true
        failed = false
        defer { loading = false }
        if let found = try? await fetch(), !found.isEmpty { models = found } else { failed = !Task.isCancelled }
    }
}

struct ModelPicker: View {
    @Binding var model: String
    @ObservedObject var list = RouterModels.shared
    @Environment(\.dismiss) private var dismiss
    @State private var query = ""

    private struct Entry: Identifiable {
        let id: String
        let title: String
        let detail: String
        /// Not the one a person typed.
        var listed = true
        var words: String { [title,detail,id].joined(separator:"\n") }
    }

    private func entry(_ model: RouterModel) -> Entry {
        Entry(id:model.id,title:model.name,detail:model.detail)
    }

    var body: some View {
        List {
            if let models = list.models {
                let chosen = model.isEmpty ? nil : models.first { $0.id == model }.map(entry) ?? Entry(id:model,title:model,detail:"",listed:false)
                let all = (chosen.map { [$0] } ?? []) + models.filter { $0.id != model }.map(entry)
                let shown = all.filter { PickMatch.matches(query,$0.words) }
                Section { PickSearch(query:$query,count:all.count) } footer: {
                    Words(list.note)
                }
                Section {
                    if shown.isEmpty { NothingFound() }
                    ForEach(shown) { item in
                        Button { model = item.id; dismiss() } label: {
                            HStack {
                                VStack(alignment:.leading,spacing:3) {
                                    Text(verbatim:item.title).foregroundStyle(.primary)
                                    if !item.detail.isEmpty {
                                        Text(verbatim:item.detail).font(.footnote).foregroundStyle(.secondary)
                                    }
                                }
                                Spacer()
                                if item.id == model { Image(systemName:"checkmark").foregroundStyle(.tint) }
                            }.contentShape(Rectangle())
                                .transformEnvironment(\.redactionReasons) { if item.listed { $0 = [] } }
                        }.buttonStyle(.plain).accessibilityAddTraits(item.id == model ? .isSelected : [])
                    }
                }
            } else if list.failed {
                Section {
                    if list.typed { Words("Couldn’t load the models. You can still type a name.") } else { Words("Couldn’t load the models.") }
                    Button(words:"Retry") { Task { await list.load() } }
                }
            } else { ProgressView().frame(maxWidth:.infinity).padding() }
        }
        .screen("Choose a model").navigationBarTitleDisplayMode(.inline)
        .task { await list.load() }
    }
}
