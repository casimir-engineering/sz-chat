import AVFoundation

typealias JSON = [String:Any]

extension Dictionary where Key == String, Value == Any {
    func text(_ key: String) -> String { self[key] as? String ?? "" }
    func flag(_ key: String) -> Bool { self[key] as? Bool ?? false }
}

// One independent prediction chain per additional publisher. Never queue
// stale images behind the main stream or block the audio queue.
private final class DesktopTile {
    let source: VideoSource
    let codec: VideoFormat
    let decoder = VideoDecoder()
    let queue = DispatchQueue(label:"app.shenzhen.szchat.tile",qos:.userInitiated)
    var busy = false
    var needsKey = true
    var received = ProcessInfo.processInfo.systemUptime

    init(_ source: VideoSource, _ codec: VideoFormat) {
        self.source = source
        self.codec = codec
    }
}

@objc(SZMediaSession)
public final class DesktopMedia: NSObject {
    @objc public var event: ((String,String) -> Void)?
    @objc public var image: ((CGImage,String,Bool) -> Void)?
    @objc public var tile: ((CGImage,String) -> Void)?
    private var tiles: [String:DesktopTile] = [:]
    private var stopped = false
    private var audio: DesktopAudioSession?
    private let decode = DispatchQueue(label:"app.shenzhen.szchat.decode",qos:.userInitiated)
    private var support = VideoSupport()
    private var sender: VideoFormat?
    private var receiver: VideoFormat?
    private var decoder: VideoDecoder?
    private var viewing = false
    private var decoding = false
    private var selection = VideoSelection()
    private var remote: VideoKind { selection.current?.kind ?? .off }
    private var missedKeys = 0
    private var waitingForKey = false
    private var lastRequest: TimeInterval = -.infinity
    private var local: VideoKind = .off
    private var budget = VideoBudget()
    private var capture: DesktopCapture?
    private var screen: DesktopScreen?
    private var textPriority = true
    private var sendOff = false

    public override init() {
        super.init()
        decode.async { [weak self] in
            let support = VideoSupport.probe()
            DispatchQueue.main.async { self?.support = support }
        }
    }

    @objc public static func requestMicrophone(_ done: @escaping (Bool) -> Void) {
        AVCaptureDevice.requestAccess(for:.audio) { allowed in
            DispatchQueue.main.async { done(allowed) }
        }
    }

    @objc public func startAudio() {
        guard !stopped, audio == nil else { return }
        let sound = DesktopAudioSession()
        audio = sound
        sound.event = { [weak self] kind, message in self?.event?(kind,message) }
        sound.start()
    }

    @objc public func setMuted(_ muted: Bool) { audio?.setMuted(muted) }

    @objc public func poll() -> Data {
        guard !stopped else { return Data() }
        var fields: JSON = [:]
        support.advertise(&fields)
        if let packet = audio?.take() { fields["audio"] = packet }
        if sendOff {
            fields["video_kind"] = "off"
            sendOff = false
        } else if local != .off, let packet = capture?.sender.take(), packet.codec == sender {
            packet.attach(to:&fields,kind:local)
        }
        let now = ProcessInfo.processInfo.systemUptime
        if ((waitingForKey && decoder != nil) || tiles.values.contains(where:{ $0.needsKey })) &&
            now - lastRequest >= 0.45 {
            fields["video_request_idr"] = true
            lastRequest = now
        }
        return (try? JSONSerialization.data(withJSONObject:fields)) ?? Data()
    }

    @objc public func receive(_ data: Data) {
        guard !stopped, let response = try? JSONSerialization.jsonObject(with:data) as? JSON else { return }
        audio?.receive(response["audio"] as? [String] ?? [],
                       interrupted:response.flag("interrupted") && !response.flag("conference"))
        let ready = response.flag("video_ready") && !response.flag("reconnecting")
        let send = ready ? VideoFormat(rawValue:response.text("video_send_codec")) : nil
        let receive = ready ? VideoFormat(rawValue:response.text("video_receive_codec")) : nil
        sender = send.flatMap { support.send.contains($0) ? $0 : nil }
        capture?.sender.select(sender)
        if send == nil && capture != nil { endVideo() }
        let priority = response["desktop_text_priority"] as? Bool ?? true
        if priority != textPriority {
            textPriority = priority
            capture?.setTextPriority(priority)
        }
        budget = VideoBudget(response)
        capture?.sender.feedback(budget)
        let format = receive.flatMap { support.receive.contains($0) ? $0 : nil }
        let group = response.flag("desktop_group_view") && response.flag("video_gallery") &&
            response.flag("conference_media") && response.flag("conference") && !response.flag("reconnecting")
        let changed = selection.update(response,ready:receive != nil)
        if changed && !group { setViewing(false) }
        // The very first video frame may arrive with the offer. Open its
        // decoder after selection, before consuming this same keyframe.
        let eligible = remote == .screen || (remote == .camera && !response.flag("conference"))
        let present = response.flag("desktop_auto_view") && eligible && screen == nil
        let opening = present && !viewing
        if opening { viewing = true }
        if changed || opening || format != receiver {
            receiver = format
            resetPrimary()
        }
        updateTiles(response,enabled:group && response.flag("desktop_tiles"))
        guard let decoder, remote != .off, screen == nil, let packet = VideoPacket(frame:response),
              packet.codec == receiver else { return }
        guard !decoding else { waitingForKey = true; return }
        if waitingForKey && !packet.key { return }
        decoding = true
        waitingForKey = false
        decode.async { [weak self] in
            let image = decoder.decode(packet)
            DispatchQueue.main.async {
                guard let self, self.decoder === decoder else { return }
                self.decoding = false
                if let image {
                    self.missedKeys = 0
                    self.image?(image,self.remote.rawValue,false)
                } else {
                    self.waitingForKey = true
                    if packet.key { self.missedKeys += 1 }
                    if self.missedKeys >= 2 {
                        self.support.failed(packet.codec,sending:false)
                        self.receiver = nil
                        self.decoder = nil
                        self.waitingForKey = false
                        if self.support.receive.isEmpty {
                            self.setViewing(false)
                            self.event?("viewingFailed","This Mac can’t display the incoming video.")
                        }
                    }
                }
            }
        }
    }

    @objc public func setViewing(_ viewing: Bool) {
        self.viewing = viewing && !stopped && remote != .off && screen == nil
        if !self.viewing { tiles.removeAll() }
        resetPrimary()
    }

    private func resetPrimary() {
        decoding = false
        decoder = nil
        waitingForKey = false
        missedKeys = 0
        guard viewing, remote != .off, receiver != nil else { return }
        decoder = VideoDecoder()
        waitingForKey = true
        lastRequest = -.infinity
    }

    private func updateTiles(_ response: JSON, enabled: Bool) {
        guard enabled, viewing, screen == nil, let main = selection.current else {
            tiles.removeAll()
            return
        }
        let visible = selection.choices.filter { $0.id != main.id }.prefix(3)
        let now = ProcessInfo.processInfo.systemUptime
        tiles = tiles.filter { _, entry in
            visible.contains(entry.source) && now - entry.received < 4.2
        }
        for frame in (response["video_tiles"] as? [JSON] ?? []).prefix(3) {
            let id = frame.text("video_source")
            guard let source = visible.first(where:{ $0.id == id }),
                  source.kind.rawValue == frame.text("video_kind"),
                  source.name == frame.text("video_source_name"),
                  let packet = VideoPacket(frame:frame), support.receive.contains(packet.codec) else { continue }
            if tiles[id]?.codec != packet.codec { tiles[id] = DesktopTile(source,packet.codec) }
            guard let entry = tiles[id] else { continue }
            entry.received = now
            if entry.busy { entry.needsKey = true; continue }
            if entry.needsKey && !packet.key { continue }
            entry.busy = true
            entry.needsKey = false
            entry.queue.async { [weak self] in
                let image = entry.decoder.decode(packet)
                DispatchQueue.main.async {
                    guard let self, self.viewing, self.tiles[id] === entry else { return }
                    entry.busy = false
                    if let image { self.tile?(image,id) }
                    else { entry.needsKey = true }
                }
            }
        }
    }

    @objc public func setVideo(_ kind: String) {
        guard !stopped else { return }
        let next = VideoKind(rawValue:kind) ?? .off
        endVideo(notify:next == .off)
        guard next != .off else { return }
        guard let sender else { event?("videoFailed","Video is unavailable."); return }
        let input = DesktopCapture()
        capture = input
        input.sender.select(sender)
        input.sender.feedback(budget)
        input.sender.failure = { [weak self, weak input] codec in
            guard let self, let input, self.capture === input, self.sender == codec else { return }
            self.support.failed(codec,sending:true)
            self.sender = nil
            input.sender.select(nil)
            if self.support.send.isEmpty { input.failure?() }
        }
        input.ended = { [weak self, weak input] in
            guard let self, let input, self.capture === input else { return }
            self.endVideo()
        }
        input.failure = { [weak self, weak input] in
            guard let self, let input, self.capture === input else { return }
            self.endVideo()
            self.event?("videoFailed","Video stopped. Your voice call can continue.")
        }
        let ready = { [weak self, weak input] in
            guard let self, let input, self.capture === input else { return }
            self.local = next
            self.event?("sharingChanged",next.rawValue)
        }
        if next == .screen {
            input.setTextPriority(textPriority)
            setViewing(false)
            let picker = DesktopScreen(input)
            screen = picker
            picker.ready = ready
            picker.present()
            return
        }
        input.preview = { [weak self, weak input] image in
            guard let self, let input, self.capture === input, self.local == .camera else { return }
            self.image?(image,"camera",true)
        }
        AVCaptureDevice.requestAccess(for:.video) { [weak self, weak input] allowed in
            DispatchQueue.main.async {
                guard let self, let input, self.capture === input else { return }
                guard allowed else {
                    self.endVideo()
                    self.event?("videoFailed","Allow camera access in System Settings.")
                    return
                }
                input.startCamera(ready:ready)
            }
        }
    }

    private func endVideo(notify: Bool = true) {
        guard let input = capture else { return }
        capture = nil
        input.stop()
        screen?.stop()
        screen = nil
        if local != .off { sendOff = true }
        local = .off
        if notify { event?("sharingChanged","off") }
    }

    @objc public func stop() {
        guard !stopped else { return }
        stopped = true
        event = nil
        image = nil
        tile = nil
        setViewing(false)
        endVideo()
        audio?.stop()
        audio = nil
    }
}
