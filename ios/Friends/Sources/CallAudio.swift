import AVFoundation

/// A single live session. Never hands audio to a recorder or to the system's call history.
final class CallAudio {
    let frames = VoiceFrames()
    let monitor = CallInputMonitor()
    private let engine = AVAudioEngine()
    private let player = AVAudioPlayerNode()
    private let playback = AVAudioFormat(standardFormatWithSampleRate:48_000, channels:1)!
    private(set) lazy var tone = CallTone(format:playback)
    private var queued = 0
    /// How often the sound was opened anew. What was queued before no longer counts.
    private var opening = 0
    private var tapping = false
    private var sessionConfigured = false
    enum Failure: Error { case audioUnavailable }
    /// What went wrong at which step, for the call log.
    struct Raised: Error { let words: String }
    /// How the sound is started, one after the other when the microphone gives nothing.
    enum Way: Int, CaseIterable {
        case first, plain, fresh, listen
        var words: String {
            switch self {
            case .first: "echo filter on"
            case .plain: "echo filter off"
            case .fresh: "echo filter off, sound set up anew"
            case .listen: "without the microphone"
            }
        }
    }
    private(set) var way = Way.first

    static func prepareSession() {
        let session = AVAudioSession.sharedInstance()
        try? session.setCategory(.playAndRecord, mode:.voiceChat, options:[.allowBluetoothHFP])
        try? session.setPreferredSampleRate(48_000)
        try? session.setPreferredIOBufferDuration(0.01)
    }

    var running: Bool { engine.isRunning }
    func owns(_ object: Any?) -> Bool { object as? AVAudioEngine === engine }

    func start(managed: Bool, way: Way, muted: Bool) throws {
        self.way = way
        let session = AVAudioSession.sharedInstance()
        frames.mute(muted)
        if !managed || way == .fresh || session.category != .playAndRecord { Self.prepareSession() }
        guard session.category == .playAndRecord else { throw Failure.audioUnavailable }
        if !managed {
            try session.setActive(true)
            sessionConfigured = true
        } else if way == .fresh { try? session.setActive(true) }
        // Without it, the friend can still be heard.
        if way == .first { try guarded("echo filter") { try engine.inputNode.setVoiceProcessingEnabled(true) } }
        let sink = engine.outputNode.inputFormat(forBus:0)
        guard sink.sampleRate > 0, sink.channelCount > 0 else { throw Failure.audioUnavailable }
        try guarded("connecting") {
            engine.attach(player)
            engine.connect(player, to:engine.mainMixerNode, format:playback)
            engine.attach(tone.node)
            engine.connect(tone.node, to:engine.mainMixerNode, format:playback)
        }
        try open()
    }

    /// The same engine goes on, with the microphone in whatever format it has now. A new one, with its echo filter
    /// switched on anew, would make iOS change the hardware once more, and stop it again.
    func resume(muted: Bool) throws {
        frames.mute(muted)
        close()
        // With the echo filter, the output may have to run at the new rate too.
        try? guarded("connecting again") {
            let rate = engine.outputNode.outputFormat(forBus:0).sampleRate, old = engine.mainMixerNode.outputFormat(forBus:0)
            guard rate > 0, rate != old.sampleRate, let format = AVAudioFormat(standardFormatWithSampleRate:rate, channels:old.channelCount) else { return }
            engine.connect(engine.mainMixerNode, to:engine.outputNode, format:format)
        }
        try open()
    }

    private func guarded(_ step: String, _ work: () throws -> Void) throws {
        var failure: Error?
        if let name = SZGuarded({ do { try work() } catch { failure = error } }) { throw Raised(words:step + ", " + name) }
        if let failure { throw Raised(words:step + ", \((failure as NSError).code)") }
    }

    /// Each step by itself: if one fails, the engine must still stop.
    private func close() {
        try? guarded("player") { player.stop() }
        try? guarded("engine") { engine.stop() }
        if tapping { try? guarded("tap") { engine.inputNode.removeTap(onBus:0) }; tapping = false }
    }

    private func open() throws {
        if way != .listen {
            let input = engine.inputNode, source = input.outputFormat(forBus:0)
            guard source.sampleRate > 0, source.channelCount > 0, let ear = CallEar() else { throw Failure.audioUnavailable }
            // No format of our own: the hardware can have changed since it was asked.
            try guarded("microphone") {
                input.installTap(onBus:0, bufferSize:AVAudioFrameCount(source.sampleRate * 0.02), format:nil) { [frames, monitor] buffer, _ in
                    monitor.heard()
                    guard let bytes = ear.convert(buffer) else { return }
                    monitor.sample()
                    frames.append(bytes)
                }
            }
            tapping = true
        }
        try guarded("starting") {
            engine.prepare()
            try engine.start()
        }
        // iOS can already have stopped it again. That is no failed start: the call sees it and goes on once iOS is quiet.
        try? guarded("playing") { player.play() }
    }

    /// For the call log: kinds and numbers, no names of devices.
    var words: String {
        let session = AVAudioSession.sharedInstance(), route = session.currentRoute
        let ports = { (list: [AVAudioSessionPortDescription]) in list.map(\.portType.rawValue).joined(separator:"+").nonempty ?? "none" }
        return "\(way.words), \(ports(route.inputs)) to \(ports(route.outputs)), \(Int(session.sampleRate)) Hz, \(session.inputNumberOfChannels) in"
    }

    /// On the main queue, before resume.
    func startsAnew() { opening += 1; queued = 0 }

    func receive(_ audio: [String]) {
        if !audio.isEmpty { tone.stop() }
        for encoded in audio.suffix(5) {
            guard queued < 5, let bytes = VoiceFrames.decode(encoded),
                  let buffer = AVAudioPCMBuffer(pcmFormat:playback, frameCapacity:AVAudioFrameCount(VoiceFrames.samples)),
                  let samples = buffer.floatChannelData?[0] else { continue }
            bytes.withUnsafeBytes { raw in
                for index in 0..<VoiceFrames.samples {
                    samples[index] = Float(Int16(littleEndian:raw.loadUnaligned(fromByteOffset:index * 2, as:Int16.self))) / 32_768
                }
            }
            buffer.frameLength = buffer.frameCapacity
            queued += 1
            player.scheduleBuffer(buffer, completionCallbackType:.dataPlayedBack) { [weak self, opening] _ in
                DispatchQueue.main.async { if let self, self.opening == opening { self.queued -= 1 } }
            }
        }
    }

    func stop(session deactivates: Bool = true) {
        frames.mute(true)
        // Until its end has been played.
        if tone.stop() && engine.isRunning { Thread.sleep(forTimeInterval:0.03) }
        close()
        if sessionConfigured && deactivates {
            let session = AVAudioSession.sharedInstance()
            try? session.setActive(false, options:.notifyOthersOnDeactivation)
            try? session.setCategory(.soloAmbient)
            sessionConfigured = false
        }
    }
}

/// Turns what the microphone brings, in whatever format, into what a call sends. Only used where the tap is called.
private final class CallEar {
    private let pcm: AVAudioFormat
    private var source: AVAudioFormat?
    private var converter: AVAudioConverter?

    init?() {
        guard let pcm = AVAudioFormat(commonFormat:.pcmFormatInt16, sampleRate:48_000, channels:1, interleaved:false) else { return nil }
        self.pcm = pcm
    }

    func convert(_ brought: AVAudioPCMBuffer) -> Data? {
        guard let buffer = first(brought), buffer.frameLength > 0 else { return nil }
        if source != buffer.format {
            source = buffer.format
            converter = AVAudioConverter(from:buffer.format, to:pcm)
        }
        let count = AVAudioFrameCount(ceil(Double(buffer.frameLength) * pcm.sampleRate / buffer.format.sampleRate)) + 32
        guard let converter, let output = AVAudioPCMBuffer(pcmFormat:pcm, frameCapacity:count) else { return nil }
        var sent = false
        var error: NSError?
        let status = converter.convert(to:output, error:&error) { _, result in
            if sent { result.pointee = .noDataNow; return nil }
            sent = true
            result.pointee = .haveData
            return buffer
        }
        guard status != .error, output.frameLength > 0, let bytes = output.int16ChannelData?[0] else { return nil }
        return Data(bytes:bytes, count:Int(output.frameLength) * MemoryLayout<Int16>.size)
    }

    /// With several channels the first one has the voice.
    private func first(_ buffer: AVAudioPCMBuffer) -> AVAudioPCMBuffer? {
        guard buffer.format.channelCount > 1, !buffer.format.isInterleaved, let from = buffer.floatChannelData?[0] else { return buffer }
        guard let format = AVAudioFormat(standardFormatWithSampleRate:buffer.format.sampleRate, channels:1),
              let one = AVAudioPCMBuffer(pcmFormat:format, frameCapacity:buffer.frameLength), let to = one.floatChannelData?[0] else { return nil }
        to.update(from:from, count:Int(buffer.frameLength))
        one.frameLength = buffer.frameLength
        return one
    }
}
