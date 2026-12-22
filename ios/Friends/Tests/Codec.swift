import Foundation
import CoreVideo
import CoreImage

@main
struct VideoLoopback {
    static func main() {
        masks()
        let support = VideoSupport.probe()
        print("Probed send",support.send.map(\.rawValue),"receive",support.receive.map(\.rawValue))
        precondition(support.send.contains(.avc) && support.receive.contains(.avc))
        precondition(AV1Sequence.atom(VideoFormat.av1.probe.bytes,width:256,height:144) != nil)
        for target in support.send where support.receive.contains(target) {
            run(target)
        }
    }

    static func masks() {
        let context = CIContext(options:[.cacheIntermediates:false])
        let extent = CGRect(x:0,y:0,width:160,height:96)
        func red(_ image: CIImage, _ x: Int, _ y: Int) -> Int {
            var value = [UInt8](repeating:0,count:4)
            context.render(image,toBitmap:&value,rowBytes:4,bounds:CGRect(x:x,y:y,width:1,height:1),
                           format:.RGBA8,colorSpace:CGColorSpace(name:CGColorSpace.linearSRGB))
            return Int(value[0])
        }
        let unit = CGRect(x:0,y:0,width:1,height:1)
        let faces = [FacePriority(bounds:CGRect(x:0.15,y:0.18,width:0.2,height:0.2),strength:1),
                     FacePriority(bounds:CGRect(x:0.65,y:0.18,width:0.2,height:0.2),strength:1)]
        let face = VideoPriority.faceMask(faces,crop:unit,extent:extent)!
        precondition(red(face,40,69) >= 250 && red(face,120,69) >= 250 && red(face,80,69) < 10)
        precondition((10...245).contains(red(face,69,69)) && red(face,40,15) < 5)
        let fill = CIImage(color:CIColor(red:0.05,green:0.1,blue:0.05)).cropped(to:extent)
        let stroke = CIImage(color:CIColor(red:0.15,green:0.1,blue:0.05)).cropped(to:CGRect(x:35,y:0,width:2,height:96))
        let source = stroke.composited(over:fill)
        let text = VideoPriority.screenMask(source)
        print("Screen edge / field",red(text,35,42),red(text,80,42))
        precondition(red(text,35,42) > 30 && red(text,80,42) < 5)
        // Thin colored strokes separated by a two-pixel counter and a
        // noisy gray field. Read back only this synthetic test frame.
        var pixels = Data()
        for _ in 0..<48 {
            for x in 0..<96 {
                let shade: UInt8 = x < 48 ? 100 : (x % 2 == 0 ? 85 : 115)
                pixels.append(contentsOf:[shade,x == 20 || x == 23 ? 225 : shade,shade,255])
            }
        }
        let test = CIImage(bitmapData:pixels,bytesPerRow:96*4,size:CGSize(width:96,height:48),
                           format:.RGBA8,colorSpace:CGColorSpace(name:CGColorSpace.sRGB))
        let mask = VideoPriority.screenMask(test)
        let slow = VideoTuning(screen:true,kbps:360,datagram:true)
        let on = VideoPriority.apply(test,tuning:slow)
        let off = VideoPriority.apply(test,tuning:slow,textPriority:false)
        let gap = red(mask,21,20)
        let noise = red(mask,72,20)
        let before = abs(red(off,72,20) - red(off,73,20))
        let after = abs(red(on,72,20) - red(on,73,20))
        print("Text gap / noise mask",gap,noise,"texture before / after",before,after)
        precondition(gap > 230 && noise < 18)
        precondition(abs(red(on,20,20)-red(off,20,20)) < 4)
        precondition(before > 10 && after < before / 3 && test === off)
        precondition(VideoPriority.apply(test,tuning:VideoTuning(screen:true,kbps:3200,datagram:true)) === test)
        for screen in [false,true] {
            let neutral = VideoTuning(screen:screen,kbps:1600,datagram:true)
            precondition(VideoPriority.apply(source,tuning:neutral,faces:faces) === source)
        }
        let low = VideoTuning(screen:false,kbps:160,datagram:true)
        let baseline = VideoPriority.apply(source,tuning:low)
        let lost = VideoPriority.apply(source,tuning:low,faces:[FacePriority(bounds:unit,strength:0.006)])
        precondition(abs(red(baseline,100,43) - red(lost,100,43)) <= 2)
        let focused = VideoPriority.apply(source,tuning:low,faces:faces)
        precondition(red(focused,35,69) > red(focused,35,12))
        print("Feathered multi-face masks, neutral bypass, color continuity and screen detail passed")
    }

    #if os(iOS)
    static func gallery(_ call: CallVideo, _ key: VideoPacket) {
        func tile(_ id: String, kind: VideoKind = .camera, angle: Int = 0) -> JSON {
            var item: JSON = ["video_source":id,"video_source_name":"Guest " + id]
            key.attach(to:&item,kind:kind)
            item["video_rotation"] = angle
            return item
        }
        func poll() -> JSON {
            var fields = JSON()
            call.poll(&fields,callID:"abc")
            return fields
        }
        var room = tile("A")
        room["video_ready"] = true
        room["conference"] = true
        room["conference_media"] = true
        room["video_gallery"] = true
        room["video_receive_codec"] = key.codec.rawValue
        var catalog = ["A","B","C","D"].map { ["id":$0,"name":"Guest " + $0,"kind":"camera"] }
        room["video_sources"] = catalog
        room["video_tiles"] = [tile("B",angle:90),tile("C"),tile("D",angle:270)]
        call.receive(room,callID:"abc")
        precondition(call.canViewGroup && call.viewing && poll().flag("video_gallery"))
        precondition(call.player.tiles.count == 4 && call.local == .off)
        catalog[1]["kind"] = "screen"
        room["video_sources"] = catalog
        call.receive(room,callID:"abc")
        precondition(call.viewing && call.player.tiles.map(\.id) == ["B"] && call.local == .off)
        precondition(call.player.tiles[0].image == nil) // stale camera primary
        catalog[1]["kind"] = "camera"
        room["video_sources"] = catalog
        call.receive(room,callID:"abc")
        precondition(call.viewing && call.player.tiles.count == 4 && poll().flag("video_gallery"))
        let deadline = Date().addingTimeInterval(3)
        while call.player.tiles.contains(where:{ $0.image == nil }) && Date() < deadline {
            RunLoop.main.run(until:Date().addingTimeInterval(0.01))
        }
        let tiles = call.player.tiles
        precondition(tiles.map { $0.image?.width ?? 0 } == [320,240,320,240])
        tiles[1].expire(ProcessInfo.processInfo.systemUptime + 4)
        precondition(tiles[1].image == nil && tiles[2].image != nil)
        call.layout(.pin("C"))
        precondition(call.player.tiles.count == 1 && poll().text("video_focus") == "C")
        catalog[1]["kind"] = "screen"
        room["video_sources"] = catalog
        call.receive(room,callID:"abc")
        precondition(call.gallery.presenter?.id == "C" && call.player.tiles[0].id == "C")
        call.layout(.automatic)
        precondition(call.gallery.presenter?.id == "B" && call.player.tiles.count == 1)
        precondition(tiles.allSatisfy { $0.image == nil })
        call.layout(.grid)
        precondition(poll().flag("video_grid") && call.player.tiles.count == 4)
        call.receive(room,callID:"abc")
        let retired = call.player.tiles
        call.hide()
        RunLoop.main.run(until:Date().addingTimeInterval(0.12))
        call.receive(room,callID:"abc")
        precondition(!call.viewing && !poll().flag("video_gallery") && call.player.tiles.isEmpty)
        precondition(retired.allSatisfy { $0.image == nil })
        call.viewGroup()
        for (key,value) in tile("B",kind:.screen,angle:90) { room[key] = value }
        room["video_tiles"] = [tile("A"),tile("C")]
        call.receive(room,callID:"abc")
        let presentationDeadline = Date().addingTimeInterval(3)
        while call.player.tiles.first?.image == nil && Date() < presentationDeadline {
            RunLoop.main.run(until:Date().addingTimeInterval(0.01))
        }
        precondition(call.player.tiles.count == 1 && call.player.tiles.first?.image?.width == 240)
        let oldPresenter = call.player.tiles[0]
        room["video_source_name"] = "Wrong name"
        call.receive(room,callID:"abc")
        precondition(oldPresenter.image == nil)
        room["video_source_name"] = "Guest B"
        call.receive(room,callID:"abc")
        room["continuing"] = true
        call.receive(room,callID:"abc")
        precondition(call.viewing && call.player.tiles.map(\.id) == ["B"])
        room["reconnecting"] = true
        call.receive(room,callID:"abc")
        precondition(!call.viewing && call.player.tiles.isEmpty)
        print("Four independent gallery decoders, expiry, focus, consent revocation and in-flight invalidation passed")
    }
    #endif

    static func run(_ codec: VideoFormat) {
        var pixelBuffer: CVPixelBuffer?
        let options = [kCVPixelBufferIOSurfacePropertiesKey as String: [:] as [String:Any]] as CFDictionary
        precondition(CVPixelBufferCreate(nil,320,240,kCVPixelFormatType_32BGRA,options,&pixelBuffer) == 0)
        let source = pixelBuffer!
        CVPixelBufferLockBaseAddress(source,[])
        memset(CVPixelBufferGetBaseAddress(source)!,155,CVPixelBufferGetBytesPerRow(source) * 240)
        CVPixelBufferUnlockBaseAddress(source,[])
        let encoder = VideoEncoder(codec:codec)
        let decoder = VideoDecoder()
        #if os(iOS)
        let call = CallVideo()
        var active: JSON = ["video_ready":true, "video_kind":"camera", "video_kbps":480]
        active["video_send_codec"] = codec.rawValue
        active["video_receive_codec"] = codec.rawValue
        let until = Date().addingTimeInterval(6)
        repeat {
            call.receive(active, callID:"abc")
            RunLoop.main.run(until:Date().addingTimeInterval(0.05))
        } while !call.receivesVideo && Date() < until
        precondition(call.canShare)
        precondition(call.receivesVideo && call.remote == .camera && call.viewing && call.local == .off)
        var fields = JSON()
        call.poll(&fields, callID:"other")
        precondition(fields.isEmpty)
        call.poll(&fields, callID:"abc")
        precondition(fields.flag("video_request_idr") && fields["video"] == nil)
        #endif
        for i in 0..<8 {
            let ready = DispatchSemaphore(value:0)
            var frame: VideoPacket?
            let sent = encoder.encode(source, rotation:i == 0 ? 90 : 0, kbps:i < 4 ? 480 : 240, requestKey:i == 4, screen:i >= 4) {
                frame = $0
                ready.signal()
            }
            precondition(sent, "VideoToolbox encoder initialization failed")
            precondition(ready.wait(timeout:.now()+3) == .success, "Missing frame")
            let packet = frame!
            let access = AnnexB.unpack(packet.bytes,codec:codec)!
            if i == 0 || i == 4 {
                precondition(access.key && access.sequence != nil && access.picture != nil)
                if codec == .avc { precondition(access.sequence?[1] == 66) }
                if codec == .hevc { precondition(access.video != nil) }
            }
            let image = decoder.decode(packet)!
            precondition(image.width == (i == 0 ? 240 : 320) && image.height == (i == 0 ? 320 : 240))
            #if os(iOS)
            if i == 0 {
                packet.attach(to:&active, kind:.camera)
                call.receive(active, callID:"abc")
                let deadline = Date().addingTimeInterval(3)
                while call.picture == nil && Date() < deadline { RunLoop.main.run(until:Date().addingTimeInterval(0.01)) }
                precondition(call.picture?.width == 240)
                packet.attach(to:&active, kind:.screen)
                call.receive(active, callID:"abc")
                precondition(call.viewing && call.local == .off && call.remote == .screen)
                let presentation = Date().addingTimeInterval(3)
                while call.picture == nil && Date() < presentation { RunLoop.main.run(until:Date().addingTimeInterval(0.01)) }
                precondition(call.picture?.width == 240)
                packet.attach(to:&active,kind:.camera)
                call.receive(active,callID:"abc")
                precondition(call.viewing && call.local == .off && call.remote == .camera)
                call.hide()
                var covered = JSON()
                call.suspend(&covered)
                precondition(covered.text("video_kind") == "off" && !covered.flag("video_gallery"))
                precondition((covered["video_encoders"] as? [String]) == [] &&
                             (covered["video_decoders"] as? [String]) == [])
                call.receive(active,callID:"abc")
                precondition(!call.viewing && call.picture == nil && call.local == .off)
                packet.attach(to:&active,kind:.camera)
                active["conference"] = true
                active["conference_media"] = true
                active["video_sources"] = [["id":"a","name":"A","kind":"camera"],["id":"b","name":"B","kind":"camera"]]
                active["video_source"] = "a"
                call.receive(active,callID:"abc")
                let old = call.selection.current!
                call.view(old)
                call.receive(active,callID:"abc")
                call.focus("b")
                var choice = JSON()
                call.poll(&choice,callID:"abc")
                precondition(choice.text("video_focus") == "b" && !call.viewing && call.picture == nil)
                call.receive(active,callID:"abc")
                precondition(call.selection.current == nil)
                active["video_source"] = "b"
                call.receive(active,callID:"abc")
                call.view(old)
                RunLoop.main.run(until:Date().addingTimeInterval(0.1))
                precondition(!call.viewing && call.picture == nil)
                call.view(call.selection.current!)
                call.receive(active,callID:"abc")
                active["continuing"] = true
                call.receive(active,callID:"abc")
                RunLoop.main.run(until:Date().addingTimeInterval(0.1))
                precondition(!call.viewing && call.picture == nil)
                gallery(call,packet)
                call.receive(["video_ready":true,"video_kind":"off"], callID:"abc")
                precondition(call.remote == .off)
                call.receive(["video_ready":false], callID:"abc")
                precondition(!call.receivesVideo)
                print("Remote view consent, source change, call binding and stop tests passed")
            }
            #endif
            Thread.sleep(forTimeInterval:i >= 3 ? 0.36 : 0.1)
        }
        print(codec.rawValue, "native loopback passed, 8 frames including forced keyframe, rotation and bitrate adaptation")
    }
}
