import Foundation

/// A picture on somebody’s website. `small` is enough to choose from, `full` is what is used.
struct FoundPicture: Sendable {
    let small: String, full: String, site: String
    /// It is here already, finished, and needs no fetching.
    var ready: ProfilePhoto?

    init(small: String, full: String, page: String, ready: ProfilePhoto? = nil) {
        self.small = small
        self.full = full
        self.ready = ready
        site = WebFetch.host(page).nonempty ?? WebFetch.host(full)
    }
}

/// What to look for, and the official website if one is meant.
struct SearchPlan: Sendable { let search: String, site: String? }

/// Finds pictures for some words. The text that comes back from the web is only ever read for addresses, never passed to a model.
enum PictureSearch {
    /// So many are looked at.
    static let shown = 12

    static func find(_ words: String, _ plan: SearchPlan) async throws -> [FoundPicture] {
        // A website that the person names leads straight there. No model has to guess it.
        let typed = named(words), site = typed ?? plan.site
        async let own = limited(typed == nil ? 12 : 25) { try await onSite(site) }
        async let searched = limited(12) { try await bing(plan.search) }
        let (first,second) = await (own,searched)
        var all = (first ?? []) + (second ?? []), third: [FoundPicture]?
        // Mostly photos: only where the others gave little.
        if all.count < shown {
            third = await limited(all.isEmpty ? 10 : 4) { try await openverse(plan.search) }
            all += third ?? []
        }
        try Task.checkCancellation()
        if all.isEmpty, site == nil || first == nil, second == nil, third == nil {
            throw WebFetch.Failure("The picture search can’t be reached. Check your internet connection.")
        }
        var seen = Set<String>()
        return Array(all.filter { seen.insert($0.full).inserted }.prefix(shown + 8))
    }

    /// The page promises that the search engines get only a few words, whatever the person or the model wrote.
    static func few(_ text: String) -> String {
        let words = text.split(whereSeparator:\.isWhitespace).prefix(8).joined(separator:" "), short = words.cut(60)
        guard short != words, !words.hasPrefix(short + " "), let gap = short.lastIndex(of:" ") else { return short }
        return String(short[..<gap])
    }

    /// "Logo of X from its website" finds texts about logos. "X logo" finds the logo.
    static func simple(_ words: String) -> String {
        let short = words.trimmingCharacters(in:.whitespacesAndNewlines)
            .replacing(#/\s+(from|on) (its|their|the)( own| official)? (web ?site|homepage|page)\.?$/#.ignoresCase(),with:"")
        guard let parts = short.wholeMatch(of:#/(?:the )?(logo|icon) (?:of|from|for) (.+)/#.ignoresCase())?.output else { return short }
        return "\(parts.2) \(parts.1)"
    }

    /// A website named in some words, like "logo of example.com".
    static func named(_ words: String) -> String? {
        words.split { $0.isWhitespace || ",;()“”\"".contains($0) }.lazy
            .map { String($0).trimmingCharacters(in:CharacterSet(charactersIn:".?!:")) }
            .first { $0.wholeMatch(of:#/(https?:\/\/)?([a-z0-9-]+\.)+[a-z]{2,}(\/\S*)?/#.ignoresCase()) != nil }.flatMap(WebFetch.address)
    }

    private static func onSite(_ address: String?) async throws -> [FoundPicture] {
        guard let address else { return [] }
        return try await SiteLogo.all(address,limit:4).map { FoundPicture(small:$0.address,full:$0.address,page:address,ready:$0.photo) }
    }

    static func bing(_ words: String) async throws -> [FoundPicture] {
        let html = try await WebFetch.source("https://www.bing.com/images/async?q=\(WebFetch.coded(few(words)))&first=0&count=24&mmasync=1&adlt=strict",within:"bing.com")
        let rows = html.matches(of:#/ m="(\{[^"]*\})"/#).compactMap { hit in (try? JSONSerialization.jsonObject(with:Data(WebReader.plain(String(hit.output.1)).utf8))) as? JSON }
        if rows.isEmpty && WebFetch.asksWho(html) { throw WebFetch.Failure("The picture search can’t be reached.") }
        return rows.compactMap { found(small:$0.text("turl"),full:$0.text("murl"),page:$0.text("purl")) }
    }

    private static func openverse(_ words: String) async throws -> [FoundPicture] {
        let text = try await WebFetch.source("https://api.openverse.org/v1/images/?q=\(WebFetch.coded(few(words)))&page_size=10&license_type=modification",within:"openverse.org")
        let rows = (try? JSONSerialization.jsonObject(with:Data(text.utf8)) as? JSON)?.rows("results") ?? []
        return rows.compactMap { found(small:$0.text("thumbnail"),full:$0.text("url"),page:$0.text("foreign_landing_url")) }
    }

    private static func found(small: String, full: String, page: String) -> FoundPicture? {
        WebFetch.address(full).map { FoundPicture(small:WebFetch.address(small) ?? $0,full:$0,page:page) }
    }
}

private final class FirstAnswer<T: Sendable>: @unchecked Sendable {
    private let lock = NSLock()
    private var waiting: CheckedContinuation<T?,Never>?
    init(_ waiting: CheckedContinuation<T?,Never>) { self.waiting = waiting }
    func give(_ value: T?) { lock.withLock { defer { waiting = nil }; return waiting }?.resume(returning:value) }
}

/// Nil when it fails or takes longer. Nobody waits for what can’t be given up early, such as looking up a name.
func limited<T: Sendable>(_ seconds: Double, _ act: @escaping @Sendable () async throws -> T) async -> T? {
    let work = Task { try? await act() }
    return await withTaskCancellationHandler {
        await withCheckedContinuation { next in
            let first = FirstAnswer(next)
            let clock = Task {
                try? await Task.sleep(for:.seconds(seconds))
                first.give(nil)
                work.cancel()
            }
            Task { first.give(await work.value); clock.cancel() }
        }
    } onCancel: { work.cancel() }
}
