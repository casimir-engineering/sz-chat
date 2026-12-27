import AVFoundation
import Foundation
import ImageIO

/// Takes the place where a photo or video was taken out of a copy of it. The picture itself stays untouched.
enum MediaPlace {
    /// False if the file still names a place, or can’t be read.
    static func remove(from file: URL) -> Bool {
        let ext = file.pathExtension.lowercased()
        if PrivateMedia.videos.contains(ext) { return (try? video(file)) != nil && !placed(file) }
        // Has no such notes.
        if ext == "gif" { return true }
        guard named(file) || worded(file) else { return true }
        if ["heic","heif"].contains(ext) { try? blank(file) } else { photo(file) }
        return !named(file)
    }

    private static func named(_ file: URL) -> Bool {
        guard let source = CGImageSourceCreateWithURL(file as CFURL,nil) else { return false }
        return (0..<CGImageSourceGetCount(source)).contains { index in
            let notes = CGImageSourceCopyPropertiesAtIndex(source,index,nil) as? [CFString:Any]
            if (notes?[kCGImagePropertyGPSDictionary] as? [CFString:Any])?.isEmpty == false { return true }
            guard let more = CGImageSourceCopyMetadataAtIndex(source,index,nil) else { return false }
            return CGImageMetadataCopyTagWithPath(more,nil,"exif:GPSLatitude" as CFString) != nil
        }
    }

    /// A town or a street in words, which some programs add. Only asked where all notes can go.
    private static func worded(_ file: URL) -> Bool {
        guard let source = CGImageSourceCreateWithURL(file as CFURL,nil), CGImageSourceGetType(source) as String? == "public.jpeg",
              let notes = CGImageSourceCopyMetadataAtIndex(source,0,nil) else { return false }
        var found = false
        CGImageMetadataEnumerateTagsUsingBlock(notes,nil,nil) { path,_ in
            found = ["GPS","Location","City","State","Country"].contains { (path as String).contains($0) }
            return !found
        }
        return found
    }

    /// All notes go, for a place can stand in many of them. Only the one that says which side is up stays.
    private static func photo(_ file: URL) {
        guard let source = CGImageSourceCreateWithURL(file as CFURL,nil), let type = CGImageSourceGetType(source) else { return }
        func change(_ how: [CFString:Any]) {
            let copy = file.deletingLastPathComponent().appendingPathComponent(UUID().uuidString)
            defer { try? FileManager.default.removeItem(at:copy) }
            guard let target = CGImageDestinationCreateWithURL(copy as CFURL,type,1,nil),
                  CGImageDestinationCopyImageSource(target,source,how as CFDictionary,nil) else { return }
            _ = try? FileManager.default.replaceItemAt(file,withItemAt:copy)
        }
        let kept = CGImageMetadataCreateMutable(), up = "tiff:Orientation" as CFString
        if let notes = CGImageSourceCopyMetadataAtIndex(source,0,nil), let tag = CGImageMetadataCopyTagWithPath(notes,nil,up) {
            CGImageMetadataSetTagWithPath(kept,nil,up,tag)
        }
        change([kCGImageDestinationMetadata:kept])
        // Some kinds of picture keep the place that way.
        if named(file) { change([kCGImageMetadataShouldExcludeGPS:true]) }
    }

    /// iOS writes a photo of this kind only by making its picture anew. Its notes are a small part of the file, so the
    /// place is blanked where it stands.
    private static func blank(_ file: URL) throws {
        let all = try Data(contentsOf:file,options:.mappedIfSafe)
        var gone = [Range<Int>]()
        var from = 0
        while let mark = all.range(of:Data("Exif\0\0".utf8),in:from..<all.count) {
            from = mark.upperBound
            let base = mark.upperBound
            guard base + 8 <= all.count else { break }
            let little = all[base] == 0x49
            guard little || all[base] == 0x4d, all[base] == all[base + 1] else { continue }
            func number(_ at: Int, _ length: Int) -> Int? {
                guard at >= 0, at + length <= all.count else { return nil }
                let bytes = all[at..<at + length]
                return (little ? Array(bytes.reversed()) : Array(bytes)).reduce(0) { $0 << 8 | Int($1) }
            }
            guard let first = number(base + 4,4), let count = number(base + first,2) else { continue }
            for index in 0..<count {
                let entry = base + first + 2 + index * 12
                guard number(entry,2) == 0x8825, let place = number(entry + 8,4), let notes = number(base + place,2),
                      base + place + 2 + notes * 12 <= all.count else { continue }
                let sizes = [0,1,1,2,4,8,1,1,2,4,8,4,8]
                for note in 0..<notes {
                    let at = base + place + 2 + note * 12
                    guard let kind = number(at + 2,2), let many = number(at + 4,4), let value = number(at + 8,4), sizes.indices.contains(kind) else { continue }
                    let long = sizes[kind] * many
                    if long > 4, base + value + long <= all.count { gone.append(base + value..<base + value + long) }
                }
                gone.append(base + place..<base + place + 2 + notes * 12)
            }
        }
        let change = try FileHandle(forUpdating:file)
        defer { try? change.close() }
        for part in gone {
            try change.seek(toOffset:UInt64(part.lowerBound))
            try change.write(contentsOf:Data(count:part.count))
        }
    }

    /// The video wasn’t looked through, so nobody knows whether it names a place.
    private struct Unread: Error {}

    /// Whether the system still finds a place in a video. A blanked one has no digits.
    private static func placed(_ file: URL) -> Bool {
        let all = AVURLAsset(url:file,options:[AVURLAssetReferenceRestrictionsKey:AVAssetReferenceRestrictions.forbidAll.rawValue]).metadata
        let names: [AVMetadataIdentifier] = [.commonIdentifierLocation,.quickTimeMetadataLocationISO6709,.quickTimeUserDataLocationISO6709,.identifier3GPUserDataLocation]
        return names.contains { name in
            AVMetadataItem.metadataItems(from:all,filteredByIdentifier:name).contains { item in
                item.stringValue?.contains(where:\.isNumber) ?? (item.value != nil)
            }
        }
    }

    private static let spot = try! NSRegularExpression(pattern:#"[+-]\d{1,2}\.\d+[+-]\d{1,3}\.\d+(?:[+-][\d.]+)?"#)

    /// Cameras write the place as text, or as a “loci” part, into the “moov” part at the start or the end of the file.
    /// It is blanked where it stands, so that a long video needn’t be written again.
    private static func video(_ file: URL) throws {
        let all = try FileHandle(forUpdating:file)
        defer { try? all.close() }
        let end = try all.seekToEnd()
        func number(_ bytes: Data) -> UInt64 { bytes.reduce(0) { $0 << 8 | UInt64($1) } }
        var at: UInt64 = 0
        var seen = false
        while at + 8 <= end {
            try all.seek(toOffset:at)
            guard let start = try all.read(upToCount:16), start.count >= 8 else { throw Unread() }
            let short = number(start.prefix(4))
            let head: UInt64 = short == 1 ? 16 : 8
            let size = short == 0 ? end - at : short == 1 ? number(start.dropFirst(8)) : short
            guard size >= head, size <= end - at else { throw Unread() }
            if start.dropFirst(4).prefix(4) == Data("moov".utf8) {
                guard size <= 64 * 1024 * 1024 else { throw Unread() }
                seen = true
                try all.seek(toOffset:at + head)
                guard var part = try all.read(upToCount:Int(size - head)), let text = String(data:part,encoding:.isoLatin1) else { throw Unread() }
                let before = part
                // In this encoding a letter is a byte.
                for found in spot.matches(in:text,range:NSRange(location:0,length:part.count)) {
                    part.resetBytes(in:found.range.location..<found.range.location + found.range.length)
                }
                var from = 4
                while from < part.count, let found = part.range(of:Data("loci".utf8),in:from..<part.count) {
                    let begin = found.lowerBound - 4
                    let long = Int(number(part[begin..<found.lowerBound]))
                    if (24...1024).contains(long), begin + long <= part.count {
                        part.replaceSubrange(found,with:Data("free".utf8))
                        part.resetBytes(in:found.upperBound..<begin + long)
                    }
                    from = found.upperBound
                }
                if part != before {
                    try all.seek(toOffset:at + head)
                    try all.write(contentsOf:part)
                }
            }
            at += size
        }
        guard seen else { throw Unread() }
    }
}
