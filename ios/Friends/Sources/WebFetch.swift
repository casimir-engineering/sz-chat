import Foundation
import ImageIO

/// Pages and pictures from the public web. Only https, only public addresses, no cookies, no scripts, nothing kept, and
/// nothing in a request about the person or the phone. What comes back is data from strangers.
enum WebFetch {
    /// `text` can be shown to the person.
    struct Failure: Error {
        let text: String
        init(_ text: String) { self.text = text }
    }
    struct Hit { let title: String, url: String, text: String }
    struct Link { let label: String, url: String }
    /// `kind`: icon, logo, preview or image.
    struct Picture { let url: String, label: String, width: Int, height: Int, kind: String }
    /// `pictures`: those most likely to stand for the site come first.
    struct Page { let url: String, title: String, text: String, links: [Link], pictures: [Picture] }
    private struct Answer { let url: String, type: String, bytes: Data }

    private static let client = "Mozilla/5.0 (compatible; SZChat)"
    private static let page = 2 << 20, picture = 8 << 20, hops = 5

    // Addresses

    /// The address as it may be opened, or nil.
    static func address(_ raw: String) -> String? {
        var text = raw.trimmingCharacters(in:.whitespacesAndNewlines)
        guard text.count <= 2000, !text.isEmpty else { return nil }
        if !text.contains("://") { text = "https://" + text }
        if text.lowercased().hasPrefix("http://") { text = "https://" + text.dropFirst(7) }
        guard let parts = URLComponents(string:text), parts.scheme?.lowercased() == "https", parts.percentEncodedUser == nil, parts.percentEncodedPassword == nil,
              [nil,443].contains(parts.port), var host = parts.encodedHost?.lowercased() else { return nil }
        while host.hasSuffix(".") { host.removeLast() }
        // Names only. A number could be a device at home, written in one of many ways.
        guard host.contains("."), !host.contains(":"), !host.contains("%"), host.split(separator:".").last?.contains(where:\.isLetter) == true,
              !["local","localhost","internal","lan","home","arpa","test","invalid","onion"].contains(where:{ host.hasSuffix("." + $0) }) else { return nil }
        let result = "https://" + host + (parts.percentEncodedPath.nonempty ?? "/") + (parts.percentEncodedQuery.map { "?" + $0 } ?? "")
        return URL(string:result) == nil ? nil : result
    }

    static func host(_ address: String) -> String {
        let host = URL(string:address)?.host() ?? ""
        return host.hasPrefix("www.") ? String(host.dropFirst(4)) : host
    }

    /// A link on a page, as an address that may be opened.
    static func resolve(_ base: String, _ link: String) -> String? {
        let clean = link.trimmingCharacters(in:.whitespacesAndNewlines).replacingOccurrences(of:" ",with:"%20")
        guard !clean.isEmpty, !clean.hasPrefix("#"), let from = URL(string:base), let full = URL(string:clean,relativeTo:from)?.absoluteString,
              ["https://","http://"].contains(where:full.lowercased().hasPrefix) else { return nil }
        return address(full)
    }

    /// With a VPN, names can lead to stand-in addresses that only the VPN understands.
    static func isPublic(_ b: [UInt8], vpn: Bool) -> Bool {
        if b.count == 4 {
            switch (b[0],b[1],b[2]) {
            case (0,_,_),(10,_,_),(127,_,_),(224...,_,_),(100,64...127,_),(169,254,_),(172,16...31,_),(192,168,_),(192,0,0),(192,0,2),(198,51,100),(203,0,113): return false
            case (198,18...19,_): return vpn
            default: return true
            }
        }
        guard b.count == 16 else { return false }
        // Networks with IPv6 only reach the others this way: the last four say where.
        if Array(b[0..<12]) == [0,0x64,0xff,0x9b,0,0,0,0,0,0,0,0] { return isPublic(Array(b[12...]),vpn:vpn) }
        if b[0] == 0xfc && b[1] == 0 { return vpn }
        // Only global addresses, and none that carries another address inside.
        return b[0] & 0xe0 == 0x20 && !(b[0] == 0x20 && b[1] == 0x02) && !(b[0] == 0x20 && b[1] == 0x01 && (b[2] == 0 && b[3] == 0 || b[2] == 0x0d && b[3] == 0xb8))
    }

    private static func vpn() -> Bool {
        let all = CFNetworkCopySystemProxySettings()?.takeRetainedValue() as? [String:Any]
        return (all?["__SCOPED__"] as? [String:Any])?.keys.contains { name in ["utun","ipsec","ppp","tap","tun"].contains(where:name.hasPrefix) } == true
    }

    private static func found(_ host: String) async -> [[UInt8]] {
        await withCheckedContinuation { next in
            DispatchQueue.global(qos:.userInitiated).async {
                var wish = addrinfo(), list: UnsafeMutablePointer<addrinfo>?
                wish.ai_socktype = SOCK_STREAM
                guard getaddrinfo(host,"443",&wish,&list) == 0 else { next.resume(returning:[]); return }
                defer { freeaddrinfo(list) }
                var result = [[UInt8]](), at = list
                while let one = at?.pointee {
                    if one.ai_family == AF_INET {
                        one.ai_addr.withMemoryRebound(to:sockaddr_in.self,capacity:1) { place in withUnsafeBytes(of:place.pointee.sin_addr) { result.append(Array($0)) } }
                    } else if one.ai_family == AF_INET6 {
                        one.ai_addr.withMemoryRebound(to:sockaddr_in6.self,capacity:1) { place in withUnsafeBytes(of:place.pointee.sin6_addr) { result.append(Array($0)) } }
                    } else { result.append([]) }
                    at = one.ai_next
                }
                next.resume(returning:result)
            }
        }
    }

    // Fetching

    /// Takes in one answer up to a limit. Follows nothing by itself.
    private final class Taker: NSObject, URLSessionDataDelegate, @unchecked Sendable {
        private let limit: Int, cut: Bool
        private let lock = NSLock()
        private var data = Data(), response: HTTPURLResponse?, waiting: CheckedContinuation<(HTTPURLResponse,Data),Error>?

        init(_ limit: Int, cut: Bool) { self.limit = limit; self.cut = cut }

        func wait(_ next: CheckedContinuation<(HTTPURLResponse,Data),Error>) { lock.withLock { waiting = next } }
        private func end(_ result: Result<(HTTPURLResponse,Data),Error>) {
            let next = lock.withLock { defer { waiting = nil }; return waiting }
            next?.resume(with:result)
        }

        func urlSession(_ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse, newRequest request: URLRequest,
                        completionHandler: @escaping (URLRequest?) -> Void) { completionHandler(nil) }

        func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive response: URLResponse, completionHandler: @escaping (URLSession.ResponseDisposition) -> Void) {
            guard let http = response as? HTTPURLResponse else { completionHandler(.cancel); return }
            self.response = http
            // Only a good answer is worth reading.
            if http.statusCode != 200 { end(.success((http,Data()))); completionHandler(.cancel); return }
            completionHandler(.allow)
        }

        func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive more: Data) {
            guard data.count + more.count > limit else { data.append(more); return }
            if cut, let response { data.append(more.prefix(limit - data.count)); end(.success((response,data))) } else { end(.failure(Failure("This picture is too large."))) }
            dataTask.cancel()
        }

        func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
            if let error { end(.failure(error)) } else if let response { end(.success((response,data))) } else { end(.failure(URLError(.badServerResponse))) }
        }
    }

    private static func once(_ url: URL, _ accept: String, _ limit: Int, cut: Bool) async throws -> (HTTPURLResponse,Data) {
        let config = URLSessionConfiguration.ephemeral
        config.urlCache = nil
        config.urlCredentialStorage = nil
        config.httpCookieStorage = nil
        config.httpShouldSetCookies = false
        config.connectionProxyDictionary = [:]
        config.timeoutIntervalForRequest = 15
        config.timeoutIntervalForResource = 35
        var request = URLRequest(url:url,cachePolicy:.reloadIgnoringLocalCacheData,timeoutInterval:15)
        request.httpShouldHandleCookies = false
        // iOS's own would name the version of the system. The language is the person's.
        request.setValue(client,forHTTPHeaderField:"User-Agent")
        request.setValue(accept,forHTTPHeaderField:"Accept")
        request.setValue("en",forHTTPHeaderField:"Accept-Language")
        let taker = Taker(limit,cut:cut), session = URLSession(configuration:config,delegate:taker,delegateQueue:nil)
        defer { session.invalidateAndCancel() }
        let task = session.dataTask(with:request)
        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { next in
                taker.wait(next)
                task.resume()
            }
        } onCancel: { task.cancel() }
    }

    /// `cut`: a longer answer is used up to `limit` instead of refused. `within`: no other website may be asked instead.
    private static func get(_ raw: String, _ accept: String, _ limit: Int, cut: Bool, within: String? = nil) async throws -> Answer {
        guard var next = address(raw) else { throw Failure("This address can’t be opened. Only public https pages can.") }
        let vpn = vpn()
        do {
            for _ in 0...hops {
                try Task.checkCancellation()
                guard let url = URL(string:next), let host = url.host() else { throw Failure("This address can’t be opened.") }
                if let within, host != within, !host.hasSuffix("." + within) { throw Failure("No answer") }
                // A device at home can't answer in the name of a website: it has no certificate for it. So looking once, before, is enough.
                let places = await found(host)
                if places.isEmpty { throw Failure("The website can’t be reached.") }
                guard places.allSatisfy({ isPublic($0,vpn:vpn) }) else { throw Failure("\(host) isn’t a public website.") }
                let (http,data) = try await once(url,accept,limit,cut:cut)
                switch http.statusCode {
                case 200: return Answer(url:next,type:(http.value(forHTTPHeaderField:"Content-Type") ?? "").lowercased(),bytes:data)
                case 301,302,303,307,308:
                    guard let target = http.value(forHTTPHeaderField:"Location") else { throw Failure("\(host) didn’t answer properly.") }
                    guard let further = resolve(next,target) else { throw Failure("\(host) leads to an address that can’t be opened.") }
                    next = further
                case 404,410: throw Failure("\(host) has no such page.")
                case 401,403,429: throw Failure("\(host) doesn’t let apps read this page.")
                default: throw Failure("\(host) didn’t answer properly.")
                }
            }
            throw Failure("This address leads in circles.")
        } catch let error as Failure { throw error }
        catch {
            try Task.checkCancellation()
            throw Failure((error as? URLError)?.code == .timedOut ? "The website took too long to answer." : "The website can’t be reached.")
        }
    }

    static func open(_ url: String) async throws -> Page {
        let answer = try await get(url,"text/html,application/xhtml+xml,text/plain;q=0.8",page,cut:true)
        if answer.type.hasPrefix("image/") { return Page(url:answer.url,title:"",text:"",links:[],pictures:[Picture(url:answer.url,label:"",width:0,height:0,kind:"image")]) }
        guard answer.type.isEmpty || answer.type.hasPrefix("text/") || answer.type.contains("html") || answer.type.contains("xml") else { throw Failure("This isn’t a page that can be read.") }
        return WebReader.read(answer.url,decode(answer),plain:answer.type.contains("text/plain"))
    }

    /// The text of a page or of a service's answer as it came, for those who know its form.
    static func source(_ url: String, within: String? = nil) async throws -> String {
        let answer = try await get(url,"text/html,application/json;q=0.9,application/xml;q=0.8,text/plain;q=0.7",page,cut:true,within:within)
        guard answer.type.hasPrefix("text/") || ["html","xml","json"].contains(where:answer.type.contains) else { throw Failure("This isn’t a page that can be read.") }
        return decode(answer)
    }

    /// The bytes of a picture.
    static func image(_ url: String) async throws -> Data {
        let answer = try await get(url,"image/png,image/jpeg,image/webp,image/*;q=0.8",picture,cut:false)
        guard CGImageSourceCreateWithData(answer.bytes as CFData,nil).map({ CGImageSourceGetCount($0) > 0 }) == true else { throw Failure("This isn’t a picture that can be used.") }
        return answer.bytes
    }

    private static func decode(_ answer: Answer) -> String {
        let head = String(decoding:answer.bytes.prefix(2048),as:UTF8.self), form = #/charset=["']?([A-Za-z0-9_:.\-]+)/#.ignoresCase()
        if let name = (answer.type.firstMatch(of:form) ?? head.firstMatch(of:form)).map({ String($0.output.1) }), name.lowercased() != "utf-8" {
            let code = CFStringConvertIANACharSetNameToEncoding(name as CFString)
            if code != kCFStringEncodingInvalidId, let text = String(data:answer.bytes,encoding:String.Encoding(rawValue:CFStringConvertEncodingToNSStringEncoding(code))) { return text }
        }
        return String(decoding:answer.bytes,as:UTF8.self)
    }

    // Searching

    static func coded(_ words: String) -> String {
        words.addingPercentEncoding(withAllowedCharacters:.alphanumerics.intersection(CharacterSet(charactersIn:"\u{0}"..."\u{7f}"))) ?? ""
    }

    /// A site that wants to know whether a person asks gave no answer. That is never got around.
    static func asksWho(_ page: String) -> Bool { ["anomaly-modal","captcha","turnstile"].contains { page.range(of:$0,options:.caseInsensitive) != nil } }

    /// The first search site that answers with something. The second starts a moment later: where the first can't be
    /// reached at all, nobody should have to wait for it to give up.
    static func search(_ query: String, limit: Int = 8) async throws -> [Hit] {
        let words = coded(String(query.trimmingCharacters(in:.whitespaces).prefix(300)))
        @Sendable func ask(_ address: String, _ site: String, _ read: (String) -> [Hit]) async -> [Hit]? {
            guard let page = try? await source(address,within:site) else { return nil }
            let hits = read(page)
            return hits.isEmpty && asksWho(page) ? nil : hits
        }
        let first = Task { await ask("https://html.duckduckgo.com/html/?q=" + words,"duckduckgo.com",WebReader.duck) }
        let second = Task { () -> [Hit]? in
            // Sooner if the first has nothing.
            await withTaskGroup(of:Void.self) { group in
                group.addTask { if await first.value?.isEmpty == false { try? await Task.sleep(for:.seconds(2)) } }
                group.addTask { try? await Task.sleep(for:.seconds(2)) }
                await group.next()
                group.cancelAll()
            }
            return Task.isCancelled ? nil : await ask("https://www.bing.com/search?q=" + words,"bing.com",WebReader.bing)
        }
        defer { first.cancel(); second.cancel() }
        return try await withTaskCancellationHandler {
            try await withThrowingTaskGroup(of:[Hit]?.self) { group in
                group.addTask { await first.value }
                group.addTask { await second.value }
                group.addTask { try await Task.sleep(for:.seconds(16)); return nil }
                var answered = false, left = 2
                while left > 0, let hits = try await group.next() {
                    if let hits, !hits.isEmpty {
                        group.cancelAll()
                        var seen = Set<String>()
                        return Array(hits.filter { seen.insert($0.url).inserted }.prefix(limit))
                    }
                    answered = answered || hits != nil
                    left -= 1
                }
                group.cancelAll()
                try Task.checkCancellation()
                if !answered { throw Failure("The web search can’t be reached.") }
                return []
            }
        } onCancel: { first.cancel(); second.cancel() }
    }
}
