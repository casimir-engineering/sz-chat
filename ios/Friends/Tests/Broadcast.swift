import Foundation

/// Real IPC, no ReplayKit, microphone, camera, user data or network sockets.
@main enum BroadcastChecks {
    static func main() throws {
        let folder = URL(fileURLWithPath:NSTemporaryDirectory()).appendingPathComponent("sz-" + UUID().uuidString.prefix(7))
        try FileManager.default.createDirectory(at:folder,withIntermediateDirectories:false)
        defer { try? FileManager.default.removeItem(at:folder) }
        let path = folder.appendingPathComponent("s")
        precondition((try? BroadcastWire.Socket().connect(to:path)) == nil)
        precondition((try? BroadcastHost(callID:"",textPriority:true,url:path)) == nil)
        precondition([1,3,6,8].compactMap(BroadcastWire.rotation) == [0,180,90,270])
        precondition(BroadcastWire.rotation(2) == nil)
        for codec in [VideoFormat.avc, .hevc] {
            let done = DispatchSemaphore(value:0)
            let session = try BroadcastHost(callID:"live",textPriority:true,url:path)
            var running = false
            session.started = { running = true }
            session.ended = { fatalError("Unexpected shutdown") }
            DispatchQueue.global().async {
                do {
                    let socket = try BroadcastWire.Socket()
                    try socket.connect(to:path)
                    let pipe = try BroadcastWire.Channel(socket,host:false)
                    for angle in [0,90,180,270] {
                        let control = try JSONDecoder().decode(BroadcastWire.Settings.self,from:pipe.receive(maximum:1024))
                        precondition(control.rate == 32 && control.bytes == 2200 && control.codec == codec.rawValue)
                        if angle == 0 { precondition(control.key && control.textPriority) }
                        if angle == 270 { precondition(!control.textPriority) }
                        var fields = JSON()
                        codec.probe.attach(to:&fields,kind:.screen)
                        fields["video_rotation"] = angle
                        try pipe.send(JSONSerialization.data(withJSONObject:fields))
                    }
                    // The host may already have requested another frame.
                    while (try? pipe.receive(maximum:1024)) != nil {}
                    done.signal()
                } catch { fatalError("Broadcast channel failed: \\(error)") }
            }
            let deadline = Date().addingTimeInterval(4)
            var rotations: [Int] = []
            let decoder = VideoDecoder()
            let budget = VideoBudget(rate:32,udp:true)
            while rotations.count < 4 && Date() < deadline {
                RunLoop.main.run(until:Date().addingTimeInterval(0.005))
                guard running else { continue }
                if let image = session.take(callID:"live",budget:budget,codec:codec) {
                    precondition(image.key && image.codec == codec)
                    let decoded = decoder.decode(image)
                    precondition(decoded?.width == (image.rotation % 180 == 0 ? 256 : 144))
                    rotations.append(image.rotation)
                    session.textPriority = false
                }
            }
            precondition(rotations == [0,90,180,270])
            precondition((try? BroadcastWire.Socket().connect(to:path)) == nil)
            precondition(session.take(callID:"other",budget:budget,codec:codec) == nil)
            precondition(session.take(callID:"live",budget:budget,codec:codec) == nil)
            precondition(done.wait(timeout:.now()+1) == .success)
            session.stop()
            print(codec,"four encrypted rotations, pacing data, text toggle and call change passed")
        }
        let pending = try BroadcastHost(callID:"live",textPriority:false,url:path)
        pending.stop()
        precondition((try? BroadcastWire.Socket().connect(to:path)) == nil)
        let contents = try FileManager.default.contentsOfDirectory(atPath:folder.path)
        precondition(contents.isEmpty)
        print("Canceled consent, one-use endpoint and no media on disk passed")
    }
}
