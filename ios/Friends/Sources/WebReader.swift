import UIKit

/// Reads what WebFetch brought: text, links and pictures of a page. By hand, as a broken page must not cost more than its length.
enum WebReader {
    /// The letters that a page writes as &name; or &#number;
    static func plain(_ html: String) -> String {
        guard html.contains("&") else { return html.line }
        let named = ["amp":"&","lt":"<","gt":">","quot":"\"","apos":"'","nbsp":" ","ndash":"–","mdash":"—","hellip":"…","rsquo":"’","lsquo":"‘","ldquo":"“","rdquo":"”",
                     "middot":"·","bull":"•","copy":"©","reg":"®","trade":"™","euro":"€","eacute":"é","egrave":"è","agrave":"à","ccedil":"ç","ocirc":"ô","auml":"ä","ouml":"ö","uuml":"ü","szlig":"ß"]
        var result = "", rest = html[...]
        while let sign = rest.firstIndex(of:"&") {
            result += rest[..<sign]
            rest = rest[rest.index(after:sign)...]
            guard let end = rest.prefix(12).firstIndex(of:";") else { result += "&"; continue }
            let name = rest[..<end]
            var letter: String?
            if name.hasPrefix("#x") || name.hasPrefix("#X") { letter = UInt32(name.dropFirst(2),radix:16).flatMap(Unicode.Scalar.init).map { String($0) } }
            else if name.hasPrefix("#") { letter = UInt32(name.dropFirst()).flatMap(Unicode.Scalar.init).map { String($0) } }
            else { letter = named[String(name)] }
            if let letter { result += letter; rest = rest[rest.index(after:end)...] } else { result += "&" }
        }
        return (result + rest).line
    }

    private struct Mark { let name: String, closing: Bool, values: [String:String], end: Int }

    private static func blank(_ byte: UInt8) -> Bool { byte == 32 || (9...13).contains(byte) }

    private static func mark(_ html: [UInt8], _ start: Int) -> Mark? {
        func text(_ from: Int, _ to: Int) -> String { String(decoding:html[from..<to],as:UTF8.self) }
        var at = start + 1
        let count = html.count, closing = at < count && html[at] == 47
        if closing { at += 1 }
        let from = at
        while at < count, html[at] == 45 || html[at] == 58 || (48...57).contains(html[at]) || (65...90).contains(html[at]) || (97...122).contains(html[at]) { at += 1 }
        guard at > from else { return nil }
        let name = text(from,at).lowercased()
        var values = [String:String]()
        while at < count, html[at] != 62 {
            if blank(html[at]) || html[at] == 47 || html[at] == 61 { at += 1; continue }
            let key = at
            while at < count, !blank(html[at]), html[at] != 61, html[at] != 62, html[at] != 47 { at += 1 }
            let field = text(key,at).lowercased()
            while at < count, blank(html[at]) { at += 1 }
            var value = ""
            if at < count, html[at] == 61 {
                at += 1
                while at < count, blank(html[at]) { at += 1 }
                if at < count, html[at] == 34 || html[at] == 39 {
                    let sign = html[at], open = at + 1
                    at = open
                    while at < count, html[at] != sign { at += 1 }
                    value = text(open,at)
                    at = min(at + 1,count)
                } else {
                    let open = at
                    while at < count, !blank(html[at]), html[at] != 62 { at += 1 }
                    value = text(open,at)
                }
            }
            if values.count < 40, values[field] == nil { values[field] = value }
        }
        return Mark(name:name,closing:closing,values:values,end:min(at + 1,count))
    }

    /// The place of these small letters from `start`, whatever their case in the page.
    private static func find(_ word: String, _ html: [UInt8], _ start: Int) -> Int? {
        let word = Array(word.utf8)
        guard start < html.count, html.count >= word.count else { return nil }
        var at = start
        while at <= html.count - word.count {
            var same = 0
            while same < word.count {
                let byte = html[at + same]
                if ((65...90).contains(byte) ? byte + 32 : byte) != word[same] { break }
                same += 1
            }
            if same == word.count { return at }
            at += 1
        }
        return nil
    }

    private static let silent: Set = ["script","style","noscript","svg","template","iframe"]
    private static let breaks: Set = ["p","br","div","li","tr","h1","h2","h3","h4","h5","h6","section","article","header","footer","ul","ol","table","blockquote"]

    static func read(_ url: String, _ source: String, plain only: Bool = false) -> WebFetch.Page {
        if only { return WebFetch.Page(url:url,title:"",text:String(source.prefix(60_000)),links:[],pictures:[]) }
        let html = Array(source.utf8)
        var words = [UInt8](), links = [WebFetch.Link](), known = Set<String>()
        var pictures = [(rank: Int, one: WebFetch.Picture)](), title = "", link: String?, linkFrom = 0, at = 0
        func picture(_ raw: String?, _ label: String, _ width: Int, _ height: Int, _ kind: String, _ rank: Int) {
            guard pictures.count < 300, let raw, let target = WebFetch.resolve(url,plain(raw)) else { return }
            pictures.append((rank,WebFetch.Picture(url:target,label:String(plain(label).prefix(120)),width:width,height:height,kind:kind)))
        }
        while at < html.count {
            var open = at
            while open < html.count, html[open] != 60 { open += 1 }
            if open > at, words.count < 400_000 { words += html[at..<open] }
            if open == html.count { break }
            if html[open...].starts(with:Array("<!--".utf8)) { at = find("-->",html,open + 4).map { $0 + 3 } ?? html.count; continue }
            guard let tag = mark(html,open) else { at = open + 1; continue }
            at = tag.end
            let v = tag.values
            if !tag.closing, silent.contains(tag.name) || tag.name == "title" {
                let close = find("</" + tag.name,html,at) ?? html.count
                if tag.name == "title", title.isEmpty { title = String(plain(String(decoding:html[at..<close],as:UTF8.self)).prefix(300)) }
                at = close
                continue
            }
            switch tag.name {
            case "a":
                if tag.closing {
                    if let target = link, links.count < 400, let label = plain(String(decoding:words[min(linkFrom,words.count)...],as:UTF8.self)).nonempty, known.insert(target).inserted {
                        links.append(WebFetch.Link(label:String(label.prefix(120)),url:target))
                    }
                    link = nil
                } else { link = v["href"].flatMap { WebFetch.resolve(url,plain($0)) }; linkFrom = words.count }
            case "link":
                let rel = (v["rel"] ?? "").lowercased(), side = side(v["sizes"])
                if drawing(v["href"] ?? "") { break }
                if rel.contains("apple-touch-icon") { picture(v["href"],"Website icon",side,side,"icon",1000 + side) }
                else if rel.split(separator:" ").contains("icon") { picture(v["href"],"Website icon",side,side,"icon",300 + side) }
            case "meta": if v["property"] == "og:image" || v["name"] == "twitter:image" { picture(v["content"],"Preview picture",0,0,"preview",400) }
            case "img":
                let source = v["src"].flatMap { $0.hasPrefix("data:") ? nil : $0.nonempty } ?? v["data-src"]
                    ?? v["srcset"]?.split(separator:",").first?.split(whereSeparator:\.isWhitespace).first.map(String.init)
                // iOS doesn't draw these.
                if drawing(source ?? "") { break }
                let logo = ["src","alt","class","id"].contains { v[$0]?.range(of:"logo",options:.caseInsensitive) != nil }
                // The site's own logo stands near the top. Those further down are often its customers'.
                picture(source,(v["alt"]?.nonempty ?? v["title"] ?? ""),Int(v["width"] ?? "") ?? 0,Int(v["height"] ?? "") ?? 0,logo ? "logo" : "image",(logo ? 700 : 100) + (open < html.count / 4 ? 50 : 0))
            default: break
            }
            if breaks.contains(tag.name) { words.append(10) }
        }
        // Where a page names none, browsers look here too.
        picture("/favicon.ico","Website icon",0,0,"icon",200)
        let body = String(decoding:words,as:UTF8.self).split(separator:"\n").map { plain(String($0)) }.filter { !$0.isEmpty }.joined(separator:"\n")
        var seen = Set<String>()
        let best = pictures.enumerated().sorted { $0.element.rank == $1.element.rank ? $0.offset < $1.offset : $0.element.rank > $1.element.rank }
            .map(\.element.one).filter { seen.insert($0.url).inserted }
        return WebFetch.Page(url:url,title:title,text:String(body.prefix(60_000)),links:links,pictures:Array(best.prefix(40)))
    }

    static func side(_ sizes: String?) -> Int { (sizes ?? "").lowercased().split(separator:" ").compactMap { Int($0.prefix { $0 != "x" }) }.max() ?? 0 }
    static func drawing(_ address: String) -> Bool { address.prefix { $0 != "?" }.lowercased().hasSuffix(".svg") }

    // The search sites

    private static func strip(_ html: String) -> String { plain(html.replacing(#/<[^>]*>/#,with:"")) }
    private static func after(_ text: String, _ mark: String) -> String { text.range(of:mark).map { String(text[$0.upperBound...]) } ?? "" }
    private static func before(_ text: String, _ mark: String) -> String { text.range(of:mark).map { String(text[..<$0.lowerBound]) } ?? text }
    private static func link(_ html: String) -> String? { html.firstMatch(of:#/href="([^"]+)"/#).map { plain(String($0.output.1)) } }

    static func duck(_ html: String) -> [WebFetch.Hit] {
        html.components(separatedBy:"result__a\"").dropFirst().compactMap { part in
            guard let href = link(part) else { return nil }
            let target = href.contains("uddg=") ? before(after(href,"uddg="),"&").removingPercentEncoding ?? "" : href
            // Advertisements lead through the search site itself.
            guard let url = WebFetch.address(target), !target.contains("duckduckgo.com/") else { return nil }
            return WebFetch.Hit(title:strip(before(after(part,">"),"</a>")),url:url,text:String(strip(before(after(after(part,"result__snippet"),">"),"</a>")).prefix(400)))
        }
    }

    static func bing(_ html: String) -> [WebFetch.Hit] {
        html.components(separatedBy:"<li class=\"b_algo\"").dropFirst().compactMap { part in
            let heading = before(after(part,"<h2"),"</h2>")
            guard let href = link(heading) else { return nil }
            var target = href
            if let hit = href.firstMatch(of:#/[?&]u=a1([A-Za-z0-9_\-]+)/#) {
                var code = String(hit.output.1).replacingOccurrences(of:"-",with:"+").replacingOccurrences(of:"_",with:"/")
                while code.count % 4 != 0 { code += "=" }
                target = Data(base64Encoded:code).map { String(decoding:$0,as:UTF8.self) } ?? href
            }
            guard let url = WebFetch.address(target), !url.contains("bing.com/ck/") else { return nil }
            return WebFetch.Hit(title:strip(after(heading,">")),url:url,text:String(strip(before(after(after(part,"<p"),">"),"</p>")).prefix(400)))
        }
    }
}
