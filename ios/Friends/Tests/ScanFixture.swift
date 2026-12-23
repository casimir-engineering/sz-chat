#if targetEnvironment(simulator)
import UIKit
import CoreImage.CIFilterBuiltins
import ImageIO
import UniformTypeIdentifiers

@MainActor enum ScanFixture {
    static let values = ["  North gate\r\nSeat 12  ", "https://example.invalid/test?q=47+9&v=2"]
    static let board = UIPasteboard.withUniqueName()
    static let file: String = {
        let size = CGSize(width:1540,height:960)
        let format = UIGraphicsImageRendererFormat()
        format.opaque = true
        format.scale = 1
        let empty = ProcessInfo.processInfo.arguments.contains("-no-match")
        let bitmap = UIGraphicsImageRenderer(size:size,format:format).image { context in
            UIColor.white.setFill()
            context.fill(CGRect(origin:.zero,size:size))
            guard !empty else { return }
            let name = "GARDEN TICKETS"
            let style: [NSAttributedString.Key:Any] = [.font:UIFont.boldSystemFont(ofSize:110),.foregroundColor:UIColor.black]
            let width = NSString(string:name).size(withAttributes:style).width
            NSString(string:name).draw(at:CGPoint(x:(size.width-width)*0.5,y:86),withAttributes:style)
            for (index,value) in values.enumerated() {
                let filter = CIFilter.qrCodeGenerator()
                filter.message = Data(value.utf8)
                let image = filter.outputImage!.transformed(by:CGAffineTransform(scaleX:16,y:16))
                let code = CIContext(options:[.useSoftwareRenderer:true]).createCGImage(image,from:image.extent)!
                let side = CGFloat(code.width)
                let x = (index == 0 ? 410 : 1130) - side / 2
                UIImage(cgImage:code).draw(at:CGPoint(x:x,y:560-side/2))
            }
        }
        let sideways = UIGraphicsImageRenderer(size:CGSize(width:size.height,height:size.width),format:format).image { context in
            context.cgContext.translateBy(x:0,y:size.width)
            context.cgContext.rotate(by:-.pi/2)
            bitmap.draw(at:.zero)
        }
        let dest = PrivateMedia.root.appendingPathComponent("received")
        try! FileManager.default.createDirectory(at:dest,withIntermediateDirectories:true)
        let photo = dest.appendingPathComponent("sample.jpg")
        let output = CGImageDestinationCreateWithURL(photo as CFURL,UTType.jpeg.identifier as CFString,1,nil)!
        let metadata: [CFString:Any] = [
            kCGImagePropertyOrientation:6,kCGImageDestinationLossyCompressionQuality:1.0,
            kCGImagePropertyTIFFDictionary:[kCGImagePropertyTIFFOrientation:6]
        ]
        CGImageDestinationAddImage(output,sideways.cgImage!,metadata as CFDictionary)
        precondition(CGImageDestinationFinalize(output))
        let source = CGImageSourceCreateWithURL(photo as CFURL,nil)!
        let info = CGImageSourceCopyPropertiesAtIndex(source,0,nil)! as NSDictionary
        precondition(info[kCGImagePropertyOrientation] as? Int == 6)
        return photo.path
    }()

    static let pending = try! PendingMedia(importing:URL(fileURLWithPath:file))
    static var copies = [Data]()
    static func setItems(_ items: [[String:Any]], options: [UIPasteboard.OptionsKey:Any]) {
        precondition(options[.localOnly] as? Bool == true)
        precondition((50...61).contains((options[.expirationDate] as! Date).timeIntervalSinceNow))
        board.setItems(items,options:options)
        let type = UTType.utf8PlainText.identifier
        let bytes = board.data(forPasteboardType:type)!
        precondition(bytes == items.first?[type] as? Data)
        copies.append(bytes)
        switch copies.count {
        case 1: precondition(values.contains { Data($0.utf8) == bytes })
        case 2: precondition(Set(copies) == Set(values.map { Data($0.utf8) }))
        case 3: precondition(Data("GARDEN TICKETS".utf8) == bytes)
        case 4: precondition(Data("GARDEN".utf8) == bytes)
        default: preconditionFailure("Unexpected copy")
        }
    }
}
#endif
