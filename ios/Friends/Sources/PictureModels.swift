import ImageIO
import SwiftUI

/// The models that make a picture from a description, at companies that keep nothing.
@MainActor final class PictureModels: RouterModels {
    static let all = PictureModels()
    /// Priced for each picture, and among the cheapest.
    static let first = "krea/krea-2-medium-turbo"
    private static let sizes = ["512","768","1K","1.5K","2K","2.5K","3.5K","4K","8K"]
    override var note: StaticString { "Where no price is shown, it depends on the picture. You see what each one cost." }
    override var typed: Bool { false }
    /// What each one can be asked for.
    private var abilities = [String:JSON]()
    private var asked = Set<String>()

    /// The one chosen last, if it's still there.
    func chosen(_ last: String) -> String {
        guard let models else { return last.nonempty ?? Self.first }
        return [last,Self.first].first { id in models.contains { $0.id == id } } ?? models.first?.id ?? Self.first
    }

    override func fetch() async throws -> [RouterModel] {
        async let keeping = AssistantNetwork.list("models?output_modalities=image&zdr=true")
        async let making = AssistantNetwork.list("images/models")
        let kept = Set(Self.rows(try await keeping).map { $0.text("id") })
        let usable = Self.rows(try await making).filter { kept.contains($0.text("id")) && Self.usable($0) }
        abilities = Dictionary(usable.map { ($0.text("id"),$0.object("supported_parameters")) }) { first,_ in first }
        return RouterModel.list(usable)
    }

    /// The list is on screen before the prices, as each model has its own list of those.
    override func load() async {
        await super.load()
        let next = (models ?? []).map(\.id).filter { !asked.contains($0) }
        guard !next.isEmpty else { return }
        asked.formUnion(next)
        await withTaskGroup(of:(String,String?).self) { group in
            var waiting = next.map { ($0,size($0)) }[...]
            func ask() {
                guard let (id,size) = waiting.popFirst() else { return }
                group.addTask {
                    guard let answer = try? await AssistantNetwork.list("images/models/\(id)/endpoints") else { return (id,nil) }
                    return (id,Self.price(answer,size:size))
                }
            }
            for _ in 0..<4 { ask() }
            for await (id,price) in group {
                if let price {
                    if !price.isEmpty, let at = models?.firstIndex(where:{ $0.id == id }) { models?[at].price = price }
                } else { asked.remove(id) }
                ask()
            }
        }
    }

    private nonisolated static func rows(_ data: Data) -> [JSON] {
        (try? JSONSerialization.jsonObject(with:data) as? JSON)?.rows("data") ?? []
    }

    /// Only what makes a square picture out of words alone.
    private static func usable(_ row: JSON) -> Bool {
        let can = row.object("supported_parameters")
        func values(_ key: String) -> [String]? { can.object(key)["values"] as? [String] }
        let id = row.text("id")
        return id.contains("/") && id.allSatisfy { $0.isASCII && ($0.isLetter || $0.isNumber || "/-_.:".contains($0)) } && !id.hasSuffix(":batch")
            && !row.text("name").isEmpty
            && (row.object("architecture")["output_modalities"] as? [String] ?? []).contains("image")
            && (can.object("input_references")["min"] as? Int ?? 0) == 0
            && values("aspect_ratio")?.contains("1:1") != false
            && values("output_format").map { !Set($0).isDisjoint(with:["png","jpeg","webp"]) } != false
    }

    /// The smallest there is. The picture is shown small.
    private func size(_ model: String) -> String? {
        let offered = abilities[model]?.object("resolution")["values"] as? [String] ?? []
        return Self.sizes.first(where:offered.contains)
    }

    /// For one picture, if there is a price for that. With several companies, the highest.
    private nonisolated static func price(_ answer: Data, size: String?) -> String {
        guard let answer = try? JSONSerialization.jsonObject(with:answer) as? JSON else { return "" }
        var highest = Decimal.zero
        for company in answer.rows("endpoints") {
            let lines = company.rows("pricing").filter { $0.text("billable") == "output_image" }
            guard lines.allSatisfy({ $0.text("unit") == "image" }),
                  let line = lines.first(where:{ size != nil && $0.text("variant").caseInsensitiveCompare(size!) == .orderedSame })
                    ?? lines.first(where:{ $0.text("variant").isEmpty }),
                  let cost = decimal(line["cost_usd"]), cost > 0 else { return "" }
            highest = max(highest,cost)
        }
        return highest > 0 ? cost(highest) + " per picture" : ""
    }

    nonisolated static func decimal(_ value: Any?) -> Decimal? {
        (value as? NSNumber).flatMap { Decimal(string:$0.stringValue) } ?? (value as? String).flatMap { Decimal(string:$0) }
    }

    nonisolated static func cost(_ value: Decimal) -> String {
        guard value >= Decimal(string:"0.001")! else { return "less than $0.001" }
        return "$" + value.formatted(.number.precision(.fractionLength(2...3)).rounded(rule:.toNearestOrAwayFromZero).locale(Locale(identifier:"en_US")))
    }

    // MARK: Making one

    struct Made {
        let photo: ProfilePhoto
        /// Empty when the answer doesn't say.
        let cost: String
        let at = ContinuousClock.now
    }

    struct Failure: Error {
        let words: String
        var key = false
        static let silent = Failure(words:"The model didn’t answer. Try again or choose another one.")
        static let empty = Failure(words:"The model sent no picture. Change the description or choose another model.")
    }

    /// One request, never repeated by itself. Only the words go out.
    func make(_ words: String, model: String, key: String) async throws -> Made {
        guard !words.contains("sk-or-v1-"), !words.contains(key) else { throw Failure(words:"Take your key out of the description.") }
        var body: JSON = ["model":model,"provider":["data_collection":"deny","zdr":true] as JSON,
                          "prompt":"A picture for a small round icon: one clear subject in the middle, a plain background, no text. The subject: " + words]
        if abilities[model]?["aspect_ratio"] != nil { body["aspect_ratio"] = "1:1" }
        body["resolution"] = size(model)
        guard Translation.valid(key), let encoded = try? JSONSerialization.data(withJSONObject:body,options:.withoutEscapingSlashes) else { throw Failure.silent }
        var request = URLRequest(url:URL(string:"https://openrouter.ai/api/v1/images")!,cachePolicy:.reloadIgnoringLocalCacheData,timeoutInterval:240)
        request.httpMethod = "POST"
        request.setValue("application/json",forHTTPHeaderField:"Content-Type")
        request.setValue("Bearer " + key,forHTTPHeaderField:"Authorization")
        request.setValue("SZ Chat",forHTTPHeaderField:"User-Agent")
        request.httpShouldHandleCookies = false
        request.httpBody = encoded
        return try await Self.send(request)
    }

    private nonisolated static func send(_ request: URLRequest) async throws -> Made {
        let http: HTTPURLResponse, data: Data?
        do { (http,data) = try await AssistantNetwork.answer(request,largest:24 * 1024 * 1024,seconds:255) }
        catch is AssistantNetwork.Failure { throw Failure.silent }
        catch {
            try Task.checkCancellation()
            throw (error as? URLError)?.code == .timedOut ? Failure.silent
                : Failure(words:"Couldn’t reach OpenRouter. Check your internet connection.")
        }
        switch http.statusCode {
        case 200: break
        case 401: throw Failure(words:"OpenRouter doesn’t accept your key.",key:true)
        case 402: throw Failure(words:"Your OpenRouter credit is used up.")
        case 400, 403, 422: throw Failure(words:"This model refused. Change the description or choose another model.")
        case 404: throw Failure(words:"This model isn’t available now. Choose another one.")
        case 429: throw Failure(words:"Too many requests. Try again later.")
        default: throw Failure.silent
        }
        guard let data else { throw Failure(words:"The picture is too large. Choose another model.") }
        guard let answer = try? JSONSerialization.jsonObject(with:data) as? JSON,
              let first = answer.rows("data").first?.text("b64_json").nonempty else { throw Failure.empty }
        guard let bytes = Data(base64Encoded:first,options:.ignoreUnknownCharacters), fits(bytes), let photo = ProfilePhoto.prepare(bytes) else {
            throw Failure(words:"The picture can’t be shown. Choose another model.")
        }
        let paid = decimal(answer.object("usage")["cost"]).flatMap { $0 > 0 ? cost($0) : nil }
        return Made(photo:photo,cost:paid ?? "")
    }

    private nonisolated static func fits(_ bytes: Data) -> Bool {
        guard let source = CGImageSourceCreateWithData(bytes as CFData,nil),
              let facts = CGImageSourceCopyPropertiesAtIndex(source,0,nil) as? [CFString:Any],
              let width = facts[kCGImagePropertyPixelWidth] as? Int, let height = facts[kCGImagePropertyPixelHeight] as? Int else { return false }
        return (1...16384).contains(width) && (1...16384).contains(height) && width * height <= 120_000_000
    }
}
