// The physical-device test owns these codecs. The source is generated pixels,
// and received frames are decoded in memory. No microphone, camera or display.
import CoreVideo
import Foundation

typealias JSON = [String: Any]
extension Dictionary where Key == String, Value == Any {
    func text(_ key: String) -> String { self[key] as? String ?? "" }
}

private let decoder = VideoDecoder()
private let encoder = VideoEncoder(codec: .hevc)
private let lock = NSLock()
private var latest: VideoPacket?
private var x = 0

@_cdecl("szqa_decode")
func decodeFrame(_ bytes: UnsafePointer<UInt8>, _ count: Int) -> Bool {
    let data = Data(bytes: bytes, count: count)
    guard let fields = try? JSONSerialization.jsonObject(with:data) as? JSON,
          let packet = VideoPacket(frame:fields), packet.codec == .hevc,
          let image = decoder.decode(packet) else { return false }
    return image.width == 640 && image.height == 360
}

@_cdecl("szqa_encode")
func encodeFrame(_ dest: UnsafeMutablePointer<UInt8>, _ limit: Int, _ screen: Bool) -> Int {
    var output: CVPixelBuffer?
    guard CVPixelBufferCreate(nil, 320, 240, kCVPixelFormatType_32BGRA,
          [kCVPixelBufferIOSurfacePropertiesKey:[:] as [String:Any]] as CFDictionary, &output) == 0,
          let buffer = output else { return -1 }
    CVPixelBufferLockBaseAddress(buffer, [])
    let pixels = CVPixelBufferGetBaseAddress(buffer)!.assumingMemoryBound(to:UInt32.self)
    let stride = CVPixelBufferGetBytesPerRow(buffer)/4
    x = (x+5) % 260
    for row in 0..<240 {
        for col in 0..<320 {
            pixels[row*stride+col] = (row>40 && row<180 && col>x && col<x+55) ? 0xffeeeeee : 0xff28628a
        }
    }
    CVPixelBufferUnlockBaseAddress(buffer, [])
    guard encoder.encode(buffer,rotation:0,kbps:480,requestKey:true,screen:screen,output:{ packet in
        lock.lock()
        if let packet { latest = packet }
        lock.unlock()
    }) else { return -1 }
    lock.lock()
    defer { lock.unlock() }
    guard let packet = latest else { return 0 }
    latest = nil
    var frame = JSON()
    packet.attach(to:&frame,kind:screen ? .screen : .camera)
    guard let data = try? JSONSerialization.data(withJSONObject:frame), data.count <= limit else { return -1 }
    data.copyBytes(to:dest,count:data.count)
    return data.count
}
