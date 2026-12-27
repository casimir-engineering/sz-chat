import Foundation

/// Main-queue owner of one call's one-use listener. The encoder runs in the
/// upload extension. At most one control request and one frame are pending.
final class BroadcastHost {
    static let available: Bool = {
        guard let plugins = Bundle.main.builtInPlugInsURL,
              Bundle(url:plugins.appendingPathComponent("ScreenBroadcast.appex"))?.bundleIdentifier == BroadcastWire.bundle
        else { return false }
        return BroadcastWire.socketURL != nil
    }()

    let callID: String
    var started: (() -> Void)?
    var ended: (() -> Void)?
    var textPriority: Bool
    private let queue = DispatchQueue(label:"app.shenzhen.messenger.broadcast",qos:.userInitiated)
    private let url: URL
    private var listener: DispatchSourceRead?
    private var socket: BroadcastWire.Socket?
    private var channel: BroadcastWire.Channel?
    private var stopped = false
    private var requesting = false
    private var needsKey = true
    private var pending: VideoPacket?
    private var startedAt: TimeInterval?
    private let deadline = ProcessInfo.processInfo.systemUptime + 45

    init(callID: String, textPriority: Bool, url: URL? = BroadcastWire.socketURL) throws {
        guard !callID.isEmpty, let url else { throw BroadcastWire.Failure.invalid }
        self.callID = callID
        self.textPriority = textPriority
        self.url = url
        let server = try BroadcastWire.Socket()
        try server.listen(at:url)
        let source = DispatchSource.makeReadSource(fileDescriptor:server.descriptor,queue:.main)
        listener = source
        source.setEventHandler { [weak self] in self?.accept(server) }
        source.setCancelHandler { _ = server }
        source.resume()
        DispatchQueue.main.asyncAfter(deadline:.now()+45) { [weak self] in
            guard let self, self.startedAt == nil else { return }
            self.fail()
        }
    }

    private func closeListener() {
        guard let listener else { return }
        listener.cancel()
        self.listener = nil
        unlink(url.path)
    }

    private func accept(_ server: BroadcastWire.Socket) {
        guard !stopped, listener != nil, ProcessInfo.processInfo.systemUptime < deadline,
              let peer = try? server.accept() else { fail(); return }
        closeListener()
        socket = peer
        queue.async { [weak self] in
            let pipe = try? BroadcastWire.Channel(peer,host:true)
            DispatchQueue.main.async {
                guard let self, !self.stopped else { return }
                guard let pipe, ProcessInfo.processInfo.systemUptime < self.deadline else { self.fail(); return }
                self.channel = pipe
                self.startedAt = ProcessInfo.processInfo.systemUptime
                self.started?()
            }
        }
    }

    /// Pull only in response to a fresh poll from this exact accepted call.
    /// No encoded frame is carried across a budget drop or a codec change.
    func take(callID: String, budget: VideoBudget, codec: VideoFormat) -> VideoPacket? {
        guard !stopped, self.callID == callID else { stop(); return nil }
        guard let channel else { return nil }
        var frame = pending
        pending = nil
        if let packet = frame, budget.paused || packet.codec != codec || packet.bytes.count > budget.frameBytes {
            frame = nil
            needsKey = true
        }
        needsKey = needsKey || budget.key
        if !requesting {
            requesting = true
            let settings = BroadcastWire.Settings(codec:codec.rawValue,rate:budget.rate,key:needsKey,udp:budget.udp,
                paused:budget.paused,probing:budget.probing,radio:budget.radio,bytes:budget.frameBytes,textPriority:textPriority)
            needsKey = false
            queue.async { [weak self] in
                do {
                    try channel.send(JSONEncoder().encode(settings))
                    let data = try channel.receive(maximum:BroadcastWire.Channel.most)
                    var received: VideoPacket?
                    if !data.isEmpty {
                        guard let fields = try JSONSerialization.jsonObject(with:data) as? JSON,
                              fields.text("video_kind") == "screen",
                              let packet = VideoPacket(frame:fields), packet.codec == codec,
                              VideoFormat.dimensions(packet.width,packet.height),
                              let access = AnnexB.unpack(packet.bytes,codec:codec), access.key == packet.key
                        else { throw BroadcastWire.Failure.invalid }
                        received = packet
                    }
                    let result = received
                    DispatchQueue.main.async {
                        guard let self, !self.stopped else { return }
                        self.requesting = false
                        self.pending = result
                    }
                } catch { DispatchQueue.main.async { self?.fail() } }
            }
        }
        return frame
    }

    private func fail() {
        guard !stopped else { return }
        let callback = ended
        stop()
        callback?()
    }

    func stop() {
        guard !stopped else { return }
        stopped = true
        closeListener()
        socket?.stop()
        socket = nil
        channel = nil
        pending = nil
        started = nil
        ended = nil
    }
}
