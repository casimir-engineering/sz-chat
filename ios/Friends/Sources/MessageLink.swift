import Foundation

/// A web or mail address or a phone number in a message. Its places count in UTF-16.
struct MessageLink {
    let start: Int
    let end: Int
    let address: String
    /// Where it is one, and not a web address.
    var place: MessagePlace?

    /// What a tap opens. One that can be mistaken for another asks first.
    var tap: URL? {
        guard let server = Self.doubtful(address) else { return Self.url(address) }
        var place = URLComponents()
        place.scheme = "szchat-ask"
        place.host = "link"
        place.queryItems = [URLQueryItem(name:"to",value:address),URLQueryItem(name:"server",value:server)]
        return place.url
    }

    static func url(_ address: String) -> URL? { URL(string:address,encodingInvalidCharacters:true) }

    // Chinese text often follows a link without a space, so a link ends at the first Chinese character or mark.
    private static let part = #"[^\s<>"“”‘’«»\p{Han}\u3000-\u303f\uff00-\uffef]"#
    private static let form = try! NSRegularExpression(pattern:
        #"(?<![[\p{L}--\p{Han}]\p{N}@./_\-])(?:https?://"# + part + #"+|www\."# + part + #"+|"# +
        #"(?<![%+])[a-z0-9._%+-]+@(?:[a-z0-9-]+\.)+[a-z]{2,}|"# +
        #"(?:[a-z0-9](?:[a-z0-9-]*[a-z0-9])?\.){1,20}(?:com|cn|org|net|io|dev|app|ai|inc|co|me|hk|fr|de|eu|uk|us)(?![a-z0-9.-]*[a-z0-9@])(?:[/?#]"# + part + #"*)?)"#,
        options:.caseInsensitive)
    private static let detector = try? NSDataDetector(types:NSTextCheckingResult.CheckingType.link.rawValue)

    /// The web and mail addresses in a message, without the marks that end a sentence.
    static func web(_ text: String) -> [MessageLink] {
        guard text.contains(".") || text.contains("://") else { return [] }
        let whole = text as NSString
        // Nobody writes this many. More would only make the chat slow.
        var matches = [NSTextCheckingResult]()
        form.enumerateMatches(in:text,range:NSRange(location:0,length:whole.length)) { match,_,stop in
            if let match { matches.append(match) }
            if matches.count >= 200 { stop.pointee = true }
        }
        var found = matches.compactMap { match -> MessageLink? in
            var shown = whole.substring(with:match.range)
            // Counted once: a hostile message can end in thousands of brackets.
            var count = [Character:Int]()
            for sign in shown where "()[]{}".contains(sign) { count[sign,default:0] += 1 }
            while let last = shown.last {
                let opens: Character? = last == ")" ? "(" : last == "]" ? "[" : last == "}" ? "{" : nil
                guard ".,;:!?'*…".contains(last) || opens.map({ count[last,default:0] > count[$0,default:0] }) == true else { break }
                shown.removeLast()
                if opens != nil { count[last,default:0] -= 1 }
            }
            let small = shown.lowercased()
            let address = small.hasPrefix("http://") || small.hasPrefix("https://") ? shown
                : shown.contains("@") && !shown.contains("/") ? "mailto:" + shown : "https://" + shown
            guard shown.count >= 4, let url = url(address), url.scheme?.lowercased() == "mailto" || url.host()?.isEmpty == false else { return nil }
            return MessageLink(start:match.range.location,end:match.range.location + shown.utf16.count,address:address)
        }
        // The system knows more endings.
        guard matches.count < 200 else { return found }
        for match in (detector?.matches(in:text,range:NSRange(location:0,length:whole.length)) ?? []).prefix(200) {
            let from = match.range.location, to = from + match.range.length
            guard let url = match.url, ["http","https","mailto"].contains(url.scheme?.lowercased() ?? ""), whole.substring(with:match.range).allSatisfy(\.isASCII),
                  !found.contains(where:{ $0.start < to && from < $0.end }) else { continue }
            found.append(MessageLink(start:from,end:to,address:url.absoluteString))
        }
        return found.sorted { $0.start < $1.start }
    }

    static func all(_ text: String) -> [MessageLink] {
        let web = web(text)
        return (web + phones(text).filter { phone in !web.contains { $0.start < phone.end && phone.start < $0.end } }).sorted { $0.start < $1.start }
    }

    private static let number = try! NSRegularExpression(pattern:
        #"(?<![\p{L}\p{N}./:@#_$€£¥+=&?*-])(?:\+|\()?[0-9](?:[ .()\u00a0-]{0,3}[0-9]){6,14}(?![\p{L}\p{N}/:@%€$#*-])(?![.,][0-9])"#)
    private static let mobile = try! NSRegularExpression(pattern:#"^1[3-9][0-9]([ -]?)[0-9]{4}\1[0-9]{4}$"#)
    private static let grouped = try! NSRegularExpression(pattern:#"^(?:1[ .-])?\(?[2-9][0-9]{2}\)?[ .-][0-9]{3}[ .-][0-9]{4}$"#)

    /// Phone numbers written so that they can't well be something else, such as a date, a price or an order.
    static func phones(_ text: String) -> [MessageLink] {
        guard text.utf8.lazy.filter({ (48...57).contains($0) }).count >= 8 else { return [] }
        let whole = text as NSString
        func digits(_ text: String) -> String { String(text.filter { ("0"..."9").contains($0) }) }
        return number.matches(in:text,range:NSRange(location:0,length:whole.length)).prefix(200).compactMap { match in
            let shown = whole.substring(with:match.range)
            let all = digits(shown), bare = shown.hasPrefix("(") ? String(shown.dropFirst()) : shown
            let range = NSRange(location:0,length:shown.utf16.count)
            let dial: String?
            if shown.hasPrefix("+") {
                let abroad = digits(shown.replacingOccurrences(of:"(0)",with:""))
                dial = (8...15).contains(abroad.count) && abroad.first != "0" ? "+" + abroad : nil
            } else if bare.hasPrefix("00") { dial = (11...17).contains(all.count) && all.dropFirst(2).first != "0" ? all : nil }
            else if bare.hasPrefix("0") { dial = (9...12).contains(all.count) ? all : nil }
            else { dial = mobile.firstMatch(in:shown,range:range) != nil || grouped.firstMatch(in:shown,range:range) != nil ? all : nil }
            return dial.map { MessageLink(start:match.range.location,end:match.range.location + match.range.length,address:"tel:" + $0) }
        }
    }

    /// The server a link leads to, where its address could be taken for another one. Nil where it says plainly where it leads.
    static func doubtful(_ address: String) -> String? {
        guard !address.hasPrefix("mailto:"), !address.hasPrefix("tel:") else { return nil }
        // As it is written, for the system turns other letters into plain ones.
        let rest = address.range(of:"://").map { address[$0.upperBound...] } ?? address[...]
        let server = rest.prefix { !"/?#".contains($0) }
        let plain = server.unicodeScalars.allSatisfy { (0x21...0x7e).contains($0.value) } && !server.contains("@") && !address.contains("\\") &&
            !address.unicodeScalars.contains { (0x590...0x8ff).contains($0.value) || (0xfb1d...0xfefc).contains($0.value) }
        guard !plain else { return nil }
        guard let host = URLComponents(string:address)?.encodedHost, !host.isEmpty else { return String(server) }
        return host
    }
}
