import AVFoundation
import ReplayKit

// Reuse the exact same packet framing, pressure feedback, text priority and
// hardware encoders as the camera. No Friends account, microphone or network.
typealias JSON = [String:Any]
extension Dictionary where Key == String, Value == Any {
    func text(_ key: String) -> String { self[key] as? String ?? "" }
}

final class SampleHandler: RPBroadcastSampleHandler {
    private let sender = VideoSender()
    private let lock = NSLock()
    private var socket: BroadcastWire.Socket?
    private var finished = false
    private var paused = false
    private var configured = false
    private var textPriority = true

    override func broadcastStarted(withSetupInfo setupInfo: [String:NSObject]?) {
        sender.failure = { [weak self] _ in self?.stop(notify:true) }
        DispatchQueue.global(qos:.userInitiated).async { [weak self] in self?.serve() }
    }

    private func serve() {
        do {
            guard let url = BroadcastWire.socketURL else { throw BroadcastWire.Failure.closed }
            let peer = try BroadcastWire.Socket()
            lock.withLock { socket = peer }
            guard !lock.withLock({ finished }) else { return }
            // Never reconnect to a subsequent call. Starting from Control
            // Center without a live, explicitly armed picker must fail.
            try peer.connect(to:url)
            let channel = try BroadcastWire.Channel(peer,host:false)
            while !lock.withLock({ finished }) {
                let control = try JSONDecoder().decode(BroadcastWire.Settings.self,from:channel.receive(maximum:1024))
                guard let codec = VideoFormat(rawValue:control.codec), codec != .av1 else { throw BroadcastWire.Failure.invalid }
                let suspended = lock.withLock { paused }
                sender.select(codec)
                sender.feedback(VideoBudget(rate:control.rate,key:control.key,udp:control.udp,
                                            paused:suspended || control.paused,probing:control.probing,
                                            radio:control.radio,frameBytes:control.bytes,most:control.bytes))
                lock.withLock {
                    textPriority = control.textPriority
                    configured = !suspended && !control.paused
                }
                var reply = Data()
                if !suspended, let frame = sender.take(), frame.codec == codec {
                    var fields = JSON()
                    frame.attach(to:&fields,kind:.screen)
                    reply = try JSONSerialization.data(withJSONObject:fields)
                }
                try channel.send(reply)
            }
        } catch { stop(notify:true) }
    }

    override func processSampleBuffer(_ sampleBuffer: CMSampleBuffer, with sampleBufferType: RPSampleBufferType) {
        guard sampleBufferType == .video,
              let image = CMSampleBufferGetImageBuffer(sampleBuffer) else { return }
        let state = lock.withLock { (configured && !paused && !finished,textPriority) }
        guard state.0 else { return }
        let raw = CMGetAttachment(sampleBuffer,key:RPVideoSampleOrientationKey as CFString,
                                  attachmentModeOut:nil) as? NSNumber
        guard let angle = BroadcastWire.rotation(raw?.intValue ?? 1) else { return }
        // ReplayKit's image is borrowed only for this callback.
        sender.queue.sync {
            sender.encode(image,rotation:angle,screen:true,textPriority:state.1)
        }
    }

    override func broadcastPaused() {
        lock.withLock { paused = true; configured = false }
        sender.select(nil)
    }
    override func broadcastResumed() { lock.withLock { paused = false } }
    override func broadcastFinished() { stop(notify:false) }

    private func stop(notify: Bool) {
        lock.lock()
        guard !finished else { lock.unlock(); return }
        finished = true
        let peer = socket
        socket = nil
        lock.unlock()
        peer?.stop()
        sender.stop()
        if notify {
            DispatchQueue.main.async {
                self.finishBroadcastWithError(NSError(domain:"SZChatBroadcast",code:1,
                    userInfo:[NSLocalizedDescriptionKey:"Screen sharing ended. Start it from an active SZ Chat call."]))
            }
        }
    }
}
