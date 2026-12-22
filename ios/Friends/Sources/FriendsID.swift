import CryptoKit
import Foundation

/// Recognition only fills a field for review. Invitations and URLs retain their own flow.
struct FriendsID {
    static let bundled = FriendsID(wordList: Bundle.main.url(forResource: "friends-id-words-v1", withExtension: "txt"))
    private let words: Set<String>
    private let shapes: [String: [String]]

    init(wordList: URL?) {
        let lines = wordList.flatMap { try? String(contentsOf: $0, encoding: .ascii) }?
            .split(whereSeparator: \.isNewline).filter { !$0.hasPrefix("#") }.map(String.init) ?? []
        let digest = SHA256.hash(data: Data((lines.joined(separator: "\n") + "\n").utf8))
            .map { String(format: "%02x", $0) }.joined()
        let canonical = lines.count == 2048 && digest == "feb7e254b1a9668501e52a3277de505c9982d69af54fe0f2ac55c2a7f5de857e"
        words = canonical ? Set(lines) : []
        shapes = Dictionary(grouping: words, by: Self.shape)
    }

    static func typed(_ input: String) -> String {
        let trimmed = input.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.hasPrefix("@") ? String(trimmed.dropFirst()).lowercased() : trimmed.lowercased()
    }

    func code(_ value: String) -> String? {
        let id = Self.typed(value)
        let parts = id.split(separator: "-", omittingEmptySubsequences: false)
        guard parts.count == 2 || parts.count == 3, parts.allSatisfy({ words.contains(String($0)) }) else { return nil }
        return id
    }

    func scanned(codes: [String], text: [String]) -> String? {
        if !codes.isEmpty {
            let recognized = codes.compactMap(code)
            return recognized.count == codes.count && Set(recognized).count == 1 ? recognized.first : nil
        }
        let value = text.joined(separator: "\n").precomposedStringWithCompatibilityMapping.lowercased()
        guard !value.isEmpty, value.utf8.count <= 4096,
              !value.unicodeScalars.contains(where: {
                  $0.properties.generalCategory == .format ||
                      ($0.properties.generalCategory == .control && !["\t", "\r", "\n"].contains(String($0)))
              }), !value.contains(where: { "/\\%=&?#{}<>".contains($0) }) else { return nil }
        let combined = value.replacingOccurrences(of: #"[-\u2010-\u2015\u2212]\s*\r?\n\s*"#, with: "-", options: .regularExpression)
        var lines = combined.split(whereSeparator: \.isNewline).map { $0.trimmingCharacters(in: .whitespaces) }
        if (2...3).contains(lines.count), lines.allSatisfy({ Self.matches($0, #"[a-z0158|]{3,16}"#) }) {
            lines = [lines.joined(separator: " ")]
        }
        var followsLabel = false
        var matches = Set<String>()
        for raw in lines {
            guard raw.count < 256 else { followsLabel = false; continue }
            let line = raw.replacingOccurrences(of: #"\s+"#, with: " ", options: .regularExpression)
            let content = line.replacingOccurrences(of: #"^(?:(?:your|my|their|sz chat) )?(?:friends? )?[i1l]d\b *:? *"#,
                                                    with: "", options: .regularExpression)
            let labeled = line != content
            let identified = labeled || followsLabel
            followsLabel = labeled && content.isEmpty
            guard !content.isEmpty else { continue }
            if content.contains("@") {
                guard content.hasPrefix("@"), let id = code(content) else { return nil }
                matches.insert(id)
                continue
            }
            if content.range(of: #"^[a-z][a-z0-9+.-]*:"#, options: .regularExpression) != nil { return nil }
            if ["send request", "friend request", "camera gallery"].contains(content) { continue }
            let plain = content.replacingOccurrences(of: #"[-._\u2010-\u2015\u2212。・]+"#, with: " ", options: .regularExpression)
            if !identified && lines.count > 1 && plain == content { continue }
            let parts = plain.split(separator: " ").map(String.init)
            guard (2...3).contains(parts.count), parts.allSatisfy({ Self.matches($0, #"[a-z0158|]{3,16}"#) }) else { continue }
            let candidates = parts.map { words.contains($0) ? [$0] : shapes[Self.shape($0), default: []] }
            if candidates.contains(where: \.isEmpty) { continue }
            guard candidates.allSatisfy({ $0.count == 1 }) else { return nil }
            matches.insert(candidates.compactMap(\.first).joined(separator: "-"))
        }
        return matches.count == 1 ? matches.first : nil
    }

    private static func matches(_ value: String, _ pattern: String) -> Bool {
        value.range(of: "^" + pattern + "$", options: .regularExpression) != nil
    }

    private static func shape(_ word: String) -> String {
        let confusions: [Character: Character] = ["0": "o", "1": "i", "|": "i", "l": "i", "5": "s", "8": "b"]
        return String(word.replacingOccurrences(of: "rn", with: "m").map { confusions[$0] ?? $0 })
    }
}
