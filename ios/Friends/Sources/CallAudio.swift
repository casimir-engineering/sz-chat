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
    private var tapping = false
    private var sessionConfigured = false
    enum Failure: Error { case audioUnavailable }

    static func prepareSession() {
        let session = AVAudioSession.sharedInstance()
        try? session.setCategory(.playAndRecord, mode:.voiceChat, options:[.allowBluetoothHFP])
        try? session.setPreferredSampleRate(48_000)
        try? session.setPreferredIOBufferDuration(0.01)
    }

    var running: Bool { engine.isRunning }
    func owns(_ object: Any?) -> Bool { object as? AVAudioEngine === engine }

    func start(managed: Bool, processing: Bool, muted: Bool) throws {
        let session = AVAudioSession.sharedInstance()
        frames.mute(muted)
        if !managed || session.category != .playAndRecord { Self.prepareSession() }
        guard session.category == .playAndRecord else { throw Failure.audioUnavailable }
        if !managed {
            try session.setActive(true)
            sessionConfigured = true
        }
        engine.attach(player)
        let input = engine.inputNode
        if processing { try input.setVoiceProcessingEnabled(true) }
        let source = input.outputFormat(forBus:0)
        let sink = engine.outputNode.inputFormat(forBus:0)
        guard sink.sampleRate > 0, sink.channelCount > 0, source.sampleRate > 0, source.channelCount > 0,
              let pcm = AVAudioFormat(commonFormat:.pcmFormatInt16, sampleRate:48_000, channels:1, interleaved:false),
              let converter = AVAudioConverter(from:source, to:pcm) else { throw Failure.audioUnavailable }
        engine.connect(player, to:engine.mainMixerNode, format:playback)
        engine.attach(tone.node)
        engine.connect(tone.node, to:engine.mainMixerNode, format:playback)
        input.installTap(onBus:0, bufferSize:AVAudioFrameCount(source.sampleRate * 0.02), format:source) {
            [frames, monitor] buffer, _ in
            let count = AVAudioFrameCount(ceil(Double(buffer.frameLength) * 48_000 / source.sampleRate)) + 32
            guard let output = AVAudioPCMBuffer(pcmFormat:pcm, frameCapacity:count) else { return }
            var sent = false
            var error: NSError?
            let status = converter.convert(to:output, error:&error) { _, result in
                if sent { result.pointee = .noDataNow; return nil }
                sent = true
                result.pointee = .haveData
                return buffer
            }
            if status != .error, output.frameLength > 0, let bytes = output.int16ChannelData?[0] {
                monitor.sample()
                frames.append(Data(bytes:bytes, count:Int(output.frameLength) * MemoryLayout<Int16>.size))
            }
        }
        tapping = true
        engine.prepare()
        try engine.start()
        player.play()
    }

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
            player.scheduleBuffer(buffer, completionCallbackType:.dataPlayedBack) { [weak self] _ in
                DispatchQueue.main.async { self?.queued -= 1 }
            }
        }
    }

    func stop(session deactivates: Bool = true) {
        frames.mute(true)
        // Until its end has been played.
        if tone.stop() && engine.isRunning { Thread.sleep(forTimeInterval:0.03) }
        if tapping { engine.inputNode.removeTap(onBus:0); tapping = false }
        if player.isPlaying { player.stop() }
        engine.stop()
        if sessionConfigured && deactivates {
            let session = AVAudioSession.sharedInstance()
            try? session.setActive(false, options:.notifyOthersOnDeactivation)
            try? session.setCategory(.soloAmbient)
            sessionConfigured = false
        }
    }
}
