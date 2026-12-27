import AVFoundation
import os

/// The quiet tone while a call waits for its connection, the same in every SZ Chat: two notes, every three seconds.
/// It runs inside the call's own sound, so it comes out where the call does.
final class CallTone {
    static let rate = 48_000
    /// One round, repeated without a gap.
    static let round: [Float] = {
        var samples = [Float](repeating:0,count:rate * 3)
        for (start,length,hertz) in [(0,5760,620.0),(7680,7680,480.0)] {
            for index in 0..<length {
                let edge = Double(min(index,length - 1 - index))
                let level = edge >= 720 ? 1 : 0.5 - 0.5 * cos(.pi * edge / 720)
                samples[start + index] = Float((2000 * level * sin(2 * .pi * hertz * Double(index) / Double(rate)) + 0.5).rounded(.down) / 32_768)
            }
        }
        return samples
    }()
    /// 10 ms, so that stopping in the middle of a note doesn't click.
    private static let fade = 480

    private struct Place {
        var on = false
        var next = 0
        var fading = 0
    }

    let node: AVAudioSourceNode
    private let place: OSAllocatedUnfairLock<Place>

    init(format: AVAudioFormat) {
        let round = Self.round, fade = Self.fade
        let place = OSAllocatedUnfairLock(initialState:Place())
        self.place = place
        node = AVAudioSourceNode(format:format) { silent, _, count, list in
            guard let out = UnsafeMutableAudioBufferListPointer(list).first?.mData?.assumingMemoryBound(to:Float.self) else { return noErr }
            // Only start and stop wait for this, for microseconds.
            place.withLockUnchecked { now in
                silent.pointee = ObjCBool(!now.on && now.fading == 0)
                for index in 0..<Int(count) {
                    guard now.on || now.fading > 0 else { out[index] = 0; continue }
                    out[index] = round[now.next]
                    if !now.on {
                        out[index] *= Float(now.fading) / Float(fade)
                        now.fading -= 1
                    }
                    now.next = now.next + 1 == round.count ? 0 : now.next + 1
                }
            }
            return noErr
        }
    }

    /// Starts at the first note.
    func start() { place.withLock { if !$0.on { $0 = Place(on:true) } } }

    /// - Returns: whether it was sounding.
    @discardableResult func stop() -> Bool {
        place.withLock {
            guard $0.on else { return false }
            $0.on = false
            $0.fading = Self.fade
            return true
        }
    }
}
