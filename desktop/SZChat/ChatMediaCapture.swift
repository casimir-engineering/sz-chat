import AVFoundation
import CoreImage
import ScreenCaptureKit

final class DesktopCapture: NSObject, AVCaptureVideoDataOutputSampleBufferDelegate, AVCaptureMetadataOutputObjectsDelegate, SCStreamOutput, SCStreamDelegate {
    let sender = VideoSender()
    private var queue: DispatchQueue { sender.queue }
    private var videoOutput: AVCaptureVideoDataOutput?
    private var screenImage: CVPixelBuffer?
    private var textPriority = true

    func setTextPriority(_ enabled: Bool) {
        queue.async { [weak self] in self?.textPriority = enabled }
    }

    private var refresh: DispatchSourceTimer?
    private var camera: AVCaptureSession?
    private var interruption: NSObjectProtocol?
    private let previewContext = CIContext(options:[.cacheIntermediates:false])
    private let previewSlot = DispatchSemaphore(value:1)
    private var previewTime: TimeInterval = -.infinity
    var preview: ((CGImage) -> Void)?
    var ended: (() -> Void)?
    var failure: (() -> Void)?

    private func fail() {
        DispatchQueue.main.async { [weak self] in self?.failure?() }
    }

    func startCamera(ready: @escaping () -> Void) {
        queue.async { [self] in
            let camera = AVCaptureSession()
            self.camera = camera
            guard AVCaptureDevice.authorizationStatus(for:.video) == .authorized,
                  let device = AVCaptureDevice.default(for:.video),
                  let input = try? AVCaptureDeviceInput(device:device), camera.canAddInput(input) else { fail(); return }
            if camera.canSetSessionPreset(.hd1920x1080) { camera.sessionPreset = .hd1920x1080 }
            else if camera.canSetSessionPreset(.hd1280x720) { camera.sessionPreset = .hd1280x720 }
            camera.addInput(input)
            let output = AVCaptureVideoDataOutput()
            output.alwaysDiscardsLateVideoFrames = true
            output.videoSettings = [kCVPixelBufferPixelFormatTypeKey as String:kCVPixelFormatType_32BGRA]
            output.setSampleBufferDelegate(self, queue:queue)
            guard camera.canAddOutput(output) else { fail(); return }
            camera.addOutput(output)
            // The others see the picture as it is. Only one's own preview is a mirror.
            if let link = output.connection(with:.video), link.isVideoMirroringSupported {
                link.automaticallyAdjustsVideoMirroring = false
                link.isVideoMirrored = false
            }
            videoOutput = output
            let metadata = AVCaptureMetadataOutput()
            if camera.canAddOutput(metadata) {
                camera.addOutput(metadata)
                if metadata.availableMetadataObjectTypes.contains(.face) {
                    metadata.setMetadataObjectsDelegate(self, queue:queue)
                    metadata.metadataObjectTypes = [.face]
                }
            }
            interruption = NotificationCenter.default.addObserver(forName:AVCaptureSession.runtimeErrorNotification,
                object:camera, queue:nil) { [weak self] _ in self?.fail() }
            guard !sender.cancelled else { return }
            camera.startRunning()
            guard camera.isRunning else { fail(); return }
            DispatchQueue.main.async(execute:ready)
        }
    }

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
        guard let image = CMSampleBufferGetImageBuffer(sample) else { return }
        sender.encode(image,screen:false)
        let now = ProcessInfo.processInfo.systemUptime
        guard now - previewTime >= 0.1, previewSlot.wait(timeout:.now()) == .success else { return }
        previewTime = now
        let source = CIImage(cvPixelBuffer:image)
        let scale = min(1,320/max(source.extent.width, source.extent.height))
        let scaled = source.transformed(by:CGAffineTransform(scaleX:-scale, y:scale))
        let thumbnail = previewContext.createCGImage(scaled,from:scaled.extent)
        // The slot is given back even when the camera is gone by then: macOS ends the app otherwise.
        DispatchQueue.main.async { [weak self, previewSlot] in
            defer { previewSlot.signal() }
            if let thumbnail { self?.preview?(thumbnail) }
        }
    }

    func addScreen(_ stream: SCStream) throws {
        try stream.addStreamOutput(self, type:.screen, sampleHandlerQueue:queue)
        queue.async { [self] in
            let timer = DispatchSource.makeTimerSource(queue:queue)
            timer.schedule(deadline:.now() + 0.25, repeating:0.25)
            timer.setEventHandler { [weak self] in
                guard let self, let image = self.screenImage else { return }
                // Unchanged windows can stop producing frames before a viewer requests a key.
                self.sender.encode(image,screen:true,textPriority:self.textPriority)
            }
            refresh = timer
            timer.resume()
        }
    }

    func stream(_ stream: SCStream, didStopWithError error: Error) {
        DispatchQueue.main.async { [weak self] in self?.ended?() }
    }

    func stream(_ stream: SCStream, didOutputSampleBuffer sample: CMSampleBuffer, of type: SCStreamOutputType) {
        guard type == .screen, sample.isValid,
              let info = (CMSampleBufferGetSampleAttachmentsArray(sample,createIfNecessary:false)
                          as? [[SCStreamFrameInfo:Any]])?.first,
              let code = info[.status] as? Int, let status = SCFrameStatus(rawValue:code) else { return }
        guard status != .idle else { return }
        guard status == .complete, let image = sample.imageBuffer else {
            screenImage = nil
            if status == .stopped || status == .suspended || status == .blank {
                DispatchQueue.main.async { [weak self] in self?.ended?() }
            }
            return
        }
        screenImage = image
        sender.encode(image,screen:true,textPriority:textPriority)
    }

    #if SZCHAT_MEDIA_TESTS
    func submit(_ image: CVPixelBuffer, screen: Bool) {
        queue.async { [self] in sender.encode(image,screen:screen,textPriority:textPriority) }
    }

    #endif

    func stop() {
        sender.stop()
        queue.async { [self] in
            if let interruption { NotificationCenter.default.removeObserver(interruption) }
            refresh?.cancel()
            refresh = nil
            screenImage = nil
            if let camera, camera.isRunning { camera.stopRunning() }
            camera = nil
        }
    }
}
