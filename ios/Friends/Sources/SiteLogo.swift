import UIKit

/// The logo of a website, or a picture found for some words, ready to be a round picture. What comes back from the web is only
/// read for addresses here.
enum SiteLogo {
    struct Found { let photo: ProfilePhoto, site: String }
    private struct Candidate { let address: String, rank: Int }

    static func find(_ site: String) async throws -> Found {
        guard let address = WebFetch.address(site) else { throw WebFetch.Failure("This isn’t the address of a public website.") }
        let host = WebFetch.host(address)
        var all = [Candidate]()
        do {
            let page = try await WebFetch.open(address)
            all = page.pictures.compactMap(rated)
            if let html = try? await WebFetch.source(page.url) { all += await listed(page.url,html) }
        } catch let failure as WebFetch.Failure {
            // Some let nobody but browsers read their pages, and still give away their icon.
            guard let name = URL(string:address)?.host(), let data = try? await WebFetch.image("https://\(name)/apple-touch-icon.png"),
                  let photo = whole(data) else { throw failure }
            return Found(photo:photo,site:host)
        }
        if ["x.com","twitter.com"].contains(where:{ host == $0 || host.hasSuffix("." + $0) }), !all.contains(where:{ $0.address.contains("/profile_images/") }) {
            throw WebFetch.Failure("X shows profile pictures only to people who are signed in there. Use the website instead.")
        }
        var seen = Set<String>()
        let best = all.sorted { $0.rank < $1.rank }.filter { seen.insert($0.address).inserted }.prefix(8)
        let loaded = await withTaskGroup(of:(Int,Data)?.self) { group in
            for one in best { group.addTask { (try? await WebFetch.image(one.address)).map { (one.rank,$0) } } }
            var result = [(rank: Int, data: Data)]()
            for await one in group { if let one { result.append((one.0,one.1)) } }
            return result
        }
        try Task.checkCancellation()
        // Too small to be sharp comes last, whatever it is.
        let ranked = loaded.compactMap { one -> (Int,Data)? in
            let side = side(one.data)
            return side < 32 ? nil : (one.rank + (side < 120 ? 100 : 0),one.data)
        }.sorted { $0.0 < $1.0 }
        for (_,data) in ranked { if let photo = whole(data) { return Found(photo:photo,site:host) } }
        throw WebFetch.Failure("\(host) has no logo that can be used.")
    }

    private static func rated(_ picture: WebFetch.Picture) -> Candidate? {
        let side = max(picture.width,picture.height)
        switch picture.kind {
        case "icon": return Candidate(address:picture.url,rank:side >= 180 || picture.url.contains("apple") ? 20 - min(side,512) / 64 : 40)
        case "logo": return Candidate(address:picture.url,rank:30)
        case "preview": return Candidate(address:picture.url,rank:picture.url.range(of:"logo",options:.caseInsensitive) != nil ? 32 : picture.url.contains("/profile_images/") ? 1 : 60)
        default: return nil
        }
    }

    /// The icons in the page's manifest, usually the largest there are.
    private static func listed(_ base: String, _ html: String) async -> [Candidate] {
        guard let tag = html.firstMatch(of:#/<link\b[^>]{0,600}\brel=["']?manifest\b[^>]{0,600}>/#.ignoresCase())?.output,
              let link = tag.firstMatch(of:#/\bhref=["']?([^"'\s>]+)/#.ignoresCase())?.output.1, let target = WebFetch.resolve(base,WebReader.plain(String(link))),
              let text = try? await WebFetch.source(target), let list = (try? JSONSerialization.jsonObject(with:Data(text.utf8))) as? JSON else { return [] }
        return list.rows("icons").filter { !$0.text("purpose").contains("monochrome") && !WebReader.drawing($0.text("src")) }.prefix(20).compactMap { icon in
            let side = WebReader.side(icon.text("sizes"))
            return WebFetch.resolve(target,icon.text("src")).map { Candidate(address:$0,rank:side >= 180 ? 20 - min(side,512) / 64 : 41) }
        }
    }

    /// The first good one of an ordinary picture search.
    static func searched(_ words: String) async throws -> Found {
        // The search site gets a few words only.
        let short = String(words.split(whereSeparator:\.isWhitespace).prefix(8).joined(separator:" ").prefix(60))
        guard let html = try? await WebFetch.source("https://www.bing.com/images/async?q=\(WebFetch.coded(short))&first=0&count=24&mmasync=1&adlt=strict",within:"bing.com") else {
            try Task.checkCancellation()
            throw WebFetch.Failure("The picture search can’t be reached.")
        }
        let rows = html.matches(of:#/ m="(\{[^"]*\})"/#).compactMap { hit in (try? JSONSerialization.jsonObject(with:Data(WebReader.plain(String(hit.output.1)).utf8))) as? JSON }
        if rows.isEmpty && WebFetch.asksWho(html) { throw WebFetch.Failure("The picture search can’t be reached.") }
        for row in rows.prefix(8) {
            try Task.checkCancellation()
            for address in [row.text("murl"),row.text("turl")] where !address.isEmpty {
                guard let data = try? await WebFetch.image(address), side(data) >= 48, let photo = whole(data) else { continue }
                return Found(photo:photo,site:WebFetch.host(WebFetch.address(row.text("purl")) ?? address))
            }
        }
        throw WebFetch.Failure("No picture was found for this. Try other words, or give the website.")
    }

    private static func side(_ data: Data) -> Int {
        guard let source = CGImageSourceCreateWithData(data as CFData,nil) else { return 0 }
        return (0..<CGImageSourceGetCount(source)).compactMap { place in
            let facts = CGImageSourceCopyPropertiesAtIndex(source,place,nil) as? [CFString:Any]
            return max(facts?[kCGImagePropertyPixelWidth] as? Int ?? 0,facts?[kCGImagePropertyPixelHeight] as? Int ?? 0)
        }.max() ?? 0
    }

    /// A logo is shown whole in the circle, on a ground that it stands out from. A photo is cut to a square as elsewhere.
    static func whole(_ data: Data) -> ProfilePhoto? {
        guard let source = CGImageSourceCreateWithData(data as CFData,nil) else { return nil }
        // An icon file holds several sizes.
        let sizes = (0..<CGImageSourceGetCount(source)).map { ((CGImageSourceCopyPropertiesAtIndex(source,$0,nil) as? [CFString:Any])?[kCGImagePropertyPixelWidth] as? Int ?? 0,$0) }
        guard let place = sizes.max(by:{ $0.0 < $1.0 })?.1,
              let image = CGImageSourceCreateThumbnailAtIndex(source,place,[kCGImageSourceCreateThumbnailFromImageAlways:true,kCGImageSourceCreateThumbnailWithTransform:true,
                                                                            kCGImageSourceThumbnailMaxPixelSize:1024] as CFDictionary) else { return nil }
        var points = [UInt8](repeating:0,count:32 * 32 * 4)
        points.withUnsafeMutableBytes { bytes in
            CGContext(data:bytes.baseAddress,width:32,height:32,bitsPerComponent:8,bytesPerRow:128,space:CGColorSpace(name:CGColorSpace.sRGB)!,
                      bitmapInfo:CGImageAlphaInfo.premultipliedLast.rawValue)?.draw(image,in:CGRect(x:0,y:0,width:32,height:32))
        }
        func point(_ at: Int) -> [Int] { (0..<4).map { Int(points[at * 4 + $0]) } }
        let solid = (0..<1024).map(point).filter { $0[3] > 128 }, clear = solid.count < 1000
        let corners = [0,31,992,1023].map(point), even = corners.allSatisfy { c in (0..<3).allSatisfy { abs(c[$0] - corners[0][$0]) < 12 } }
        let width = CGFloat(image.width), height = CGFloat(image.height), wide = max(width,height) > 1.2 * min(width,height)
        guard clear || wide && even else { return ProfilePhoto.prepare(data) ?? UIImage(cgImage:image).pngData().flatMap(ProfilePhoto.prepare) }
        // Not premultiplied any more: how bright the logo itself is.
        let light = !solid.isEmpty && solid.map { c in (0.2126 * Double(c[0]) + 0.7152 * Double(c[1]) + 0.0722 * Double(c[2])) / Double(c[3]) }.reduce(0,+) / Double(solid.count) > 0.85
        let room = wide ? hypot(width,height) * 1.04 : max(width,height) * 1.2, scale = 512 / room
        let format = UIGraphicsImageRendererFormat()
        format.scale = 1
        format.opaque = true
        format.preferredRange = .standard
        let ground = !clear ? UIColor(red:CGFloat(corners[0][0]) / 255,green:CGFloat(corners[0][1]) / 255,blue:CGFloat(corners[0][2]) / 255,alpha:1)
            : light ? UIColor(rgb:0x26313C) : .white
        return UIGraphicsImageRenderer(size:CGSize(width:512,height:512),format:format).image { context in
            ground.setFill()
            context.fill(CGRect(x:0,y:0,width:512,height:512))
            UIImage(cgImage:image).draw(in:CGRect(x:256 - width * scale / 2,y:256 - height * scale / 2,width:width * scale,height:height * scale))
        }.pngData().flatMap(ProfilePhoto.prepare)
    }
}
