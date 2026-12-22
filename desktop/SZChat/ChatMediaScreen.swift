import ScreenCaptureKit

final class DesktopScreen: NSObject, SCContentSharingPickerObserver {
    let capture: DesktopCapture
    private var stream: SCStream?
    private var active = false
    var ready: (() -> Void)?

    init(_ capture: DesktopCapture) { self.capture = capture }

    func present() {
        let picker = SCContentSharingPicker.shared
        var choices = SCContentSharingPickerConfiguration()
        choices.allowedPickerModes = [.singleWindow, .singleDisplay]
        if let bundle = Bundle.main.bundleIdentifier { choices.excludedBundleIDs = [bundle] }
        choices.allowsChangingSelectedContent = false
        picker.defaultConfiguration = choices
        picker.maximumStreamCount = 1
        picker.add(self)
        active = true
        picker.isActive = true
        picker.present()
    }

    func stop() {
        guard active else { return }
        active = false
        let picker = SCContentSharingPicker.shared
        picker.remove(self)
        picker.isActive = false
        stream?.stopCapture(completionHandler:nil)
        stream = nil
    }

    func contentSharingPicker(_ picker: SCContentSharingPicker, didCancelFor stream: SCStream?) {
        DispatchQueue.main.async { [weak self] in self?.capture.ended?() }
    }

    func contentSharingPickerStartDidFailWithError(_ error: Error) {
        DispatchQueue.main.async { [weak self] in self?.capture.failure?() }
    }

    func contentSharingPicker(_ picker: SCContentSharingPicker, didUpdateWith filter: SCContentFilter,
                              for stream: SCStream?) {
        DispatchQueue.main.async { [weak self] in self?.begin(filter) }
    }

    private func begin(_ filter: SCContentFilter) {
        guard active, stream == nil else { return }
        let size = filter.contentRect.size
        guard size.width > 0, size.height > 0 else { capture.failure?(); return }
        let scale = min(CGFloat(filter.pointPixelScale), 1920/max(size.width,size.height),
                        1080/min(size.width,size.height))
        let options = SCStreamConfiguration()
        options.width = max(2,Int(size.width * scale) & ~1)
        options.height = max(2,Int(size.height * scale) & ~1)
        options.pixelFormat = kCVPixelFormatType_32BGRA
        options.capturesAudio = false
        if #available(macOS 15, *) { options.captureMicrophone = false }
        options.minimumFrameInterval = CMTime(value:1,timescale:15)
        options.queueDepth = 4
        let next = SCStream(filter:filter, configuration:options, delegate:capture)
        do { try capture.addScreen(next) }
        catch { capture.failure?(); return }
        stream = next
        next.startCapture { [weak self] error in
            DispatchQueue.main.async {
                guard let self, self.active else {
                    if error == nil { next.stopCapture(completionHandler:nil) }
                    return
                }
                if error != nil { self.capture.failure?() }
                else { self.ready?() }
            }
        }
    }
}
