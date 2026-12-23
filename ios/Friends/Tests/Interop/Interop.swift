import CoreVideo
import Foundation
import UserNotifications

#if !targetEnvironment(simulator)
  #error("Simulator only")
#endif
enum Interop {
  static var timer: Timer?
  static var alerts = -1
  static var pictures = 0
  static var feedback = ""
  static var request = ""
  static func start() {
    guard timer == nil else { return }
    timer = Timer.scheduledTimer(withTimeInterval: 0.25, repeats: true) { _ in tick() }
  }
  static func tick() {
    let core = Friends.shared
    let phone = DirectCalls.shared
    let call = phone.current
    let base = FileManager.default.temporaryDirectory
    let inbox = base.appendingPathComponent("interop-in")
    let rows = core.list.rows("rows")
    // Persist only test receipts and counters, never the full account snapshot.
    let destinations: [JSON] = rows.map {
      ["conversation_id": $0.text("conversation_id"), "route": $0.object("route").text("method")]
    }
    let messages = core.chat.rows("items").map { $0.text("text") }.filter {
      $0.hasPrefix("interop")
    }
    let nearby = core.nearby.rows("people").filter { $0.text("title") == "CrossAndroid" }
    let status: JSON = [
      "nearby":nearby.count, "canSend":core.chat.object("composer").flag("enabled"),
      "peerVerified":rows.count == 1 && rows[0].text("title") == "CrossAndroid",
      "comparison":core.chat.object("request").text("comparison_code"),
      "pushScope": core.supportsPushWake && core.pushAccount != nil,
      "ready": core.ready, "rows": destinations, "request": request, "reply": feedback,
      "pictures": pictures, "viewing": phone.video.viewing, "local": phone.video.local.rawValue,
      "remote": phone.video.remote.rawValue, "canShare": phone.video.canShare,
      "messages": messages, "state": call.state.rawValue, "route": call.route,
      "transport": call.transport,
      "rx": CallAudio.rx, "tx": CallAudio.tx, "nonzero": CallAudio.nonzero, "alerts": alerts,
    ]
    try? JSONSerialization.data(withJSONObject: status).write(
      to: base.appendingPathComponent("interop-out"), options: .atomic)
    guard core.ready, let data = try? Data(contentsOf: inbox),
      let fields = (try? JSONSerialization.jsonObject(with: data)) as? JSON
    else { return }
    try? FileManager.default.removeItem(at: inbox)
    request = fields.text("token")
    let op = fields.text("op")
    let id = fields.text("id")
    let value = fields.text("value")
    guard rows.count <= 1, id.isEmpty || (rows.count == 1 && id == rows[0].text("conversation_id"))
    else {
      feedback = "wrong recipient"
      return
    }
    feedback = ""
    core.notice = nil
    func send(_ operation: String, _ params: JSON) {
      core.call(operation, params, failure: { feedback = "error " + $0.text("code") }) { _ in
        feedback = "ok"
      }
    }
    switch op {
    case "name": send("set_name", ["name": "CrossIOS"])
    case "add": send("add_by_id", ["friends_id": value])
    case "accept": send("accept_request", ["conversation_id": id])
    case "open": core.open(id)
    case "close": core.close(core.chat.text("conversation_id"))
    case "chat" where value.hasPrefix("interop"):
      send(
        "send_message", ["conversation_id": id, "text": value, "client_token": UUID().uuidString])
    case "camera": phone.video.simulate(.camera)
    case "screen": phone.video.simulate(.screen)
    case "stop": phone.video.stop()
    case "dial": phone.start(id)
    case "answer": phone.accept()
    case "end": phone.end()
    case "mute": phone.mute()
    case "quiet":
      UNUserNotificationCenter.current().requestAuthorization(options:[.provisional,.alert]) { granted, _ in
        DispatchQueue.main.async {
          guard granted else { feedback = "authorization"; return }
          FriendsNotifications.shared.report(always:true)
          send("set_notifications", ["enabled":true,"preview":false])
        }
      }
    case "ask" where nearby.count == 1 && rows.isEmpty:
      send("send_request", ["nearby_id":nearby[0].text("nearby_id")])
    case "near": core.watchNearby(true)
    case "alerts":
      alerts = -1
      UNUserNotificationCenter.current().getDeliveredNotifications { notes in
        let privateAlerts = notes.allSatisfy {
          let content = $0.request.content
          return content.title == "SZ Chat" && content.body == "New message"
            && content.userInfo.isEmpty && content.sound == nil
            && content.categoryIdentifier == "chat"
        }
        DispatchQueue.main.async { alerts = privateAlerts ? notes.count : -2 }
      }
    default: break
    }
  }
}

extension CallVideo {
  // This test file is appended to a disposable simulator copy of CallVideo.swift.
  // Exercise the negotiated sender, compression, adaptation and decoder using moving bars.
  func simulate(_ kind: VideoKind) {
    guard canStart() else { return }
    let input = source()
    local = kind
    var frame = 0
    Timer.scheduledTimer(withTimeInterval: 1.0 / 24, repeats: true) {
      [weak self, weak input] timer in
      guard let self, let input, self.capture === input, self.local == kind else {
        timer.invalidate()
        return
      }
      let phase = frame
      frame += 1
      input.sender.queue.async {
        var storage: CVPixelBuffer?
        let attrs = [kCVPixelBufferIOSurfacePropertiesKey as String: [:] as [String: String]]
        guard
          CVPixelBufferCreate(
            nil, 640, 360, kCVPixelFormatType_32BGRA, attrs as CFDictionary, &storage)
            == kCVReturnSuccess,
          let pixel = storage
        else { return }
        CVPixelBufferLockBaseAddress(pixel, [])
        if let base = CVPixelBufferGetBaseAddress(pixel) {
          let stride = CVPixelBufferGetBytesPerRow(pixel)
          for y in 0..<360 {
            let brightness = UInt8((y + phase * 4) % 192 + 32)
            memset(base.advanced(by: y * stride), Int32(brightness), stride)
          }
        }
        CVPixelBufferUnlockBaseAddress(pixel, [])
        input.sender.encode(pixel, screen: kind == .screen)
      }
    }
  }
}
