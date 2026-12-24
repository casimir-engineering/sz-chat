import AVFoundation
import CryptoKit
import Foundation

/// A recorded voice message that wasn't sent yet. It waits with the chat's draft, also when the app was closed.
/// The sound is kept as it was recorded, so that it can be cut and continued without a gap.
struct VoiceTake: Equatable {
    static let rate = 44100.0
    static let longest = 600.0
    /// Anything shorter was a slip of the finger.
    static let shortest = 0.5
    static let recorded: [String:Any] = [AVFormatIDKey:kAudioFormatLinearPCM, AVSampleRateKey:rate, AVNumberOfChannelsKey:1,
        AVLinearPCMBitDepthKey:16, AVLinearPCMIsFloatKey:false, AVLinearPCMIsBigEndianKey:false]

    let url: URL
    let length: Double
    let levels: [Float]

    private static var root: URL { PrivateMedia.root.appendingPathComponent("Recorded",isDirectory:true) }

    static func folder(_ chat: String, account: String) -> URL {
        let name = SHA256.hash(data:Data((account + "\n" + chat).utf8)).map { String(format:"%02x",$0) }.joined()
        return root.appendingPathComponent(name,isDirectory:true)
    }

    static func forget(_ chat: String, account: String) { try? FileManager.default.removeItem(at:folder(chat,account:account)) }

    /// Where the next piece is recorded. Pieces are put together in the order of their names.
    static func place(in folder: URL) throws -> URL {
        try FileManager.default.createDirectory(at:folder,withIntermediateDirectories:true,
                                                attributes:[.protectionKey:FileProtectionType.completeUnlessOpen])
        return folder.appendingPathComponent(String(format:"%015.0f.caf",Date().timeIntervalSince1970 * 1000))
    }

    /// A new file until it is whole, beside the pieces and never taken for one.
    private static func unfinished(in folder: URL) -> URL {
        let url = folder.appendingPathComponent("new.caf")
        try? FileManager.default.removeItem(at:url)
        return url
    }

    /// What waits in this folder. Slow, so not for the main queue.
    static func kept(in folder: URL) -> VoiceTake? {
        let pieces = ((try? FileManager.default.contentsOfDirectory(at:folder,includingPropertiesForKeys:nil)) ?? [])
            .filter { $0.pathExtension == "caf" && $0.lastPathComponent != "new.caf" }.sorted { $0.lastPathComponent < $1.lastPathComponent }
        guard let first = pieces.first else { return nil }
        if pieces.count > 1 {
            // The pieces go only once everything is in one file.
            let whole = unfinished(in:folder)
            guard join(pieces.map { ($0,0...1) },into:whole) else { return read(first) }
            guard (try? FileManager.default.replaceItemAt(first,withItemAt:whole)) != nil else { return read(first) }
            pieces.dropFirst().forEach { try? FileManager.default.removeItem(at:$0) }
        }
        return read(first)
    }

    private static func read(_ url: URL) -> VoiceTake? {
        VoiceShape.read(url).map { VoiceTake(url:url,length:$0.length,levels:$0.levels) }
    }

    /// Only this part stays. Slow, so not for the main queue.
    func cut(to part: ClosedRange<Double>) -> VoiceTake? {
        let copy = Self.unfinished(in:url.deletingLastPathComponent())
        guard Self.join([(url,part)],into:copy),
              (try? FileManager.default.replaceItemAt(url,withItemAt:copy)) != nil else { return nil }
        return Self.read(url)
    }

    private static func join(_ pieces: [(URL, ClosedRange<Double>)], into target: URL) -> Bool {
        do {
            let output = try AVAudioFile(forWriting:target,settings:recorded,commonFormat:.pcmFormatInt16,interleaved:true)
            for (piece, part) in pieces { try copy(piece,part,to:output) }
            return true
        } catch { return false }
    }

    private static func copy(_ source: URL, _ part: ClosedRange<Double>, to output: AVAudioFile) throws {
        // One that ended before any sound was written has only its first lines.
        guard (try source.resourceValues(forKeys:[.fileSizeKey]).fileSize ?? 0) > 8192 else { return }
        let input = try AVAudioFile(forReading:source,commonFormat:.pcmFormatInt16,interleaved:true)
        guard input.length > 0, let buffer = AVAudioPCMBuffer(pcmFormat:input.processingFormat,frameCapacity:65536) else { return }
        input.framePosition = AVAudioFramePosition(Double(input.length) * part.lowerBound)
        let end = AVAudioFramePosition(Double(input.length) * part.upperBound)
        while input.framePosition < end {
            try input.read(into:buffer,frameCount:AVAudioFrameCount(min(65536,end - input.framePosition)))
            guard buffer.frameLength > 0 else { return }
            try output.write(from:buffer)
        }
    }

    /// The message as it is sent. By this name the library and older apps know a voice message.
    func message(_ part: ClosedRange<Double>) -> PendingMedia? {
        guard let media = try? PendingMedia(name:String(format:"Voice-%.0f.m4a",Date().timeIntervalSince1970 * 1000)) else { return nil }
        do {
            let output = try AVAudioFile(forWriting:media.url,settings:[AVFormatIDKey:kAudioFormatMPEG4AAC,AVSampleRateKey:Self.rate,
                AVNumberOfChannelsKey:1,AVEncoderBitRateKey:64000],commonFormat:.pcmFormatInt16,interleaved:true)
            try Self.copy(url,part,to:output)
            return media
        } catch { return nil }
    }

    static func isVoice(_ name: String) -> Bool {
        name.range(of:#"^voice[-_ ()\d]*\.m4a$"#,options:[.regularExpression,.caseInsensitive]) != nil
    }
}

/// How loud a recording is from its beginning to its end.
struct VoiceShape {
    static let points = 100
    let length: Double
    let levels: [Float]

    /// Slow, so not for the main queue.
    static func read(_ url: URL) -> VoiceShape? {
        guard let file = try? AVAudioFile(forReading:url,commonFormat:.pcmFormatInt16,interleaved:true), file.length > 0,
              file.processingFormat.sampleRate > 0,
              let buffer = AVAudioPCMBuffer(pcmFormat:file.processingFormat,frameCapacity:32768) else { return nil }
        var peaks = [Float](repeating:0,count:points)
        let channels = Int(file.processingFormat.channelCount)
        var at = 0
        while file.framePosition < file.length {
            guard (try? file.read(into:buffer)) != nil, buffer.frameLength > 0, let samples = buffer.int16ChannelData?[0] else { break }
            for index in 0..<Int(buffer.frameLength) {
                let point = min(points - 1,(at + index) * points / Int(file.length))
                peaks[point] = max(peaks[point],abs(Float(samples[index * channels])))
            }
            at += Int(buffer.frameLength)
        }
        // Quiet recordings show as well, but silence stays flat.
        let top = max(peaks.max() ?? 0,600)
        return VoiceShape(length:Double(file.length) / file.processingFormat.sampleRate,levels:peaks.map { $0 / top })
    }
}

/// The microphone, writing to one file.
final class VoiceMicrophone: @unchecked Sendable {
    private let recorder: AVAudioRecorder

    /// Takes a moment, so not for the main queue.
    init(_ url: URL, longest: Double) throws {
        let session = AVAudioSession.sharedInstance()
        do {
            try session.setCategory(.record,mode:.default)
            try session.setActive(true)
            recorder = try AVAudioRecorder(url:url,settings:VoiceTake.recorded)
            recorder.isMeteringEnabled = true
            guard recorder.record(forDuration:longest) else { throw PendingMedia.Failure.unsupported }
        } catch {
            VoiceSession.leave()
            throw error
        }
    }

    /// False once the time is over, or the system took the microphone.
    var running: Bool { recorder.isRecording }
    var time: Double { recorder.currentTime }

    /// Telegram's measure: 0 is silence, 1 is as loud as a voice gets.
    var level: Double {
        recorder.updateMeters()
        return min(1,32768 * pow(10,Double(recorder.peakPower(forChannel:0)) / 20) / 4000 / 4)
    }

    func stop() {
        recorder.stop()
        VoiceSession.leave()
    }
}

enum VoiceSession {
    /// Lets other apps go on with their sound.
    static func leave() {
        let session = AVAudioSession.sharedInstance()
        try? session.setActive(false,options:.notifyOthersOnDeactivation)
        try? session.setCategory(.soloAmbient)
    }
}
