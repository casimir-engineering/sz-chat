import AVFoundation
import OSLog
import os

protocol DesktopAudioDevice: AnyObject {
    var frames: VoiceFrames { get }
    func start(processed: Bool, interrupted: @escaping () -> Void) throws
    func cancel()
    func stop()
    func receive(_ audio: [String]) -> Int
    func waitingTone(_ on: Bool)
    var lastNonSilent: Int { get }
}

extension DesktopAudioDevice {
    func waitingTone(_ on: Bool) {}
}

// Two quiet notes every three seconds while a call waits for the network. The same samples in every app.
final class WaitingTone {
    static let round = 144_000
    static let fade = 480
    static let notes: [Float] = {
        var result = [Float](repeating:0, count:15_360)
        let edge = 720
        for (from, count, pitch) in [(0, 5_760, 620.0), (7_680, 7_680, 480.0)] {
            for i in 0..<count {
                let closest = min(i, count - 1 - i)
                let rise = closest >= edge ? 1 : 0.5 - 0.5 * cos(Double.pi * Double(closest) / Double(edge))
                let value = 2_000 * rise * sin(2 * Double.pi * pitch * Double(i) / 48_000)
                result[from + i] = Float(floor(value + 0.5)) / 32_768
            }
        }
        return result
    }()

    private struct Place {
        var on = false
        var at = 0
        var left = 0
        var sounds: Bool { on || (left > 0 && at < 15_360) }
    }
    private let place = OSAllocatedUnfairLock(initialState:Place())

    var sounds: Bool { place.withLock { $0.sounds } }

    func start() { place.withLock { $0 = Place(on:true, at:0, left:Self.fade) } }

    // The rest fades, so that it doesn't click.
    func stop() { place.withLock { $0.on = false } }

    // Runs on the device's own thread.
    func fill(_ samples: UnsafeMutableBufferPointer<Float>) -> Bool {
        samples.update(repeating:0)
        return place.withLockUnchecked { now in
            guard now.sounds else { return false }
            Self.notes.withUnsafeBufferPointer { notes in
                var i = 0
                while i < samples.count, now.sounds {
                    if now.at < notes.count { samples[i] = notes[now.at] * Float(now.left) / Float(Self.fade) }
                    now.at = (now.at + 1) % Self.round
                    if !now.on { now.left -= 1 }
                    i += 1
                }
            }
            return true
        }
    }

    func node(_ format: AVAudioFormat) -> AVAudioSourceNode {
        _ = Self.notes
        return AVAudioSourceNode(format:format) { [self] silent, _, count, list in
            let buffers = UnsafeMutableAudioBufferListPointer(list)
            guard let data = buffers.first?.mData else { return noErr }
            let samples = UnsafeMutableBufferPointer(start:data.assumingMemoryBound(to:Float.self), count:Int(count))
            if !fill(samples) { silent.pointee = true }
            return noErr
        }
    }
}

// All session state belongs to the main thread. Engine startup and teardown
// run serially so a replacement never opens a device the old graph still owns.
final class DesktopAudioSession {
    private let log = Logger(subsystem:"app.shenzhen.szchat", category:"call-audio")
    private let queue = DispatchQueue(label:"app.shenzhen.szchat.audio", qos:.userInitiated)
    private let make: () -> DesktopAudioDevice
    private var device: DesktopAudioDevice?
    private var stopped = false
    private var readySince: TimeInterval?
    private var muted = false
    private var interrupted = false
    private var tone = false
    private var failures = 0
    private var restarts = 0
    private var captured = 0
    private var scheduled = 0
    private var nonSilent = 0
    private var mode = "none"
    var event: ((String,String) -> Void)?

    init(make: @escaping () -> DesktopAudioDevice = { DesktopAudio() }) {
        self.make = make
    }

    func start() {
        guard !stopped, device == nil else { return }
        let sound = make()
        device = sound
        sound.frames.mute(muted)
        let processed = failures == 0
        queue.async { [weak self] in
            do {
                try sound.start(processed:processed) { [weak self, weak sound] in
                    DispatchQueue.main.async {
                        guard let self, let sound, self.device === sound else { return }
                        self.log.notice("Audio configuration changed")
                        self.recover()
                    }
                }
            } catch {
                let code = (error as NSError).code
                DispatchQueue.main.async {
                    guard let self, self.device === sound else { return }
                    self.log.error("Audio startup failed processed=\(processed, privacy:.public) code=\(code, privacy:.public)")
                    self.recover()
                }
                return
            }
            DispatchQueue.main.async {
                guard let self, self.device === sound else { return }
                self.readySince = ProcessInfo.processInfo.systemUptime
                self.mode = processed ? "voice" : "standard"
                if self.tone { sound.waitingTone(true) }
                self.log.notice("Audio started mode=\(self.mode, privacy:.public)")
                self.event?("audioReady","")
            }
        }
    }

    private func releaseDevice() {
        guard let sound = device else { return }
        device = nil
        readySince = nil
        sound.cancel()
        queue.async { sound.stop() }
    }

    private func recover() {
        // Device switches interrupt the engine. If the previous route worked,
        // try voice processing again. For startup failures, fall back to a
        // fresh standard engine, with one delayed retry for an unsettled route.
        let stable = readySince.map { ProcessInfo.processInfo.systemUptime - $0 >= 5 } ?? false
        releaseDevice()
        failures = stable ? 0 : failures + 1
        guard failures <= 2 else {
            event?("audioFailed","Check the microphone and speaker in System Settings.")
            return
        }
        restarts += 1
        DispatchQueue.main.asyncAfter(deadline:.now() + (failures == 2 ? 0.65 : 0.12)) { [weak self] in
            self?.start()
        }
    }

    func setMuted(_ value: Bool) {
        muted = value
        device?.frames.mute(value)
    }

    func take() -> String? {
        guard readySince != nil, !muted, let packet = device?.frames.take() else { return nil }
        captured += 1
        return packet
    }

    func receive(_ audio: [String], interrupted now: Bool = false) {
        // Their sound is back before the library says so. Then the tone stays off until the network goes again.
        let waits = now && audio.isEmpty && (tone || !interrupted)
        interrupted = now
        if waits != tone {
            tone = waits
            if readySince != nil { device?.waitingTone(waits) }
        }
        guard readySince != nil, let device else { return }
        let submitted = device.receive(audio)
        scheduled += submitted
        nonSilent += device.lastNonSilent
    }

    func stop() {
        guard !stopped else { return }
        stopped = true
        event = nil
        releaseDevice()
        log.notice("Audio stopped mode=\(self.mode, privacy:.public) captured=\(self.captured, privacy:.public) scheduled=\(self.scheduled, privacy:.public) nonSilent=\(self.nonSilent, privacy:.public) restarts=\(self.restarts, privacy:.public)")
    }
}

final class DesktopAudio: DesktopAudioDevice {
    let frames = VoiceFrames()
    private let engine = AVAudioEngine()
    private let player = AVAudioPlayerNode()
    private let tone = WaitingTone()
    private let playback = AVAudioFormat(standardFormatWithSampleRate:48_000, channels:1)!
    private var queued = 0
    private(set) var lastNonSilent = 0
    private var tapping = false
    private let cancellation = NSLock()
    private var canceled = false
    private var observer: NSObjectProtocol?
    enum Failure: Error { case unavailable }

    func cancel() {
        cancellation.withLock { canceled = true }
        frames.mute(true)
        tone.stop()
    }

    func start(processed: Bool, interrupted: @escaping () -> Void) throws {
        guard !cancellation.withLock({ canceled }), AVCaptureDevice.authorizationStatus(for:.audio) == .authorized else { throw Failure.unavailable }
        engine.attach(player)
        let input = engine.inputNode
        guard input.inputFormat(forBus:0).channelCount > 0,
              engine.outputNode.outputFormat(forBus:0).channelCount > 0 else { throw Failure.unavailable }
        if processed { try input.setVoiceProcessingEnabled(true) }
        let source = input.outputFormat(forBus:0)
        guard source.sampleRate > 0, source.channelCount > 0,
              let pcm = AVAudioFormat(commonFormat:.pcmFormatInt16, sampleRate:48_000, channels:1, interleaved:false),
              let converter = AVAudioConverter(from:source, to:pcm) else { throw Failure.unavailable }
        engine.connect(player, to:engine.mainMixerNode, format:playback)
        let waiting = tone.node(playback)
        engine.attach(waiting)
        engine.connect(waiting, to:engine.mainMixerNode, format:playback)
        if processed {
            // VoiceProcessingIO requires identical client formats for both buses.
            // Let the output node handle conversion to the speakers' actual rate.
            engine.connect(engine.mainMixerNode, to:engine.outputNode, format:source)
            guard engine.outputNode.inputFormat(forBus:0) == source else { throw Failure.unavailable }
        }
        // Quiet hardware checks can attenuate outgoing PCM after voice
        // processing, without changing global input or remote volume settings.
        let quiet = ProcessInfo.processInfo.arguments.contains("--quiet-mic")
        input.installTap(onBus:0, bufferSize:AVAudioFrameCount(source.sampleRate * 0.02), format:source) {
            [frames] buffer, _ in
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
            if status != .error, let bytes = output.int16ChannelData?[0] {
                if quiet {
                    for i in 0..<Int(output.frameLength) { bytes[i] /= 256 }
                }
                frames.append(Data(bytes:bytes, count:Int(output.frameLength) * MemoryLayout<Int16>.size))
            }
        }
        tapping = true
        guard !cancellation.withLock({ canceled }) else { throw Failure.unavailable }
        observer = NotificationCenter.default.addObserver(forName:.AVAudioEngineConfigurationChange,
                                                           object:engine, queue:nil) { _ in interrupted() }
        try engine.start()
        guard !cancellation.withLock({ canceled }), engine.isRunning else { throw Failure.unavailable }
        player.play()
    }

    static func sample(_ encoded: String, format: AVAudioFormat) -> AVAudioPCMBuffer? {
        guard let bytes = VoiceFrames.decode(encoded),
              let buffer = AVAudioPCMBuffer(pcmFormat:format, frameCapacity:AVAudioFrameCount(VoiceFrames.samples)),
              let samples = buffer.floatChannelData?[0] else { return nil }
        bytes.withUnsafeBytes { raw in
            for index in 0..<VoiceFrames.samples {
                samples[index] = Float(Int16(littleEndian:raw.loadUnaligned(fromByteOffset:index * 2, as:Int16.self))) / 32_768
            }
        }
        buffer.frameLength = buffer.frameCapacity
        return buffer
    }

    func receive(_ audio: [String]) -> Int {
        lastNonSilent = 0
        guard engine.isRunning else { return 0 }
        let before = queued
        for encoded in audio.suffix(5) {
            guard queued < 5, let buffer = Self.sample(encoded,format:playback) else { continue }
            if let samples = buffer.floatChannelData?[0],
               UnsafeBufferPointer(start:samples, count:Int(buffer.frameLength)).contains(where:{ $0 != 0 }) {
                lastNonSilent += 1
            }
            queued += 1
            player.scheduleBuffer(buffer, completionCallbackType:.dataPlayedBack) { [weak self] _ in
                DispatchQueue.main.async { self?.queued -= 1 }
            }
        }
        return queued - before
    }

    func waitingTone(_ on: Bool) {
        if on { tone.start() } else { tone.stop() }
    }

    func stop() {
        // The call can end in the middle of a note, which still has its last 10 ms to go.
        if engine.isRunning, tone.sounds { Thread.sleep(forTimeInterval:0.03) }
        if let observer { NotificationCenter.default.removeObserver(observer); self.observer = nil }
        frames.mute(true)
        if tapping { engine.inputNode.removeTap(onBus:0); tapping = false }
        if player.isPlaying { player.stop() }
        engine.stop()
    }
}
