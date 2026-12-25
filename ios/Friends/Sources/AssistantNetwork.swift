import Foundation

/// No redirects, persistent caches, cookies or shared URL credentials.
private final class RouterDelegate: NSObject, URLSessionTaskDelegate, @unchecked Sendable {
    private let lock = NSLock()
    private var connected = false
    /// Something was sent, so there is a connection.
    var sent: Bool { lock.withLock { connected } }

    func urlSession(_ session: URLSession, task: URLSessionTask, didSendBodyData bytes: Int64, totalBytesSent: Int64,
                    totalBytesExpectedToSend: Int64) {
        lock.withLock { connected = true }
    }

    func urlSession(_ session: URLSession, task: URLSessionTask,
                    willPerformHTTPRedirection response: HTTPURLResponse, newRequest request: URLRequest,
                    completionHandler: @escaping (URLRequest?) -> Void) {
        completionHandler(nil)
    }
}

enum AssistantNetwork {
    enum Failure: Error {
        case invalidKey, forbidden, credit, busy(Int?), refused, malformed, tooLarge, invalidReply, offline

        var text: String {
            switch self {
            case .invalidKey: return "OpenRouter doesn’t accept your key."
            case .credit: return "Your OpenRouter credit is used up."
            case .busy: return "OpenRouter is busy. Try again in a moment."
            case .refused, .malformed, .forbidden: return "OpenRouter couldn’t run this model with the required privacy settings. Choose another model."
            case .tooLarge: return "This message is too large. Remove a file or a picture."
            case .invalidReply: return "The reply was incomplete or invalid. Nothing changed."
            case .offline: return "Couldn’t reach OpenRouter. Check your connection."
            }
        }
    }

    /// `task`: a step of a longer one with tools. Else the answer has a given form.
    /// `pictures`: some go with it.
    static func request(body: JSON, key: String, task: Bool = false, pictures: Bool = false) throws -> URLRequest {
        guard (1...512).contains(key.utf8.count), key.utf8.allSatisfy({ (33...126).contains($0) }) else {
            throw Failure.invalidKey
        }
        let provider = body.object("provider")
        guard provider.text("data_collection") == "deny", provider.flag("zdr"), provider.flag("require_parameters"),
              task ? !body.rows("tools").isEmpty : body.object("response_format").text("type") == "json_schema", body["stream"] as? Bool == false,
              !body.rows("messages").isEmpty, !body.text("model").isEmpty,
              let encoded = try? JSONSerialization.data(withJSONObject:body,options:.withoutEscapingSlashes),
              task || pictures || encoded.count <= 262_144 else { throw Failure.refused }
        guard encoded.count <= 48_000_000 else { throw Failure.tooLarge }
        var request = URLRequest(url:URL(string:"https://openrouter.ai/api/v1/chat/completions")!,
                                 cachePolicy:.reloadIgnoringLocalCacheData, timeoutInterval:task || pictures ? 180 : 60)
        request.httpMethod = "POST"
        request.setValue("application/json", forHTTPHeaderField:"Content-Type")
        request.setValue("Bearer " + key, forHTTPHeaderField:"Authorization")
        request.httpShouldHandleCookies = false
        request.httpBody = encoded
        return request
    }

    static func parse(_ data: Data) throws -> String {
        guard let envelope = try? JSONSerialization.jsonObject(with:data) as? JSON,
              let first = envelope.rows("choices").first, first.text("finish_reason") == "stop",
              let content = first.object("message")["content"] as? String, !content.isEmpty,
              content.unicodeScalars.count <= 131072 else { throw Failure.invalidReply }
        return content
    }

    static func send(body: JSON, key: String) async throws -> String {
        try parse(try await fetch(try request(body:body,key:key)))
    }

    /// The answer to a question about pictures, with what it cost.
    static func look(_ body: JSON, key: String) async throws -> Data { try await fetch(try request(body:body,key:key,pictures:true),seconds:180) }

    /// The whole answer to one step of a task.
    static func step(_ body: JSON, key: String) async throws -> JSON {
        let data = try await fetch(try request(body:body,key:key,task:true),seconds:240)
        guard let envelope = try? JSONSerialization.jsonObject(with:data) as? JSON else { throw Failure.invalidReply }
        return envelope
    }

    /// The models that can answer the assistant's requests: private ones that use tools and keep to a given form.
    static func models() async throws -> Data {
        var request = URLRequest(url:URL(string:"https://openrouter.ai/api/v1/models?output_modalities=text"
            + "&supported_parameters=structured_outputs,tools&endpoints=/api/v1/chat/completions&zdr=true")!,
            cachePolicy:.reloadIgnoringLocalCacheData,timeoutInterval:20)
        request.httpShouldHandleCookies = false
        return try await fetch(request)
    }

    /// A public list. No key goes with it.
    static func list(_ path: String) async throws -> Data {
        var request = URLRequest(url:URL(string:"https://openrouter.ai/api/v1/" + path)!,cachePolicy:.reloadIgnoringLocalCacheData,timeoutInterval:20)
        request.httpShouldHandleCookies = false
        return try await fetch(request)
    }

    private static func fetch(_ request: URLRequest, seconds: TimeInterval = 90) async throws -> Data {
        let (http,data) = try await answer(request,largest:1048576,seconds:seconds)
        switch http.statusCode {
        case 400: throw Failure.malformed
        case 401: throw Failure.invalidKey
        case 402: throw Failure.credit
        case 403: throw Failure.forbidden
        case 413: throw Failure.tooLarge
        case 429: throw Failure.busy(http.value(forHTTPHeaderField:"Retry-After").flatMap(Int.init))
        case 500...599: throw Failure.busy(nil)
        default: break
        }
        guard http.statusCode == 200, http.expectedContentLength <= 1048576 else { throw Failure.refused }
        guard let data else { throw Failure.invalidReply }
        return data
    }

    /// The body only of a good answer, and only if it isn't larger than allowed.
    static func answer(_ request: URLRequest, largest: Int, seconds: TimeInterval) async throws -> (HTTPURLResponse,Data?) {
        let config = URLSessionConfiguration.ephemeral
        config.urlCache = nil
        config.urlCredentialStorage = nil
        config.httpCookieStorage = nil
        config.httpShouldSetCookies = false
        config.timeoutIntervalForResource = seconds
        let delegate = RouterDelegate()
        let session = URLSession(configuration:config,delegate:delegate,delegateQueue:nil)
        // The answer may take minutes, the connection may not.
        let watch = Task {
            try await Task.sleep(for:.seconds(15))
            if request.httpBody != nil && !delegate.sent { session.invalidateAndCancel() }
        }
        defer { watch.cancel(); session.invalidateAndCancel() }
        let (bytes,response) = try await session.bytes(for:request)
        guard let http = response as? HTTPURLResponse, http.url == request.url else { throw Failure.refused }
        guard http.statusCode == 200, http.expectedContentLength <= largest else { return (http,nil) }
        var data = Data()
        for try await byte in bytes {
            guard data.count < largest else { return (http,nil) }
            data.append(byte)
        }
        return (http,data)
    }
}
