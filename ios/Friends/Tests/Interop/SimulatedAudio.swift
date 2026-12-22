import AVFoundation

#if !targetEnvironment(simulator)
  #error("Simulator-only media")
#endif
final class CallAudio {
  let frames = VoiceFrames()
  let monitor = CallInputMonitor()
  private var timer: Timer?
  static var tx = 0, rx = 0, nonzero = 0
  static func prepareSession() {}
  var running: Bool { timer != nil }
  func owns(_ object: Any?) -> Bool { false }
  func start(managed: Bool, processing: Bool, muted: Bool) throws {
    frames.mute(muted)
    let bytes = (0..<960).map { Int16(3000.0 * sin(Double($0) * 2 * .pi / 96)) }.withUnsafeBytes {
      Data($0)
    }
    timer = Timer.scheduledTimer(withTimeInterval: 0.020, repeats: true) { [weak self] _ in
      guard let self else { return }
      self.monitor.sample()
      self.frames.append(bytes)
      Self.tx += 1
    }
  }
  func receive(_ audio: [String]) {
    for packet in audio {
      if let bytes = VoiceFrames.decode(packet) {
        Self.rx += 1
        if bytes.contains(where: { $0 != 0 }) { Self.nonzero += 1 }
      }
    }
  }
  func stop() {
    timer?.invalidate()
    timer = nil
  }
}
