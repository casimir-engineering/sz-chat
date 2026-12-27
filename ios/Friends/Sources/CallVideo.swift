import AVFoundation
import ReplayKit
import SwiftUI

/// Each source owns a fresh encoder. Back pressure drops a capture before encoding rather
/// than accumulating old screen contents or sending an incomplete dependency chain.
private final class VideoCapture: NSObject, AVCaptureVideoDataOutputSampleBufferDelegate, AVCaptureMetadataOutputObjectsDelegate {
    let sender = VideoSender()
    private var queue: DispatchQueue { sender.queue }
    private var videoOutput: AVCaptureVideoDataOutput?
    private let slot = DispatchSemaphore(value:1)
    let camera = AVCaptureSession()
    private var turning: AVCaptureDevice.RotationCoordinator?
    private var turned: NSKeyValueObservation?
    var failure: (() -> Void)?
    // Read and write this flag only on the serial capture queue.
    private var textPriority = true
    func setTextPriority(_ enabled: Bool) {
        queue.async { [weak self] in self?.textPriority = enabled }
    }

    private func fail() {
        DispatchQueue.main.async { [weak self] in self?.failure?() }
    }

    func startCamera(front: Bool, ready: @escaping () -> Void) {
        queue.async { [self] in
            guard let device = AVCaptureDevice.default(.builtInWideAngleCamera, for:.video, position:front ? .front : .back),
                  let input = try? AVCaptureDeviceInput(device:device), camera.canAddInput(input) else { fail(); return }
            camera.automaticallyConfiguresApplicationAudioSession = false
            if camera.canSetSessionPreset(.hd1920x1080) { camera.sessionPreset = .hd1920x1080 }
            else if camera.canSetSessionPreset(.hd1280x720) { camera.sessionPreset = .hd1280x720 }
            else if camera.canSetSessionPreset(.vga640x480) { camera.sessionPreset = .vga640x480 }
            camera.addInput(input)
            let output = AVCaptureVideoDataOutput()
            output.alwaysDiscardsLateVideoFrames = true
            output.videoSettings = [kCVPixelBufferPixelFormatTypeKey as String:kCVPixelFormatType_420YpCbCr8BiPlanarFullRange]
            output.setSampleBufferDelegate(self, queue:queue)
            guard camera.canAddOutput(output) else { fail(); return }
            camera.addOutput(output)
            videoOutput = output
            let metadata = AVCaptureMetadataOutput()
            if camera.canAddOutput(metadata) {
                camera.addOutput(metadata)
                if metadata.availableMetadataObjectTypes.contains(.face) {
                    metadata.setMetadataObjectsDelegate(self, queue:queue)
                    metadata.metadataObjectTypes = [.face]
                }
            }
            // The others see it as it is, also from the front camera. Only the own preview is mirrored.
            if let link = output.connection(with:.video), link.isVideoMirroringSupported {
                link.automaticallyAdjustsVideoMirroring = false
                link.isVideoMirrored = false
            }
            // How far a camera has to be turned depends on the device and on how it is held, and that changes during a
            // call: the system says it.
            let turning = AVCaptureDevice.RotationCoordinator(device:device, previewLayer:nil)
            self.turning = turning
            // At once, before the first picture; and again from the observer, should it turn in between.
            turn(turning.videoRotationAngleForHorizonLevelCapture)
            turned = turning.observe(\.videoRotationAngleForHorizonLevelCapture, options:[.initial,.new]) { [weak self] _, change in
                guard let self, let angle = change.newValue else { return }
                self.queue.async { self.turn(angle) }
            }
            guard !sender.cancelled else { return }
            camera.startRunning()
            guard camera.isRunning else { fail(); return }
            DispatchQueue.main.async(execute:ready)
        }
    }

    /// The pictures themselves come out upright, so they go with no turn left to do.
    private func turn(_ angle: CGFloat) {
        guard let link = videoOutput?.connection(with:.video), link.isVideoRotationAngleSupported(angle),
              link.videoRotationAngle != angle else { return }
        link.videoRotationAngle = angle
    }

    // Keep only transient bounds in output coordinates.
    func metadataOutput(_ output: AVCaptureMetadataOutput, didOutput objects: [AVMetadataObject],
                        from connection: AVCaptureConnection) {
        let sensor = sender.sensor
        guard let videoOutput, let link = videoOutput.connection(with:.video), sensor.width > 0 else { return }
        let boxes = objects.compactMap { object -> CGRect? in
            guard object.type == .face, let rect = videoOutput.transformedMetadataObject(for:object, connection:link)?.bounds else { return nil }
            if rect.maxX <= 1 && rect.maxY <= 1 { return rect }
            return rect.applying(CGAffineTransform(scaleX:1/sensor.width,y:1/sensor.height))
        }
        sender.observe(boxes)
    }

    func captureOutput(_ output: AVCaptureOutput, didOutput sample: CMSampleBuffer, from connection: AVCaptureConnection) {
        if let image = CMSampleBufferGetImageBuffer(sample) { sender.encode(image,screen:false) }
    }

    func screen(_ sample: CMSampleBuffer) {
        guard let image = CMSampleBufferGetImageBuffer(sample), slot.wait(timeout:.now()) == .success else { return }
        defer { slot.signal() }
        let orientation = (CMGetAttachment(sample, key:RPVideoSampleOrientationKey as CFString,
                                            attachmentModeOut:nil) as? NSNumber)?.intValue
        guard let rotation = BroadcastWire.rotation(orientation ?? 1) else { return }
        // Consume ReplayKit's pixel buffer before its capture callback returns.
        queue.sync {
            sender.encode(image,rotation:rotation,screen:true,textPriority:textPriority)
        }
    }

    func stop() {
        sender.stop()
        queue.async { [self] in
            turned = nil
            turning = nil
            if camera.isRunning { camera.stopRunning() }
        }
    }
}

final class CallVideo: ObservableObject {
    @Published private(set) var local: VideoKind = .off
    @Published private(set) var selection = VideoSelection()
    @Published private(set) var gallery = VideoGallery()
    let player = GalleryPlayer()
    var remote: VideoKind { selection.current?.kind ?? .off }
    @Published private var viewingMode = VideoViewing.waiting
    var viewing: Bool { viewingMode.active }
    @Published private(set) var camera: AVCaptureSession?
    @Published private(set) var picture: CGImage?
    @Published private(set) var asking = false
    @Published private(set) var front = true
    @Published var problem: String?
    var sharingChanged: ((Bool) -> Void)?
    private var call = ""
    private var budget = VideoBudget()
    private var capture: VideoCapture?
    private var startingScreen = false
    private var screenOn = false
    private var broadcast: BroadcastHost?
    @Published private(set) var pickingBroadcast = false
    var entireScreen: Bool { broadcast != nil && local == .screen }
    private var sendOff = false
    private var decoder: VideoDecoder?
    private let decode = DispatchQueue(label:"app.shenzhen.messenger.video.receive", qos:.userInitiated)
    private var chain = PictureChain()
    private var refusedSince: TimeInterval?
    private var lastRequest: TimeInterval = -.infinity
    private var cameraRequest: UUID?
    @Published private(set) var receivesVideo = false
    @Published private(set) var canShare = false
    @Published private(set) var paused = false
    @Published private var support = VideoSupport()
    private var sendFormat: VideoFormat?
    private var receiveFormat: VideoFormat?
    private var missedKeys = 0

    func capabilities(_ fields: inout JSON, sending: Bool = true, receiving: Bool = true) {
        var advertised = support
        if !sending { advertised.send = [] }
        if !receiving { advertised.receive = [] }
        advertised.advertise(&fields)
    }

    /// Withdraw both directions while covered. The camera and ReplayKit
    /// require a fresh user action on return. A manual Hide stays in effect.
    func suspend(_ fields: inout JSON) {
        capabilities(&fields,sending:false,receiving:false)
        fields["video_kind"] = "off"
        fields["video_gallery"] = false
        sendOff = false
    }

    private func selectSender(_ codec: VideoFormat?) {
        guard sendFormat != codec else { return }
        sendFormat = codec
        canShare = codec != nil
        capture?.sender.select(codec)
    }

    private func selectReceiver(_ codec: VideoFormat?) {
        guard receiveFormat != codec else { return }
        receiveFormat = codec
        receivesVideo = codec != nil
        missedKeys = 0
        if viewing && !gallery.supported {
            picture = nil
            decoder = codec == nil ? nil : VideoDecoder()
            chain = PictureChain()
        }
    }

    /// The camera the person turned on stays on while the line is gone, so that their picture comes back by itself.
    private var keepsCamera: Bool { local == .camera || cameraRequest != nil }

    /// Only a device that says it can't show the picture ends it, and not at once: it may still be starting.
    private func refusal(_ response: JSON) {
        guard local == .camera, response.flag("video_refused") else { refusedSince = nil; return }
        let now = ProcessInfo.processInfo.systemUptime
        guard let since = refusedSince else { refusedSince = now; return }
        guard now - since >= 10 else { return }
        refusedSince = nil
        stop()
        problem = "They can’t see video on their device, so your camera is off. Your voice call continues."
    }

    private func failed(_ codec: VideoFormat, sending: Bool) {
        support.failed(codec,sending:sending)
        if sending {
            selectSender(nil)
            if support.send.isEmpty {
                stop()
                problem = "Camera and screen sharing aren’t available. Your voice call can continue."
            }
        } else {
            selectReceiver(nil)
            if support.receive.isEmpty {
                resetView()
                problem = "This device can’t display the incoming video."
            }
        }
    }


    // Called only after the voice call's peer, direct route and user acceptance are verified.
    func receive(_ response: JSON, callID: String, sending: Bool = true, receiving: Bool = true) {
        if call != callID {
            clear()
            call = callID
            decode.async { [weak self] in
                let formats = VideoSupport.probe()
                DispatchQueue.main.async {
                    guard let self, self.call == callID else { return }
                    self.support = formats
                }
            }
        }
        refusal(response)
        let ready = response.flag("video_ready") && !response.flag("reconnecting")
        var next = selection
        let changed = next.update(response,ready:ready && receiving)
        var updated = gallery
        let reset = updated.update(response,selection:next,ready:ready && receiving)
        let revoke = (updated.supported || gallery.supported) ? reset : changed
        if viewing && revoke {
            resetView()
            updated.choose(.automatic)
        }
        if updated != gallery { gallery = updated }
        if next != selection { selection = next }
        guard ready else {
            if receivesVideo || canShare || viewing || !keepsCamera && (local != .off || asking) {
                if !keepsCamera { stop() }
                resetView()
                selectSender(nil)
                selectReceiver(nil)
            }
            return
        }
        let sender = sending ? VideoFormat(rawValue:response.text("video_send_codec")) : nil
        let receiver = receiving ? VideoFormat(rawValue:response.text("video_receive_codec")) : nil
        if let sender, support.send.contains(sender) {
            selectSender(sender)
        } else {
            selectSender(nil)
            // Only wait for a downgrade if the helper is still reporting the failed codec.
            if sender == nil && !keepsCamera && (local != .off || asking) { stop() }
        }
        if let receiver, support.receive.contains(receiver) {
            selectReceiver(receiver)
        } else {
            selectReceiver(nil)
            if receiver == nil && viewing && !gallery.supported { resetView() }
        }
        // Select the incoming direct feed or sole group presentation
        // before processing its first keyframe. This never starts capture.
        let allowed = receiving && !asking && !startingScreen && local != .screen
            && (gallery.supported ? canViewGroup : receivesVideo)
        let follow = viewingMode.following(selection, gallery:gallery, permitted:allowed)
        if follow != viewingMode {
            if follow == .automatic {
                if gallery.supported { openGroup(.automatic) }
                else if let source = selection.current { open(source, mode:.automatic) }
            } else { resetView() }
        }
        budget = VideoBudget(response)
        if paused != budget.paused { paused = budget.paused }
        capture?.sender.feedback(budget)
        if gallery.supported {
            guard viewing, local != .screen else { return }
            player.receive(response,gallery:gallery,formats:support.receive) { [weak self] codec in
                guard let self, self.viewing else { return }
                self.failed(codec,sending:false)
            }
            return
        }
        guard viewing, let decoder, remote != .off, local != .screen,
              let packet = VideoPacket(frame:response), packet.codec == receiveFormat else { return }
        chain.add(packet)
        showNext(decoder)
    }

    private func showNext(_ decoder: VideoDecoder) {
        guard let packet = chain.next() else { return }
        decode.async { [weak self] in
            let image = autoreleasepool { decoder.decode(packet) }
            DispatchQueue.main.async {
                guard let self, self.decoder === decoder && self.viewing else { return }
                self.chain.finished(image != nil)
                defer { if self.decoder === decoder { self.showNext(decoder) } }
                if let image {
                    self.picture = image
                    self.missedKeys = 0
                } else {
                    if packet.key {
                        self.missedKeys += 1
                        if self.missedKeys >= 2 { self.failed(packet.codec,sending:false) }
                    }
                }
            }
        }
    }

    func poll(_ fields: inout JSON, callID: String) {
        guard callID == call, !call.isEmpty else { return }
        selection.attach(to:&fields)
        gallery.attach(to:&fields,viewing:viewing)
        if sendOff {
            fields["video_kind"] = "off"
            sendOff = false
        } else if entireScreen, let broadcast, let sendFormat {
            if let frame = broadcast.take(callID:callID,budget:budget,codec:sendFormat) {
                frame.attach(to:&fields,kind:.screen)
            }
        } else if local != .off, let frame = capture?.sender.take(), frame.codec == sendFormat {
            frame.attach(to:&fields, kind:local)
        }
        let now = ProcessInfo.processInfo.systemUptime
        if (decoder != nil && chain.needsKey || player.needsKey) && viewing && now - lastRequest >= (gallery.supported ? 1.0 : 0.35) {
            fields["video_request_idr"] = true
            lastRequest = now
        }
    }

    var canViewGroup: Bool {
        gallery.supported && !gallery.catalog.isEmpty && !support.receive.isEmpty
    }

    func viewGroup() { openGroup(.requested) }

    private func openGroup(_ mode: VideoViewing) {
        guard !call.isEmpty, canViewGroup, !asking, local != .screen else { return }
        lastRequest = -.infinity
        player.display(gallery.visible)
        viewingMode = mode
    }

    func layout(_ mode: VideoGallery.Layout) {
        guard viewing && gallery.supported && gallery.layout != mode else { return }
        gallery.choose(mode)
        guard gallery.layout == mode else { return }
        viewingMode = .requested
        player.display(gallery.visible)
        lastRequest = -.infinity
    }

    func focus(_ id: String) {
        guard !gallery.supported else { return }
        var next = selection
        guard next.select(id) else { return }
        resetView()
        selection = next
    }

    func view(_ expected: VideoSource) { open(expected, mode:.requested) }

    private func open(_ expected: VideoSource, mode: VideoViewing) {
        guard !call.isEmpty, !gallery.supported, receivesVideo, selection.current == expected, local != .screen, !asking else { return }
        lastRequest = -.infinity
        decoder = VideoDecoder()
        chain = PictureChain()
        viewingMode = mode
    }

    func hide() {
        viewingMode = .hidden
        resetView()
    }

    func resetView() {
        player.display([])
        if gallery.supported { gallery.choose(.automatic) }
        picture = nil
        decoder = nil
        chain = PictureChain()
        if viewingMode != .hidden { viewingMode = .waiting }
    }

    private func source() -> VideoCapture {
        let input = VideoCapture()
        capture = input
        input.sender.select(sendFormat)
        input.sender.feedback(budget)
        input.sender.failure = { [weak self, weak input] codec in
            guard let self, let input, self.capture === input, self.sendFormat == codec else { return }
            self.failed(codec,sending:true)
        }
        input.failure = { [weak self, weak input] in
            guard let self, let input, self.capture === input else { return }
            self.stop()
            self.problem = "Video isn’t available. Your voice call can continue."
        }
        return input
    }

    private func canStart() -> Bool {
        guard !call.isEmpty && !asking && !startingScreen && local == .off else { return false }
        guard canShare else { problem = "This connection does not support video."; return false }
        problem = nil
        return true
    }

    func startCamera(front useFront: Bool = true) {
        guard canStart() else { return }
        front = useFront
        let request = UUID()
        cameraRequest = request
        asking = true
        AVCaptureDevice.requestAccess(for:.video) { [weak self] allowed in
            DispatchQueue.main.async {
                guard let self, self.cameraRequest == request else { return }
                self.cameraRequest = nil
                self.asking = false
                guard allowed else { self.problem = "Allow camera access for SZ Chat in Settings to share video."; return }
                let input = self.source()
                self.local = .camera
                input.startCamera(front:useFront) { [weak self, weak input] in
                    guard let self, let input, self.capture === input else { return }
                    self.camera = input.camera
                }
            }
        }
    }

    func flip() {
        guard local == .camera else { return }
        stop()
        startCamera(front:!front)
    }

    func setTextPriority(_ enabled: Bool) {
        guard local == .screen else { return }
        broadcast?.textPriority = enabled
        capture?.setTextPriority(enabled)
    }

    func prepareBroadcast(textPriority: Bool) {
        guard canStart(), BroadcastHost.available, UIApplication.shared.isProtectedDataAvailable,
              UIApplication.shared.applicationState == .active else { return }
        guard let session = try? BroadcastHost(callID:call,textPriority:textPriority) else {
            problem = "Couldn’t open the iOS broadcast picker."
            return
        }
        resetView()
        broadcast = session
        asking = true
        pickingBroadcast = true
        session.started = { [weak self, weak session] in
            guard let self, let session, self.broadcast === session else { return }
            guard self.call == session.callID, self.canShare, self.pickingBroadcast,
                  UIApplication.shared.isProtectedDataAvailable else { self.stop(); return }
            self.pickingBroadcast = false
            self.asking = false
            self.local = .screen
            self.sharingChanged?(true)
        }
        session.ended = { [weak self, weak session] in
            guard let self, let session, self.broadcast === session else { return }
            self.stop()
        }
    }

    func cancelPicker() {
        if pickingBroadcast { stop() }
    }

    /// While sharing another app, keep bitrate and codec feedback alive.
    /// Do not activate remote decoding or any additional capture source.
    func broadcastFeedback(_ response: JSON, callID: String) {
        guard entireScreen else { return }
        guard callID == call, response.flag("video_ready"), !response.flag("reconnecting"),
              let codec = VideoFormat(rawValue:response.text("video_send_codec")),
              support.send.contains(codec) else { stop(); return }
        selectSender(codec)
        budget = VideoBudget(response)
        if paused != budget.paused { paused = budget.paused }
    }

    /// This option always uses app-only ReplayKit capture.
    func startScreen(textPriority: Bool = true) {
        guard canStart() else { return }
        let recorder = RPScreenRecorder.shared()
        guard recorder.isAvailable, !recorder.isRecording else {
            problem = "Screen sharing is unavailable right now."
            return
        }
        resetView()
        let input = source()
        asking = true
        startingScreen = true
        input.setTextPriority(textPriority)
        recorder.isMicrophoneEnabled = false
        recorder.isCameraEnabled = false
        recorder.startCapture(handler:{ [weak input] sample, type, error in
            if error != nil { DispatchQueue.main.async { input?.failure?() }; return }
            if type == .video { input?.screen(sample) }
        }, completionHandler:{ [weak self, weak input] error in
            DispatchQueue.main.async {
                guard let self else { return }
                self.startingScreen = false
                guard let input, self.capture === input else {
                    if error == nil { recorder.stopCapture(handler:nil) }
                    return
                }
                self.asking = false
                guard error == nil else {
                    self.stop()
                    self.problem = "Screen sharing did not start."
                    return
                }
                self.screenOn = true
                self.local = .screen
                self.sharingChanged?(true)
            }
        })
    }

    func stop() {
        broadcast?.stop()
        if entireScreen { sharingChanged?(false) }
        broadcast = nil
        pickingBroadcast = false
        cameraRequest = nil
        asking = false
        capture?.stop()
        capture = nil
        camera = nil
        if screenOn {
            screenOn = false
            RPScreenRecorder.shared().stopCapture(handler:nil)
            sharingChanged?(false)
        }
        refusedSince = nil
        if local != .off { sendOff = true }
        local = .off
    }

    func clear() {
        stop()
        resetView()
        viewingMode = .waiting
        selection = VideoSelection()
        gallery = VideoGallery()
        sendOff = false
        problem = nil
        call = ""
        budget = VideoBudget()
        paused = false
        support = VideoSupport()
        selectSender(nil)
        selectReceiver(nil)
    }
}
