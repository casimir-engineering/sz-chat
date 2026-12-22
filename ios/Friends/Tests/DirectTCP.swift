import Foundation
import Network

// Only DirectTCPPath and NetworkEvent from the generated phone plugin participate
// in this test. The unrelated browser's hooks must never be reached.
struct Channel {
    func send<T: Encodable>(_ event: T) throws { fatalError("Discovery must be inactive") }
}
enum ConnectionEnd {
    static func add(_ connection: NWConnection, channel: Channel) -> UInt64 { fatalError("No plugin streams") }
}

@main
struct TCPProbe {
    static func main() throws {
        precondition(DirectTCPPath.numericPeer(.hostPort(host:"example.invalid",port:443)) == nil)
        precondition(DirectTCPPath.numericPeer(.hostPort(host:"fe80::1",port:8080)) == nil)
        precondition(DirectTCPPath.numericPeer(.hostPort(host:"2001:db8::1",port:8090)) == "[2001:db8:0:0:0:0:0:1]:8090")
        precondition(DirectTCPPath.numericPeer(nil) == nil)
        let queue = DispatchQueue(label:"app.shenzhen.messenger.tcp-test")
        let done = DispatchSemaphore(value:0)
        let params = NWParameters.tcp
        params.preferNoProxies = true
        params.requiredLocalEndpoint = .hostPort(host:"127.0.0.1",port:.any)
        let listener = try NWListener(using:params)
        var streams = [NWConnection]()
        func check(_ connection: NWConnection, _ kind: String) {
            streams.append(connection)
            connection.stateUpdateHandler = { state in
                guard case .ready = state else { return }
                let path = DirectTCPPath(connection)
                let event = NetworkEvent(kind:kind, stream:1, directTcp:path.tcp, directAddress:path.address)
                let data = try! JSONEncoder().encode(event)
                let result = try! JSONSerialization.jsonObject(with:data) as! [String:Any]
                precondition(result["directTcp"] as? Bool == true)
                precondition((result["directAddress"] as? String)?.hasPrefix("127.0.0.1:") == true)
                done.signal()
            }
            connection.start(queue:queue)
        }
        listener.newConnectionHandler = { check($0, "accepted") }
        listener.stateUpdateHandler = { state in
            guard case .ready = state, let port = listener.port else { return }
            check(NWConnection(host:"127.0.0.1",port:port,using:.tcp), "opened")
        }
        listener.start(queue:queue)
        for _ in 0..<2 { precondition(done.wait(timeout:.now()+5) == .success) }
        queue.sync { streams.forEach { $0.cancel() }; listener.cancel() }
        print("Loopback NWConnection accepted and opened events include direct TCP and numeric peer endpoints")
    }
}
