import CryptoKit
import Darwin
import Foundation

/// Both targets must be signed for this dedicated App Group. The socket is
/// the only shared filesystem object. Call IDs, keys and pictures stay in RAM.
enum BroadcastWire {
    static let group = "group.app.shenzhen.messenger.screen"
    static let bundle = "app.shenzhen.messenger.ScreenBroadcast"
    static var socketURL: URL? {
        FileManager.default.containerURL(forSecurityApplicationGroupIdentifier:group)?.appendingPathComponent("sz.s")
    }

    enum Failure: Error { case closed, invalid }

    static func rotation(_ orientation: Int) -> Int? {
        switch orientation {
        case 1: return 0
        case 3: return 180
        case 6: return 90
        case 8: return 270
        default: return nil
        }
    }

    struct Settings: Codable {
        let codec: String
        let rate: Int
        let key: Bool
        let udp: Bool
        let paused: Bool
        let probing: Bool
        let radio: Bool
        let bytes: Int
        let textPriority: Bool
    }

    /// A descriptor is owned until the last callback releases its reference.
    /// shutdown interrupts blocked I/O without racing a recycled descriptor.
    final class Socket {
        let descriptor: Int32
        init(_ value: Int32 = Darwin.socket(AF_UNIX,SOCK_STREAM,0)) throws {
            guard value >= 0 else { throw Failure.closed }
            var yes: Int32 = 1
            var timeout = timeval(tv_sec:3,tv_usec:0)
            guard setsockopt(value,SOL_SOCKET,SO_NOSIGPIPE,&yes,socklen_t(MemoryLayout.size(ofValue:yes))) == 0,
                  setsockopt(value,SOL_SOCKET,SO_RCVTIMEO,&timeout,socklen_t(MemoryLayout.size(ofValue:timeout))) == 0,
                  setsockopt(value,SOL_SOCKET,SO_SNDTIMEO,&timeout,socklen_t(MemoryLayout.size(ofValue:timeout))) == 0 else {
                Darwin.close(value)
                throw Failure.closed
            }
            descriptor = value
        }
        deinit { Darwin.close(descriptor) }
        func stop() { shutdown(descriptor,SHUT_RDWR) }

        private func address(_ url: URL, operation: (Int32,UnsafePointer<sockaddr>,socklen_t)->Int32) throws {
            var address = sockaddr_un()
            let path = Array(url.path.utf8) + [0]
            guard path.count <= MemoryLayout.size(ofValue:address.sun_path) else { throw Failure.invalid }
            address.sun_family = sa_family_t(AF_UNIX)
            address.sun_len = UInt8(MemoryLayout<sockaddr_un>.size)
            withUnsafeMutableBytes(of:&address.sun_path) { $0.copyBytes(from:path) }
            let result = withUnsafePointer(to:&address) { pointer in
                pointer.withMemoryRebound(to:sockaddr.self,capacity:1) {
                    operation(descriptor,$0,socklen_t(MemoryLayout<sockaddr_un>.size))
                }
            }
            guard result == 0 else { throw Failure.closed }
        }

        func listen(at url: URL) throws {
            // Only the foreground call owner creates or removes the listener.
            Darwin.unlink(url.path)
            try address(url,operation:Darwin.bind)
            guard chmod(url.path,0o600) == 0, Darwin.listen(descriptor,1) == 0,
                  fcntl(descriptor,F_SETFL,O_NONBLOCK) == 0 else { throw Failure.closed }
        }
        func accept() throws -> Socket {
            let peer = try Socket(Darwin.accept(descriptor,nil,nil))
            guard fcntl(peer.descriptor,F_SETFL,0) == 0 else { throw Failure.closed }
            return peer
        }
        func connect(to url: URL) throws { try address(url,operation:Darwin.connect) }

        fileprivate func write(_ bytes: Data) throws {
            try bytes.withUnsafeBytes { raw in
                var sent = 0
                while sent < raw.count {
                    let count = Darwin.send(descriptor,raw.baseAddress!.advanced(by:sent),raw.count - sent,0)
                    if count < 0 && errno == EINTR { continue }
                    guard count > 0 else { throw Failure.closed }
                    sent += count
                }
            }
        }
        fileprivate func read(_ size: Int) throws -> Data {
            var bytes = Data(count:size)
            try bytes.withUnsafeMutableBytes { raw in
                var received = 0
                while received < size {
                    let count = Darwin.recv(descriptor,raw.baseAddress!.advanced(by:received),size - received,0)
                    if count < 0 && errno == EINTR { continue }
                    guard count > 0 else { throw Failure.closed }
                    received += count
                }
            }
            return bytes
        }
    }

    /// One request and one reply at a time. The signed App Group is the
    /// authorization boundary. Independent ephemeral keys protect the two
    /// directions, including against replay across calls or within one call.
    final class Channel {
        /// The largest picture as text, with its fields.
        static let most = VideoPacket.limit * 4 / 3 + 5_000
        let socket: Socket
        private let outgoing: SymmetricKey
        private let incoming: SymmetricKey
        private var sent: UInt64 = 0
        private var received: UInt64 = 0

        init(_ socket: Socket, host: Bool) throws {
            self.socket = socket
            let key = Curve25519.KeyAgreement.PrivateKey()
            try socket.write(key.publicKey.rawRepresentation)
            let remote = try Curve25519.KeyAgreement.PublicKey(rawRepresentation:socket.read(32))
            let shared = try key.sharedSecretFromKeyAgreement(with:remote)
            func derive(_ direction: String) -> SymmetricKey {
                shared.hkdfDerivedSymmetricKey(using:SHA256.self,salt:Data("SZ Chat ReplayKit v1".utf8),
                                               sharedInfo:Data(direction.utf8),outputByteCount:32)
            }
            outgoing = derive(host ? "control" : "video")
            incoming = derive(host ? "video" : "control")
        }

        private func data<T: FixedWidthInteger>(_ value: T) -> Data {
            withUnsafeBytes(of:value.bigEndian) { Data($0) }
        }

        func send(_ clear: Data) throws {
            guard clear.count <= Self.most,
                  let record = try AES.GCM.seal(clear,using:outgoing,authenticating:data(sent)).combined
            else { throw Failure.invalid }
            try socket.write(data(UInt32(record.count)) + record)
            sent += 1
        }
        func receive(maximum: Int) throws -> Data {
            let header = try socket.read(4)
            let length = header.withUnsafeBytes { Int($0.loadUnaligned(as:UInt32.self).bigEndian) }
            guard length >= 28, length <= maximum + 28 else { throw Failure.invalid }
            let record = try AES.GCM.SealedBox(combined:socket.read(length))
            let clear = try AES.GCM.open(record,using:incoming,authenticating:data(received))
            received += 1
            return clear
        }
    }
}
