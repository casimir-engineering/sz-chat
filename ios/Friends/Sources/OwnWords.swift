import Foundation

// What may be done because the person asked for exactly it. A part of what they wrote is somebody or something else:
// of "launch-oink-tree" the first two words are the Friends ID of a stranger.
enum OwnWords {
    /// Chinese, Japanese, Thai and its neighbours have no spaces between words.
    private static func joined(_ letter: Character) -> Bool {
        guard letter.isLetter || letter.isNumber, let first = letter.unicodeScalars.first?.value else { return false }
        return first < 0x2E80 && ![0x0E00...0x0EFF,0x1000...0x109F,0x1780...0x17FF].contains { $0.contains(first) }
    }

    /// Whether `part` is in `text` as something of its own, not inside a longer word or name. Both are folded.
    static func stand(_ part: String, in text: String) -> Bool {
        let part = Array(part), text = Array(text)
        guard !part.isEmpty, text.count >= part.count else { return false }
        func runsOn(_ edge: Character, _ next: Int, _ beyond: Int) -> Bool {
            guard joined(edge), text.indices.contains(next) else { return false }
            return joined(text[next]) || "-_@\u{2010}\u{2011}".contains(text[next]) && text.indices.contains(beyond) && joined(text[beyond])
        }
        return (0...text.count - part.count).contains { at in
            let end = at + part.count
            return text[at] == part[0] && text[at..<end].elementsEqual(part)
                && !runsOn(part[0],at - 1,at - 2) && !runsOn(part[part.count - 1],end,end + 1)
        }
    }

    private static let joins = #/[\-._\u{2010}-\u{2015}\u{2212}]+/#
    private static func parts(_ piece: String) -> [String] { piece.split(separator:joins).map(String.init) }
    private static func has(_ whole: [String], _ part: [String]) -> Bool {
        whole.count >= part.count && (0...whole.count - part.count).contains { Array(whole[$0..<$0 + part.count]) == part }
    }

    /// What stands between white space, as the words of each piece. Any other sign is a piece without words.
    private static func pieces(_ text: String) -> [[String]] {
        var found = [[String]](), piece = ""
        func close() { if !piece.isEmpty { found.append(parts(piece)); piece = "" } }
        for letter in text {
            if letter.isASCII && (letter.isLetter || letter.isNumber) || "-._\u{2010}\u{2011}\u{2012}\u{2013}\u{2014}\u{2015}\u{2212}".contains(letter) { piece.append(letter) }
            else { close(); if !letter.isWhitespace { found.append([]) } }
        }
        close()
        return found
    }

    /// The Friends ID the person means where the model gives `raw`. Nil if they didn't write it, or if they could mean another.
    static func friendsID(_ raw: String, in words: String) -> String? {
        func plain(_ text: String) -> String { text.precomposedStringWithCompatibilityMapping.lowercased() }
        func valid(_ words: [String]) -> String? { FriendsID.bundled.code(words.joined(separator:"-")) }
        let given = plain(raw).split { $0.isWhitespace || $0 == "@" }.flatMap { parts(String($0)) }
        guard let id = valid(given) else { return nil }
        // One that goes on in the next line is one.
        let written = pieces(plain(words).replacing(#/([a-z][\-\u{2010}-\u{2015}\u{2212}])\s+/#) { $0.1 })
        let single = written.map { $0.count == 1 ? $0[0] : "" }
        if let place = written.firstIndex(of:given) {
            // "launch-oink tree" could be one with a hyphen missing.
            return place + 1 < single.count && valid(given + [single[place + 1]]) != nil ? nil : id
        }
        // What is joined counts only whole: a longer ID is the one they mean, and one with a slip in it is nobody's.
        let longer = written.filter { $0.count > given.count && has($0,given) }
        if !longer.isEmpty { return longer.lazy.compactMap(valid).first }
        // With spaces between its words, unless the word before or after could belong to it.
        guard single.count >= given.count else { return nil }
        for start in 0...single.count - given.count where Array(single[start..<start + given.count]) == given {
            let end = start + given.count
            if start > 0 && valid([single[start - 1]] + given) != nil || end < single.count && valid(given + [single[end]]) != nil { return nil }
            return id
        }
        return nil
    }
}
