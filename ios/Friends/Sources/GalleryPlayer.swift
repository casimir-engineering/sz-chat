import Foundation
import CoreGraphics
import Combine

/// One independent reference chain and at most one decode in flight per visible publisher.
/// Only the affected tile is redrawn when a picture arrives.
final class GalleryTile: ObservableObject, Identifiable {
    let source: VideoSource
    var id: String { source.id }
    @Published private(set) var image: CGImage?
    private let queue = DispatchQueue(label:"app.shenzhen.messenger.gallery.decode",qos:.userInitiated)
    private var codec: VideoFormat?
    private var decoder: VideoDecoder?
    private var chain = PictureChain()
    private var lastPicture: TimeInterval?
    private var failures = 0
    var needsKey: Bool { chain.needsKey }

    init(_ source: VideoSource) { self.source = source }

    func invalidate() {
        decoder = nil
        codec = nil
        chain = PictureChain()
        lastPicture = nil
        failures = 0
        if image != nil { image = nil }
    }

    func expire(_ now: TimeInterval) {
        if let lastPicture, now - lastPicture > 3 { invalidate() }
    }

    func receive(_ packet: VideoPacket, now: TimeInterval, failed: @escaping (VideoFormat) -> Void) {
        if codec != packet.codec {
            invalidate()
            codec = packet.codec
        }
        chain.add(packet)
        if decoder == nil { decoder = VideoDecoder() }
        if let decoder { showNext(decoder,failed:failed) }
    }

    private func showNext(_ decoder: VideoDecoder, failed: @escaping (VideoFormat) -> Void) {
        guard let packet = chain.next() else { return }
        let now = ProcessInfo.processInfo.systemUptime
        queue.async { [weak self] in
            let picture = autoreleasepool { decoder.decode(packet) }
            DispatchQueue.main.async {
                guard let self, self.decoder === decoder else { return }
                self.chain.finished(picture != nil)
                guard ProcessInfo.processInfo.systemUptime - now <= 3 else { self.invalidate(); return }
                if let picture {
                    self.image = picture
                    self.lastPicture = now
                    self.failures = 0
                } else {
                    if packet.key {
                        self.failures += 1
                        if self.failures >= 2 { failed(packet.codec) }
                    }
                }
                if self.decoder === decoder { self.showNext(decoder,failed:failed) }
            }
        }
    }
}

final class GalleryPlayer: ObservableObject {
    @Published private(set) var tiles: [GalleryTile] = []
    private var primary: VideoSource?

    var needsKey: Bool { tiles.contains { $0.needsKey } }

    func display(_ sources: [VideoSource]) {
        if sources.isEmpty { primary = nil }
        guard tiles.map(\.source) != sources else { return }
        for tile in tiles where !sources.contains(tile.source) { tile.invalidate() }
        tiles = sources.prefix(4).map { source in
            tiles.first { $0.source == source } ?? GalleryTile(source)
        }
    }

    func receive(_ response: JSON, gallery: VideoGallery, formats: [VideoFormat],
                 failed: @escaping (VideoFormat) -> Void) {
        let now = ProcessInfo.processInfo.systemUptime
        display(gallery.visible)
        // Transitions between the primary stream and a tiled stream may use different
        // encodings of the same publisher. Start each new reference chain from a key.
        if primary != gallery.primary {
            for tile in tiles where tile.source == primary || tile.source == gallery.primary {
                tile.invalidate()
            }
            primary = gallery.primary
        }
        let frames = gallery.frames(response)
        for tile in tiles {
            if primary == nil || (response.rows("video_tiles").prefix(3).contains { $0.text("video_source") == tile.id }
                && !frames.contains { $0.0 == tile.source }) {
                tile.invalidate()
            } else { tile.expire(now) }
        }
        for (source, frame) in frames {
            guard let tile = tiles.first(where:{ $0.source == source }),
                  let packet = VideoPacket(frame:frame), formats.contains(packet.codec) else { continue }
            tile.receive(packet,now:now,failed:failed)
        }
    }
}
