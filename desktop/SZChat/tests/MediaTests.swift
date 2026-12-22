import AVFoundation

private final class TestAudioDevice: DesktopAudioDevice {
    let frames = VoiceFrames()
    let fails: Bool
    var processed = false
    var cancelled = false
    var change: (() -> Void)?
    var lastNonSilent = 0
    var received = 0

    init(fails: Bool) { self.fails = fails }

    func start(processed: Bool, interrupted: @escaping () -> Void) throws {
        self.processed = processed
        change = interrupted
        if fails { throw NSError(domain:NSOSStatusErrorDomain, code:-10875) }
    }

    func cancel() { cancelled = true }
    func stop() {}
    func receive(_ audio: [String]) -> Int {
        received += audio.count
        return audio.count
    }
}

@main
enum MediaTests {
    static func until(_ seconds: TimeInterval = 3, _ check: () -> Bool) {
        let limit = Date().addingTimeInterval(seconds)
        while !check() {
            precondition(Date() < limit, "Timed out waiting for media")
            RunLoop.main.run(until:Date().addingTimeInterval(0.01))
        }
    }

    static func buffer() -> CVPixelBuffer {
        var image: CVPixelBuffer?
        let options = [kCVPixelBufferIOSurfacePropertiesKey as String:[:] as [String:Any]] as CFDictionary
        precondition(CVPixelBufferCreate(nil,640,480,kCVPixelFormatType_32BGRA,options,&image) == kCVReturnSuccess)
        let value = image!
        precondition(CVPixelBufferLockBaseAddress(value,[]) == kCVReturnSuccess)
        let base = CVPixelBufferGetBaseAddress(value)!
        let stride = CVPixelBufferGetBytesPerRow(value)
        for row in 0..<480 {
            let pixels = base.advanced(by:row * stride).assumingMemoryBound(to:UInt32.self)
            for index in 0..<640 { pixels[index] = row < 240 ? 0xff214467 : 0xffbbccdd }
        }
        CVPixelBufferUnlockBaseAddress(value,[])
        return value
    }

    static func testVoice() {
        let samples = VoiceFrames()
        samples.append(Data(repeating:0,count:VoiceFrames.bytes * 10))
        let format = AVAudioFormat(standardFormatWithSampleRate:48_000,channels:1)!
        for _ in 0..<6 {
            let sample = DesktopAudio.sample(samples.take()!,format:format)!
            precondition(sample.frameLength == VoiceFrames.samples)
            precondition(sample.floatChannelData?[0][959] == 0)
        }
        precondition(samples.take() == nil && DesktopAudio.sample("?",format:format) == nil)
        samples.append(Data(repeating:0,count:VoiceFrames.bytes))
        samples.mute(true)
        samples.append(Data(repeating:0,count:VoiceFrames.bytes))
        samples.mute(false)
        precondition(samples.take() == nil)
    }

    static func testAudioRecovery() {
        var devices = [TestAudioDevice]()
        var events = [String]()
        let session = DesktopAudioSession {
            let device = TestAudioDevice(fails:devices.isEmpty)
            devices.append(device)
            return device
        }
        session.event = { kind, _ in events.append(kind) }
        session.start()
        until { !events.isEmpty }
        precondition(events == ["audioReady"] && devices.count == 2)
        precondition(devices[0].processed && devices[0].cancelled && !devices[1].processed)
        let pcm = Data(repeating:1,count:VoiceFrames.bytes)
        devices[1].frames.append(pcm)
        precondition(session.take() == pcm.base64EncodedString())
        session.receive([pcm.base64EncodedString()])
        precondition(devices[1].received == 1)
        session.setMuted(true)
        devices[1].change!()
        devices[1].change!()
        until { events.count == 2 }
        precondition(events.last == "audioReady" && devices.count == 3)
        precondition(devices[1].cancelled && !devices[2].processed)
        devices[2].frames.append(pcm)
        precondition(session.take() == nil && devices[2].frames.take() == nil)
        session.setMuted(false)
        devices[2].frames.append(pcm)
        precondition(session.take() == pcm.base64EncodedString())
        session.stop()
        precondition(devices[2].cancelled && session.take() == nil)
        devices[2].change!()

        var attempts = 0
        let broken = DesktopAudioSession {
            attempts += 1
            return TestAudioDevice(fails:true)
        }
        broken.event = { kind, _ in events.append(kind) }
        broken.start()
        until { events.count == 3 }
        precondition(events.last == "audioFailed" && attempts == 3)
        broken.stop()

        var pending = [TestAudioDevice]()
        let cancelled = DesktopAudioSession {
            let sound = TestAudioDevice(fails:true)
            pending.append(sound)
            return sound
        }
        cancelled.start()
        until { pending.first?.cancelled == true }
        cancelled.stop()
        RunLoop.main.run(until:Date().addingTimeInterval(0.25))
        precondition(pending.count == 1 && events.count == 3 && devices.count == 3)
        print("Mock audio startup -10875 fallback, route restart, mute, bounded retries and cancellation passed")
    }

    static func main() {
        testVoice()
        testAudioRecovery()
        let media = DesktopMedia()
        func poll() -> JSON { try! JSONSerialization.jsonObject(with:media.poll()) as! JSON }
        func receive(_ fields: JSON) { media.receive(try! JSONSerialization.data(withJSONObject:fields)) }
        var images = [(Int,Int,String)]()
        media.image = { image,kind,local in
            precondition(!local)
            images.append((image.width,image.height,kind))
        }
        until(8) { (poll()["video_decoders"] as! [String]).contains("avc") }
        let send = poll()["video_encoders"] as! [String]
        let receiveList = poll()["video_decoders"] as! [String]
        print("Verified encoders",send,"decoders",receiveList)
        precondition(!send.contains("av1") && send.contains("avc"))
        var automatic: JSON = ["video_ready":true,"video_receive_codec":"avc","desktop_auto_view":true]
        VideoFormat.avc.probe.attach(to:&automatic,kind:.screen)
        receive(automatic)
        until { !images.isEmpty }
        precondition(images.count == 1 && images.first?.2 == "screen")
        VideoFormat.avc.probe.attach(to:&automatic,kind:.camera)
        receive(automatic)
        until { images.count == 2 }
        precondition(images.last?.2 == "camera")
        media.setViewing(false)
        automatic["desktop_auto_view"] = false
        receive(automatic)
        RunLoop.main.run(until:Date().addingTimeInterval(0.1))
        precondition(images.count == 2)
        images.removeAll()
        print("Automatic screen and incoming camera keyframes decoded, explicit Hide persisted")
        let capture = DesktopCapture()
        let synthetic = buffer()
        for codec in VideoFormat.allCases where receiveList.contains(codec.rawValue) {
            for kind in [VideoKind.camera,.screen] {
                let packet: VideoPacket
                if send.contains(codec.rawValue) {
                    capture.sender.select(nil)
                    capture.sender.select(codec)
                    capture.sender.feedback(VideoBudget(rate:480,key:true,udp:kind == .camera))
                    capture.submit(synthetic,screen:kind == .screen)
                    var value: VideoPacket?
                    until { value = capture.sender.take(); return value != nil }
                    packet = value!
                } else {
                    packet = codec.probe
                }
                precondition(packet.key && packet.codec == codec)
                var fields: JSON = ["video_ready":true,"video_send_codec":"avc","video_receive_codec":codec.rawValue]
                packet.attach(to:&fields,kind:kind)
                images.removeAll()
                receive(fields)
                precondition(!poll().flag("video_request_idr"))
                media.setViewing(true)
                precondition(poll().flag("video_request_idr"))
                receive(fields)
                until { !images.isEmpty }
                precondition(images.count == 1 && images[0].0 == packet.width &&
                             images[0].1 == packet.height && images[0].2 == kind.rawValue)
                receive(fields)
                media.setViewing(false)
                RunLoop.main.run(until:Date().addingTimeInterval(0.08))
                precondition(images.count == 1)
            }
        }
        var multi: JSON = ["conference":true,"conference_media":true,"video_ready":true,
                           "video_receive_codec":"avc","video_source":"alice","video_source_name":"Alice",
                           "video_sources":[["id":"alice","name":"Alice","kind":"camera"],
                                            ["id":"bo","name":"Bo","kind":"camera"]]]
        VideoFormat.avc.probe.attach(to:&multi,kind:.camera)
        images.removeAll()
        receive(multi)
        media.setViewing(true)
        receive(multi)
        multi["video_source"] = "bo"
        multi["video_source_name"] = "Bo"
        receive(multi)
        RunLoop.main.run(until:Date().addingTimeInterval(0.15))
        precondition(images.isEmpty && !poll().flag("video_request_idr"))
        media.setViewing(true)
        receive(multi)
        until { !images.isEmpty }
        precondition(images.count == 1)
        receive(multi)
        multi["continuing"] = true
        receive(multi)
        RunLoop.main.run(until:Date().addingTimeInterval(0.15))
        precondition(images.count == 1 && !poll().flag("video_request_idr"))
        print("Pending decoder callbacks invalidated on publisher change and conference handoff.")
        // Four concurrent AV streams. A tile may never borrow a different
        // publisher's label, or draw late pictures after pinning or hiding.
        var gallery = multi
        gallery["video_gallery"] = true
        gallery["desktop_group_view"] = true
        gallery["desktop_tiles"] = true
        let names = ["Bo","Alice","Chen","Dee"]
        gallery["video_sources"] = names.map { ["id":$0.lowercased(),"name":$0,"kind":"camera"] }
        let extra: [JSON] = names.dropFirst().map { name in
            var fields: JSON = ["video_source":name.lowercased(),"video_source_name":name]
            VideoFormat.avc.probe.attach(to:&fields,kind:.camera)
            return fields
        }
        var tileIDs: [String] = []
        media.tile = { image,id in
            precondition(image.width > 0)
            tileIDs.append(id)
        }
        gallery["video_tiles"] = extra
        images.removeAll()
        receive(gallery)
        media.setViewing(true)
        receive(gallery)
        until { tileIDs.count == 3 && images.count == 1 }
        precondition(Set(tileIDs) == ["alice","chen","dee"])
        tileIDs.removeAll()
        receive(gallery)
        gallery["desktop_tiles"] = false
        gallery["video_source"] = "alice"
        gallery["video_source_name"] = "Alice"
        receive(gallery)
        until { images.count == 2 }
        precondition(tileIDs.isEmpty)
        gallery["desktop_tiles"] = true
        gallery["video_tiles"] = [extra[1].merging(["video_source_name":"Fake"]) { _,new in new }]
        receive(gallery)
        RunLoop.main.run(until:Date().addingTimeInterval(0.1))
        precondition(tileIDs.isEmpty)
        gallery["video_tiles"] = extra
        receive(gallery)
        media.setViewing(false)
        RunLoop.main.run(until:Date().addingTimeInterval(0.1))
        precondition(tileIDs.isEmpty && !poll().flag("video_request_idr"))
        print("Four concurrent feeds, pin, label validation and hide passed.")
        capture.sender.select(.avc)
        capture.submit(synthetic,screen:false)
        capture.sender.feedback(VideoBudget(["video_paused":true,"video_kbps":160]))
        capture.submit(synthetic,screen:false)
        RunLoop.main.run(until:Date().addingTimeInterval(0.25))
        precondition(capture.sender.take() == nil)
        for probe in [true,false] {
            capture.sender.feedback(VideoBudget(["video_probing":probe,"video_kbps":1600,
                                                  "transport":"udp","video_request_idr":true]))
            capture.submit(synthetic,screen:false)
            var recovered: VideoPacket?
            until { recovered = capture.sender.take(); return recovered != nil }
            precondition(recovered!.key && recovered!.width == (probe ? 256 : 640))
            precondition(!probe || recovered!.bytes.count <= 2200)
        }
        print("Paused sender dropped queued frames, resumed with a bounded probe and a fresh key.")
        capture.sender.select(nil)
        capture.stop()
        var broken: JSON = ["video_ready":true,"video_receive_codec":"avc","video_kind":"camera",
                            "video_codec":"avc","video_key":true,"video":"AA=="]
        receive(broken)
        media.setViewing(true)
        receive(broken)
        until { poll().flag("video_request_idr") }
        receive(broken)
        until { !(poll()["video_decoders"] as! [String]).contains("avc") }
        precondition((poll()["video_encoders"] as! [String]).contains("avc"))
        if receiveList.contains("hevc") {
            broken["video_receive_codec"] = "hevc"
            VideoFormat.hevc.probe.attach(to:&broken,kind:.camera)
            images.removeAll()
            receive(broken)
            until { !images.isEmpty }
        }
        media.stop()
        precondition(media.poll().isEmpty && capture.sender.take() == nil)
        print("Silent PCM, mute, consent, synthetic camera and screen, codec downgrade and teardown passed.")
    }
}
