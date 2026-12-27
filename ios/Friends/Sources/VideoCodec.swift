import VideoToolbox
import CoreImage
import Vision

extension VideoFormat {
    var type: CMVideoCodecType {
        switch self {
        case .av1: return kCMVideoCodecType_AV1
        case .hevc: return kCMVideoCodecType_HEVC
        case .avc: return kCMVideoCodecType_H264
        }
    }
}

/// Tests can explicitly exercise the software codecs. A physical device must verify
/// the hardware session, except for the compatibility AVC encoder on iOS 17.0–17.3.
private enum VideoHardware {
    static let required: Bool = {
        #if targetEnvironment(simulator) || os(macOS)
        return false
        #else
        return true
        #endif
    }()

    static func accelerated(_ session: VTSession, key: CFString) -> Bool {
        var value: Unmanaged<CFTypeRef>?
        return VTSessionCopyProperty(session,key:key,allocator:nil,valueOut:&value) == noErr &&
            (value?.takeRetainedValue() as? Bool) == true
    }
}

/// Masks stay on the sender. They affect source detail before compression, never the wire format.
enum VideoPriority {
    static func apply(_ source: CIImage, tuning: VideoTuning, textPriority: Bool = true,
                      crop: CGRect = CGRect(x:0,y:0,width:1,height:1), faces: [FacePriority] = []) -> CIImage {
        guard tuning.saturation < 1, !tuning.screen || textPriority else { return source }
        let extent = source.extent
        func color(_ amount: Double) -> CIImage {
            source.applyingFilter("CIColorControls", parameters:[kCIInputSaturationKey:amount])
        }
        guard tuning.backgroundRadius > 0 else { return color(tuning.saturation) }
        let mask: CIImage
        if tuning.screen {
            mask = screenMask(source)
        } else if let priority = faceMask(faces,crop:crop,extent:extent) {
            mask = priority
        } else {
            // No face metadata: preserve full-frame luminance detail.
            return color(tuning.saturation)
        }
        let weight = (faces.map(\.strength).max() ?? 0) * 0.55
        let protected = tuning.screen ? source : color(tuning.saturation + (1 - tuning.saturation) * weight)
        let background = color(tuning.saturation).clampedToExtent()
            .applyingGaussianBlur(sigma:tuning.backgroundRadius).cropped(to:extent)
        return protected.applyingFilter("CIBlendWithMask",parameters:[
            kCIInputBackgroundImageKey:background,kCIInputMaskImageKey:mask
        ]).cropped(to:extent)
    }

    static func faceMask(_ faces: [FacePriority], crop: CGRect, extent: CGRect) -> CIImage? {
        guard let strength = faces.map(\.strength).max(), strength > 0, crop.width > 0, crop.height > 0 else { return nil }
        func gray(_ value: CGFloat) -> CIColor { CIColor(red:value,green:value,blue:value) }
        let floor = 1 - min(1,strength)
        var mask = CIImage(color:gray(floor)).cropped(to:extent)
        for face in FacePriority.compact(faces) where face.strength > 0 && face.bounds.intersects(crop) {
            let box = face.bounds
            let x = extent.minX + (box.midX - crop.minX) / crop.width * extent.width
            let y = extent.minY + (crop.maxY - box.midY) / crop.height * extent.height
            let rx = box.width * 1.12 / crop.width * extent.width
            let ry = box.height * 1.23 / crop.height * extent.height
            guard rx > 0, ry > 0, let gradient = CIFilter(name:"CIRadialGradient",parameters:[
                "inputCenter":CIVector(x:0,y:0),"inputRadius0":59,"inputRadius1":100,
                "inputColor0":gray(floor + face.strength),"inputColor1":gray(floor)
            ])?.outputImage else { continue }
            let oval = gradient.transformed(by:CGAffineTransform(a:rx / 100,b:0,c:0,d:ry / 100,tx:x,ty:y)).cropped(to:extent)
            mask = mask.applyingFilter("CIMaximumCompositing",parameters:[kCIInputBackgroundImageKey:oval])
        }
        return mask
    }

    static func screenMask(_ source: CIImage) -> CIImage {
        let image = source.clampedToExtent().applyingFilter("CILinearToSRGBToneCurve")
        // Work at the encoder's resolution. Suppress pixel noise before
        // measuring local contrast. The strongest channel keeps colored
        // strokes visible without counting gray noise three times.
        let fine = image.applyingGaussianBlur(sigma:0.6)
        let difference = fine.applyingFilter("CIDifferenceBlendMode",parameters:[
            kCIInputBackgroundImageKey:image.applyingGaussianBlur(sigma:3)
        ])
        let strength = CIVector(x:9,y:0,z:0,w:0)
        let strokes = difference.applyingFilter("CIMaximumComponent")
            .applyingFilter("CIColorMatrix",parameters:[
                "inputRVector":strength,"inputGVector":strength,"inputBVector":strength,
                "inputAVector":CIVector(x:0,y:0,z:0,w:0),"inputBiasVector":CIVector(x:-0.315,y:-0.315,z:-0.315,w:1)
            ]).applyingFilter("CIColorClamp")
        // Join strokes across the narrow gaps within a word. The small
        // surrounding band keeps counters and anti-aliased edges intact.
        return strokes.applyingFilter("CIMorphologyRectangleMaximum", parameters:[
            "inputWidth":7, "inputHeight":5
        ]).applyingGaussianBlur(sigma:0.9).cropped(to:source.extent)
    }
}

/// Serial capture queue. Output handlers are asynchronous and never retain the capture session.
final class VideoEncoder {
    private var encoder: VTCompressionSession?
    let codec: VideoFormat

    init(codec: VideoFormat = .avc) { self.codec = codec }
    private var dimensions = CGSize.zero
    private var bitrate = 0
    private var expectedFPS = 0
    private var floor = 0
    private var previousTuning: VideoTuning?
    private var lastFrame: TimeInterval = -.infinity
    private var due: TimeInterval = -.infinity
    private var lastKey: TimeInterval = -.infinity
    private let context = CIContext(options:[.cacheIntermediates:false])

    func stop() {
        if let encoder { VTCompressionSessionInvalidate(encoder) }
        encoder = nil
    }

    deinit { stop() }

    private func configure(_ size: CGSize, tuning: VideoTuning, radio: Bool, retries: Int) -> Bool {
        stop()
        var session: VTCompressionSession?
        let attributes: [CFString:Any] = [kCVPixelBufferPixelFormatTypeKey:kCVPixelFormatType_32BGRA,
            kCVPixelBufferIOSurfacePropertiesKey:[:]]
        guard codec != .av1 else { return false }
        var spec = [CFString:Any]()
        if VideoHardware.required {
            if #available(iOS 17.4, *) { spec[kVTVideoEncoderSpecification_RequireHardwareAcceleratedVideoEncoder] = true }
            else if codec != .avc { return false }
        }
        let code = VTCompressionSessionCreate(allocator:nil, width:Int32(size.width), height:Int32(size.height),
            codecType:codec.type, encoderSpecification:spec as CFDictionary, imageBufferAttributes:attributes as CFDictionary,
            compressedDataAllocator:nil, outputCallback:nil, refcon:nil, compressionSessionOut:&session)
        guard code == noErr, let session else { return false }
        // Some software codecs reject the explicit constrained preset. Verify the emitted
        // SPS still advertises the constrained baseline subset before sending any keyframe.
        let key = kVTCompressionPropertyKey_ProfileLevel
        let preset = codec == .hevc ? kVTProfileLevel_HEVC_Main_AutoLevel : kVTProfileLevel_H264_ConstrainedBaseline_AutoLevel
        let profile = VTSessionSetProperty(session, key:key, value:preset)
        guard profile == noErr || (codec == .avc && VTSessionSetProperty(session, key:key, value:kVTProfileLevel_H264_Baseline_AutoLevel) == noErr) else {
            VTCompressionSessionInvalidate(session)
            return false
        }
        let limited = radio || tuning.burstLimit != nil
        let properties: [CFString:Any] = [
            kVTCompressionPropertyKey_RealTime:true, kVTCompressionPropertyKey_AllowFrameReordering:false,
            kVTCompressionPropertyKey_ExpectedFrameRate:limited ? Int(tuning.fps) : 15, kVTCompressionPropertyKey_MaxKeyFrameInterval:limited ? 30 : 600,
            kVTCompressionPropertyKey_MaxKeyFrameIntervalDuration:limited ? (radio && tuning.burstLimit != nil ? 8 : 4) : 20
        ]
        guard VTSessionSetProperties(session, propertyDictionary:properties as CFDictionary) == noErr else {
            VTCompressionSessionInvalidate(session)
            return false
        }
        if codec == .hevc {
            _ = VTSessionSetProperty(session,key:kVTCompressionPropertyKey_AllowOpenGOP,value:kCFBooleanFalse)
        }
        if limited {
            // VideoToolbox chooses its first IDR parameters during preparation.
            // Set the low rate before that decision, including on each retry.
            _ = VTSessionSetProperty(session,key:kVTCompressionPropertyKey_AverageBitRate,
                                     value:(tuning.encoderKbps * 1000) as NSNumber)
            if retries > 0 || tuning.burstLimit != nil {
                let minimum = min(48, tuning.burstLimit == nil ? 29 + 6 * retries : 28 + 5 * retries)
                _ = VTSessionSetProperty(session,key:kVTCompressionPropertyKey_MinAllowedFrameQP,value:minimum as NSNumber)
            }
        }
        if VideoHardware.required {
            _ = VTSessionSetProperty(session,key:kVTCompressionPropertyKey_MaxFrameDelayCount,value:0 as NSNumber)
        }
        guard VTCompressionSessionPrepareToEncodeFrames(session) == noErr else {
            VTCompressionSessionInvalidate(session)
            return false
        }
        if #available(iOS 17.4, *), VideoHardware.required,
           !VideoHardware.accelerated(session,key:kVTCompressionPropertyKey_UsingHardwareAcceleratedVideoEncoder) {
            VTCompressionSessionInvalidate(session)
            return false
        }
        dimensions = size
        bitrate = 0
        floor = 0
        expectedFPS = 0
        lastKey = -.infinity
        encoder = session
        return true
    }

    /// A sharp whole picture outgrows what one message carries. A coarser one of the
    /// same size looks better than a small one, and the pictures after it sharpen it again.
    private func compress(_ session: VTCompressionSession, key: Bool, retries: Int) {
        let next = key && retries > 0 ? 22 + 5 * min(VideoSender.compressions,retries) : 0
        guard next != floor else { return }
        floor = next
        _ = VTSessionSetProperty(session,key:kVTCompressionPropertyKey_MinAllowedFrameQP,value:next as NSNumber)
    }

    func encode(_ source: CVPixelBuffer, rotation: Int, kbps: Int, requestKey: Bool, datagram: Bool = true,
                radio: Bool = false, screen: Bool = false, textPriority: Bool = true, crop: CGRect = CGRect(x:0,y:0,width:1,height:1),
                faces: [FacePriority] = [], edgeLimit: Int = 1920, byteLimit: Int = VideoPacket.limit, retries: Int = 0,
                oversize: ((Int) -> Void)? = nil, output: @escaping (VideoPacket?) -> Void) -> Bool {
        let now = ProcessInfo.processInfo.systemUptime
        var tuning = VideoTuning(screen:screen,kbps:kbps,datagram:datagram,radio:radio)
        let rate = tuning.kbps
        let limited = radio || tuning.burstLimit != nil
        let interval = 1 / tuning.fps
        if limited {
            guard now - lastFrame >= 0.96 * interval else { return true }
        } else {
            // Pictures from a camera come a little early or late. Measured from the last one,
            // each early one would be left out, and 24 a second taken from 30 would be 15.
            guard now >= due - 0.4 / 30 else { return true }
            due = max(due,now - 0.5 * interval) + interval
        }
        if let previousTuning { tuning.smooth(from:previousTuning,elapsed:now - lastFrame) }
        previousTuning = tuning
        lastFrame = now
        let width = CVPixelBufferGetWidth(source)
        let height = CVPixelBufferGetHeight(source)
        guard width > 0 && height > 0 else { return false }
        let (picture, size) = tuning.dimensions(width:width,height:height,edgeLimit:edgeLimit,radio:radio)
        if encoder == nil || size != dimensions {
            guard configure(size,tuning:tuning,radio:radio,retries:retries) else { return false }
        }
        guard let encoder, let pool = VTCompressionSessionGetPixelBufferPool(encoder) else { return false }
        if expectedFPS != Int(tuning.fps) {
            expectedFPS = Int(tuning.fps)
            _ = VTSessionSetProperty(encoder,key:kVTCompressionPropertyKey_ExpectedFrameRate,value:expectedFPS as NSNumber)
        }
        if rate != bitrate {
            if radio && bitrate > 0 && rate > bitrate && retries == 0 {
                // The same dimensions can span several tiers. Release the
                // startup QP floor without discarding usable references.
                _ = VTSessionSetProperty(encoder,key:kVTCompressionPropertyKey_MinAllowedFrameQP,value:0 as NSNumber)
                _ = VTSessionSetProperty(encoder,key:kVTCompressionPropertyKey_MaxKeyFrameIntervalDuration,value:4 as NSNumber)
            }
            guard VTSessionSetProperty(encoder, key:kVTCompressionPropertyKey_AverageBitRate, value:(tuning.encoderKbps * 1000) as NSNumber) == noErr else { return false }
            bitrate = rate
        }
        var buffer: CVPixelBuffer?
        guard CVPixelBufferPoolCreatePixelBuffer(nil, pool, &buffer) == kCVReturnSuccess, let buffer else { return false }
        let full = CIImage(cvPixelBuffer:source)
        let selected = CGRect(x:crop.minX * full.extent.width, y:(1 - crop.maxY) * full.extent.height,
                              width:crop.width * full.extent.width, height:crop.height * full.extent.height)
        let content = full.cropped(to:selected).transformed(by:CGAffineTransform(translationX:-selected.minX,y:-selected.minY))
        let sx = picture.width / selected.width
        let sy = picture.height / selected.height
        // Strong downscaling without a low-pass filter aliases sensor noise
        // and thin strokes into expensive, unstable detail in tiny keyframes.
        let scaled = limited && min(sx, sy) < 0.5
            ? content.clampedToExtent().applyingFilter("CILanczosScaleTransform", parameters:[
                kCIInputScaleKey:sy, kCIInputAspectRatioKey:sx/sy
            ]).cropped(to:CGRect(origin:.zero,size:picture))
            : content.transformed(by:CGAffineTransform(scaleX:sx,y:sy))
        // Some hardware does not implement the optional QP control. If the
        // smallest image still overflows, avoid retrying identical keyframes.
        let filtered = limited && retries > 2 && max(size.width,size.height) <= 256
            ? scaled.clampedToExtent().applyingGaussianBlur(sigma:Double(retries - 2) * 0.65).cropped(to:scaled.extent)
            : scaled
        let prepared = VideoPriority.apply(filtered,tuning:tuning,textPriority:textPriority,crop:crop,faces:faces)
        if picture == size {
            context.render(prepared,to:buffer)
        } else {
            let offset = CGAffineTransform(translationX:(size.width-picture.width)/2, y:(size.height-picture.height)/2)
            let centered = prepared.cropped(to:CGRect(origin:.zero,size:picture)).transformed(by:offset)
            context.render(centered.composited(over:CIImage(color:.black)).cropped(to:CGRect(origin:.zero,size:size)),to:buffer)
        }
        // The other side asks for a whole picture when it needs one. Those made on a timer
        // cost sharpness; at a low rate VideoToolbox still inserts its own.
        #if os(macOS)
        let refresh = !limited && now - lastKey > 10
        #else
        let refresh = tuning.burstLimit == nil && now - lastKey > (radio ? 4 : 10)
        #endif
        let key = !lastKey.isFinite || refresh || (requestKey && now - lastKey >= 0.3)
        if key { lastKey = now }
        let properties: CFDictionary? = key ? [kVTEncodeFrameOptionKey_ForceKeyFrame:true] as CFDictionary : nil
        if !limited { compress(encoder,key:key,retries:retries) }
        let codec = self.codec
        let result = VTCompressionSessionEncodeFrame(encoder, imageBuffer:buffer,
            presentationTimeStamp:CMTime(seconds:now, preferredTimescale:90_000),
            duration:limited ? CMTime(value:1,timescale:Int32(tuning.fps)) : .invalid,
            frameProperties:properties, infoFlagsOut:nil) { status, _, sample in
            guard status == noErr, let sample else { output(nil); return }
            let edge = Int(max(size.width,size.height))
            if let oversize, sample.totalSampleSize > byteLimit { oversize(edge); return }
            guard let packet = Self.packet(sample,rotation:rotation,codec:codec) else { output(nil); return }
            if let oversize, packet.bytes.count > byteLimit { oversize(edge); return }
            output(packet)
        }
        return result == noErr
    }

    private static func packet(_ sample: CMSampleBuffer, rotation: Int, codec: VideoFormat) -> VideoPacket? {
        guard let format = CMSampleBufferGetFormatDescription(sample), let block = CMSampleBufferGetDataBuffer(sample) else { return nil }
        let count = CMBlockBufferGetDataLength(block)
        guard count > 0, count <= VideoPacket.limit else { return nil }
        var payload = Data(count:count)
        let status = payload.withUnsafeMutableBytes {
            CMBlockBufferCopyDataBytes(block, atOffset:0, dataLength:count, destination:$0.baseAddress!)
        }
        guard status == noErr else { return nil }
        var sets = [Data]()
        for index in 0..<(codec == .hevc ? 3 : 2) {
            var pointer: UnsafePointer<UInt8>?
            var length = 0
            var header: Int32 = 0
            let status: OSStatus
            if codec == .hevc {
                status = CMVideoFormatDescriptionGetHEVCParameterSetAtIndex(format, parameterSetIndex:index,
                    parameterSetPointerOut:&pointer, parameterSetSizeOut:&length, parameterSetCountOut:nil, nalUnitHeaderLengthOut:&header)
            } else {
                status = CMVideoFormatDescriptionGetH264ParameterSetAtIndex(format, parameterSetIndex:index,
                    parameterSetPointerOut:&pointer, parameterSetSizeOut:&length, parameterSetCountOut:nil, nalUnitHeaderLengthOut:&header)
            }
            guard status == noErr, let pointer, header == 4, length <= 4096 else { return nil }
            sets.append(Data(bytes:pointer, count:length))
        }
        guard codec == .hevc || (sets[0].count >= 3 && sets[0][1] == 66 && sets[0][2] & 0x40 != 0),
              let bytes = AnnexB.annexB(payload, parameters:sets,codec:codec) else { return nil }
        let size = CMVideoFormatDescriptionGetDimensions(format)
        return VideoPacket(bytes, rotation:rotation,codec:codec,width:Int(size.width),height:Int(size.height))
    }
}

final class VideoDecoder {
    private let context = CIContext(options:[.cacheIntermediates:false])
    private var format: CMVideoFormatDescription?
    private var decoder: VTDecompressionSession?
    private var parameters: [Data] = []

    deinit { if let decoder { VTDecompressionSessionInvalidate(decoder) } }

    private func configure(_ packet: VideoPacket, sets: [Data]) -> Bool {
        if parameters == sets && decoder != nil { return true }
        var description: CMVideoFormatDescription?
        let status: OSStatus
        switch packet.codec {
        case .av1:
            guard sets.count == 1 else { return false }
            let extensions: [CFString:Any] = [kCMFormatDescriptionExtension_SampleDescriptionExtensionAtoms:["av1C":sets[0]]]
            status = CMVideoFormatDescriptionCreate(allocator:nil,codecType:kCMVideoCodecType_AV1,
                width:Int32(packet.width),height:Int32(packet.height),extensions:extensions as CFDictionary,
                formatDescriptionOut:&description)
        case .hevc, .avc:
            guard sets.count == (packet.codec == .hevc ? 3 : 2) else { return false }
            let retained = sets.map { $0 as NSData }
            status = withExtendedLifetime(retained) {
                let ptrs = retained.map { $0.bytes.assumingMemoryBound(to:UInt8.self) }
                let lengths = retained.map(\.length)
                if packet.codec == .hevc {
                    return CMVideoFormatDescriptionCreateFromHEVCParameterSets(allocator:nil,parameterSetCount:3,
                        parameterSetPointers:ptrs,parameterSetSizes:lengths,nalUnitHeaderLength:4,
                        extensions:nil,formatDescriptionOut:&description)
                }
                return CMVideoFormatDescriptionCreateFromH264ParameterSets(allocator:nil,parameterSetCount:2,
                    parameterSetPointers:ptrs,parameterSetSizes:lengths,nalUnitHeaderLength:4,formatDescriptionOut:&description)
            }
        }
        guard status == noErr, let description else { return false }
        let size = CMVideoFormatDescriptionGetDimensions(description)
        guard VideoFormat.dimensions(Int(size.width),Int(size.height)) else { return false }
        if let decoder { VTDecompressionSessionInvalidate(decoder) }
        decoder = nil
        var spec: [CFString:Any] = [:]
        let require = VideoHardware.required || packet.codec == .av1
        if require {
            guard VTIsHardwareDecodeSupported(packet.codec.type) else { return false }
            spec[kVTVideoDecoderSpecification_RequireHardwareAcceleratedVideoDecoder] = true
        }
        guard VTDecompressionSessionCreate(allocator:nil,formatDescription:description,decoderSpecification:spec as CFDictionary,
            imageBufferAttributes:nil,outputCallback:nil,decompressionSessionOut:&decoder) == noErr, let decoder else { return false }
        _ = VTSessionSetProperty(decoder,key:kVTDecompressionPropertyKey_RealTime,value:kCFBooleanTrue)
        if require && !VideoHardware.accelerated(decoder,key:kVTDecompressionPropertyKey_UsingHardwareAcceleratedVideoDecoder) {
            VTDecompressionSessionInvalidate(decoder)
            self.decoder = nil
            return false
        }
        format = description
        parameters = sets
        return true
    }

    /// Synchronous decode on the dedicated serial queue. No frame reordering or disk cache.
    func decode(_ packet: VideoPacket) -> CGImage? {
        let payload: Data
        if packet.codec == .av1 {
            if packet.key {
                guard let atom = AV1Sequence.atom(packet.bytes,width:packet.width,height:packet.height),
                      configure(packet,sets:[atom]) else { return nil }
            }
            payload = packet.bytes
        } else {
            guard let unit = AnnexB.unpack(packet.bytes,codec:packet.codec), unit.key == packet.key else { return nil }
            if unit.key && !configure(packet,sets:[unit.video,unit.sequence,unit.picture].compactMap { $0 }) { return nil }
            payload = unit.payload
        }
        guard let decoder, let format, CMFormatDescriptionGetMediaSubType(format) == packet.codec.type else { return nil }
        let size = CMVideoFormatDescriptionGetDimensions(format)
        guard packet.width == 0 || (size.width == packet.width && size.height == packet.height) else { return nil }
        let length = payload.count
        var block: CMBlockBuffer?
        guard CMBlockBufferCreateWithMemoryBlock(allocator:nil, memoryBlock:nil, blockLength:length,
            blockAllocator:nil, customBlockSource:nil, offsetToData:0, dataLength:length, flags:0, blockBufferOut:&block) == noErr,
            let block else { return nil }
        let copied = payload.withUnsafeBytes {
            CMBlockBufferReplaceDataBytes(with:$0.baseAddress!, blockBuffer:block, offsetIntoDestination:0, dataLength:length)
        }
        var sample: CMSampleBuffer?
        guard copied == noErr,
              CMSampleBufferCreateReady(allocator:nil, dataBuffer:block, formatDescription:format, sampleCount:1,
                  sampleTimingEntryCount:0, sampleTimingArray:nil, sampleSizeEntryCount:1, sampleSizeArray:[length],
                  sampleBufferOut:&sample) == noErr, let sample else { return nil }
        var output: CVPixelBuffer?
        let status = VTDecompressionSessionDecodeFrame(decoder, sampleBuffer:sample, flags:[], infoFlagsOut:nil) {
            status, _, image, _, _ in if status == noErr { output = image }
        }
        guard status == noErr, let output else { return nil }
        let rotation: CGImagePropertyOrientation = switch packet.rotation {
        case 90: .right
        case 180: .down
        case 270: .left
        default: .up
        }
        let image = CIImage(cvPixelBuffer:output).oriented(rotation)
        return context.createCGImage(image, from:image.extent)
    }
}

/// Synthetic 256×144 black keyframes generated locally with FFmpeg (SVT-AV1, x265, x264).
/// Probe each direction separately, without asking the camera, microphone or ReplayKit for access.
extension VideoFormat {
    var probe: VideoPacket {
        let encoded: String
        switch self {
        case .av1: encoded = "EgAKCwIAAAUd/+PEr5AEMhQQAIsAgUUIIEAAAAMk/8yGt0Nn6A=="
        case .hevc: encoded = "AAAAAUABDAH//wFgAAADAJAAAAMAAAMAHroCQAAAAAFCAQEBYAAAAwCQAAADAAADAB6gCAgJFlukpMLwFoCAAAADAIAAAAeEAAAAAUQBwHPBiQAAASgBrGSklUSACr//UPTliAnQIA+K5tLXkBJTS7ZXFSvcD9gXOgAAAwAC2g=="
        case .avc: encoded = "AAAAAWdCwAvaBATsBEAAAAMAQAAAB4PFCqgAAAABaM4PyAAAAWWIhDomKAAJAsnJycnJycnJycnJycnJyddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddeA="

        }
        return VideoPacket(Data(base64Encoded:encoded)!,rotation:0,codec:self,width:256,height:144,key:true)!
    }
}

extension VideoSupport {
    static func probe() -> VideoSupport {
        var support = VideoSupport()
        for format in VideoFormat.allCases {
            if autoreleasepool(invoking:{ VideoDecoder().decode(format.probe) != nil }) { support.receive.append(format) }
            if format != .av1 && autoreleasepool(invoking:{ testEncoder(format) }) { support.send.append(format) }
        }
        return support
    }

    private static func testEncoder(_ codec: VideoFormat) -> Bool {
        var buffer: CVPixelBuffer?
        let options = [kCVPixelBufferIOSurfacePropertiesKey as String:[:] as [String:Any]] as CFDictionary
        guard CVPixelBufferCreate(nil,640,480,kCVPixelFormatType_32BGRA,options,&buffer) == kCVReturnSuccess,
              let buffer, CVPixelBufferLockBaseAddress(buffer,[]) == kCVReturnSuccess else { return false }
        memset(CVPixelBufferGetBaseAddress(buffer)!,0,CVPixelBufferGetBytesPerRow(buffer) * 480)
        CVPixelBufferUnlockBaseAddress(buffer,[])
        let encoder = VideoEncoder(codec:codec)
        defer { encoder.stop() }
        let ready = DispatchSemaphore(value:0)
        var valid = false
        let sent = encoder.encode(buffer,rotation:0,kbps:480,requestKey:true) { packet in
            valid = packet?.key == true && packet?.codec == codec
            ready.signal()
        }
        return sent && ready.wait(timeout:.now() + 0.8) == .success && valid
    }
}

/// Feedback from the same direct call. A congestion pause never withdraws consent or codec support.
struct VideoBudget {
    let rate: Int
    let key: Bool
    let udp: Bool
    let paused: Bool
    let probing: Bool
    let radio: Bool
    let frameBytes: Int
    var paced: Bool { radio || rate < 96 }

    init(rate: Int = 480, key: Bool = false, udp: Bool = false, paused: Bool = false, probing: Bool = false,
         radio: Bool = false, frameBytes: Int? = nil, most: Int? = nil) {
        self.radio = radio
        if radio {
            let tier = RadioVideoTier.at(probing ? 12 : rate)
            self.rate = tier.rate
            self.frameBytes = min(tier.bytes, frameBytes.flatMap { $0 > 0 ? $0 : nil } ?? tier.bytes)
        } else {
            let requested = probing ? 32 : rate
            self.rate = requested < 48 ? 32 : (requested < 96 ? 48 : requested)
            let limit = VideoBurstLimit.forSource(rate:self.rate,screen:false,radio:false)
            self.frameBytes = limit?.bytes ?? min(most.flatMap { $0 > 0 ? $0 : nil } ?? (udp ? VideoPacket.always : 44_800),VideoPacket.limit)
        }
        self.key = key
        self.udp = udp
        self.paused = paused
        self.probing = probing
    }

    init(_ response: JSON) {
        let transport = response.text("transport")
        let cap = response["video_frame_bytes"] as? Int
        let radio = transport == "bluetooth" || response.text("route") == "bluetooth" || (cap ?? 0) > 0
        let rate = response["video_kbps"] as? Int ?? (radio ? 12 : 480)
        let udp = !radio && (transport == "udp" || (transport == "mixed" && rate > 480))
        self.init(rate:rate,key:response["video_request_idr"] as? Bool ?? false,
                  udp:udp,paused:response["video_paused"] as? Bool ?? false,
                  probing:response["video_probing"] as? Bool ?? false,radio:radio,frameBytes:cap,most:response["video_max_bytes"] as? Int)
    }
}

/// One capture queue, a few pending packets. The polling thread invalidates stale callbacks immediately.
final class VideoSender {
    let queue = DispatchQueue(label:"app.shenzhen.szchat.camera",qos:.userInitiated)
    private let lock = NSLock()
    private var encoder: VideoEncoder?
    private var encodingGeneration: UUID?
    private var generation = UUID()
    private var framing = AutoFraming()
    private(set) var sensor = CGSize.zero
    private var format: VideoFormat?
    private var budget = VideoBudget()
    private var edgeLimit = 1920
    private var sizeRetries = 0
    private var lastOversize: TimeInterval = -.infinity
    fileprivate static let compressions = 4
    private var sendDeadline: TimeInterval = 0
    private var lastMetadata: TimeInterval = -.infinity
    private var lastDetection: TimeInterval = -.infinity
    private var detecting = false
    /// In order: at 30 a second the next picture can be ready before the last was taken.
    private var packets: [VideoPacket] = []
    private var packetKbps = 0
    private var forceKey = false
    private var failures = 0
    private var stopped = false
    var failure: ((VideoFormat) -> Void)?

    var cancelled: Bool { lock.withLock { stopped } }

    private func reset() {
        generation = UUID()
        packets = []
        sendDeadline = 0
        failures = 0
        forceKey = true
        queue.async { [self] in
            let current = lock.withLock { generation }
            if encodingGeneration != current {
                encoder?.stop()
                encoder = nil
            }
        }
    }

    func select(_ next: VideoFormat?) {
        lock.lock()
        defer { lock.unlock() }
        guard !stopped && format != next else { return }
        format = next
        sizeRetries = 0
        edgeLimit = 1920
        reset()
    }

    func feedback(_ next: VideoBudget) {
        lock.lock()
        defer { lock.unlock() }
        guard !stopped else { return }
        if budget.rate < next.rate || budget.frameBytes < next.frameBytes || budget.udp != next.udp || budget.radio != next.radio {
            edgeLimit = 1920
            sizeRetries = 0
            sendDeadline = 0
        }
        if next.paced && !budget.paced { sizeRetries = 0 }
        // A successful 32 kbps probe continues the same dependency chain.
        // Rebuild when exiting a constrained IP tier so the encoder releases
        // its low-rate QP floor even when the picture size stays unchanged.
        let leaveLowIP = !budget.radio && budget.paced && !next.paced
        if budget.paused != next.paused || leaveLowIP || budget.radio != next.radio ||
           next.frameBytes < budget.frameBytes { reset() }
        budget = next
        if next.key { forceKey = true }
    }

    func take() -> VideoPacket? {
        lock.lock()
        defer { lock.unlock() }
        guard !packets.isEmpty else { return nil }
        let packet = packets.removeFirst()
        if budget.paced {
            // VideoToolbox's average rate allows large bursts, particularly
            // after keyframes. Pace capture before encoding the next frame
            // so a slow writer cannot break a chain by dropping a delta.
            let seconds = Double(packet.bytes.count * 8) / Double(min(packetKbps,budget.rate) * 1000)
            sendDeadline = ProcessInfo.processInfo.systemUptime + seconds
        }
        return packet
    }

    func observe(_ boxes: [CGRect]) {
        lastMetadata = ProcessInfo.processInfo.systemUptime
        framing.observe(boxes,now:lastMetadata)
    }

    // Some external cameras expose no face metadata. Allow one local
    // rectangle request at a time, off both capture and audio queues.
    private func detectFaces(_ image: CVPixelBuffer, now: TimeInterval) {
        guard !detecting, now - lastMetadata > 0.6, now - lastDetection >= 0.25 else { return }
        lastDetection = now
        detecting = true
        DispatchQueue.global(qos:.utility).async { [weak self] in
            guard let self, !self.cancelled else { return }
            let request = VNDetectFaceRectanglesRequest()
            let handler = VNImageRequestHandler(cvPixelBuffer:image,orientation:.up)
            try? handler.perform([request])
            let boxes = (request.results ?? []).map { result -> CGRect in
                let box = result.boundingBox
                return CGRect(x:box.minX,y:1 - box.maxY,width:box.width,height:box.height)
            }
            self.queue.async {
                self.detecting = false
                let received = ProcessInfo.processInfo.systemUptime
                guard !self.cancelled, self.lastMetadata < now, received - now < 0.5 else { return }
                self.framing.observe(boxes,now:received)
            }
        }
    }

    func encode(_ image: CVPixelBuffer, rotation: Int = 0, screen: Bool, textPriority: Bool = true) {
        lock.lock()
        let revision = generation
        let codec = format
        let now = ProcessInfo.processInfo.systemUptime
        let skip = stopped || packets.count >= (budget.paced ? 1 : 2) || budget.paused
        let paced = budget.paced && now < sendDeadline
        let target = budget
        // After some seconds without a picture that was too large, go back step by step.
        if !target.paced && (sizeRetries > 0 || edgeLimit < 1920) && now - lastOversize > 4 {
            if sizeRetries > 0 { sizeRetries -= 1 } else { edgeLimit = min(1920,edgeLimit * 4 / 3) }
            lastOversize = now
        }
        let limit = edgeLimit
        let retries = sizeRetries
        let request = forceKey
        lock.unlock()
        guard !skip, let codec else { return }
        if target.paced && !screen { detectFaces(image,now:now) }
        guard !paced else { return }
        if encodingGeneration != revision {
            encoder?.stop()
            encoder = VideoEncoder(codec:codec)
            encodingGeneration = revision
        }
        guard let encoder else { return }
        sensor = CGSize(width:CVPixelBufferGetWidth(image),height:CVPixelBufferGetHeight(image))
        let crop = framing.tick(ProcessInfo.processInfo.systemUptime)
        let burst = VideoBurstLimit.forSource(rate:target.rate,screen:screen,radio:target.radio)
        let bytes = min(target.frameBytes,burst?.bytes ?? target.frameBytes)
        let oversized: (Int) -> Void = { [weak self] edge in
            guard let self else { return }
            self.lock.lock()
            defer { self.lock.unlock() }
            guard !self.stopped && self.generation == revision else { return }
            // First try stronger compression at the same resolution. Step
            // down if necessary, rebuilding the references with a fresh IDR.
            let compressed = target.paced ? retries > (burst == nil ? 0 : 1) : retries >= Self.compressions
            if compressed { self.edgeLimit = max(128,edge * 3 / 4) }
            self.sizeRetries = min(target.paced ? 8 : Self.compressions,self.sizeRetries + 1)
            self.lastOversize = ProcessInfo.processInfo.systemUptime
            self.reset()
            if target.paced && self.sizeRetries == 8 { self.sendDeadline = ProcessInfo.processInfo.systemUptime + 0.5 }
        }
        let started = encoder.encode(image, rotation:rotation, kbps:target.rate, requestKey:request,
                                     datagram:target.udp, radio:target.radio, screen:screen, textPriority:textPriority, crop:crop, faces:framing.faces,
                                     edgeLimit:limit, byteLimit:bytes, retries:retries, oversize:oversized) { [weak self] value in
            guard let self else { return }
            self.lock.lock()
            defer { self.lock.unlock() }
            guard !self.stopped && self.generation == revision else { return }
            if let value, self.packets.count < (target.paced ? 1 : 4) {
                self.packets.append(value)
                self.packetKbps = burst?.payloadKbps ?? target.rate
                self.failures = 0
                if value.key { self.forceKey = false }
            } else {
                self.forceKey = true
                if value == nil {
                    self.failures += 1
                    if self.failures >= 4 { self.reject(codec,revision) }
                }
            }
        }
        if !started { reject(codec,revision) }
    }

    private func reject(_ codec: VideoFormat, _ revision: UUID) {
        DispatchQueue.main.async { [weak self] in
            guard let self, self.lock.withLock({ !self.stopped && self.generation == revision }) else { return }
            self.failure?(codec)
        }
    }

    func stop() {
        lock.lock()
        defer { lock.unlock() }
        stopped = true
        reset()
    }
}
