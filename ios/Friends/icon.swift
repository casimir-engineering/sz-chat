// Draw the same white speech bubble as the Android launcher, on an opaque iOS tile.
import CoreGraphics
import Foundation
import ImageIO

let output = URL(fileURLWithPath: "Generated/Assets.xcassets/AppIcon.appiconset", isDirectory: true)
try FileManager.default.createDirectory(at: output, withIntermediateDirectories: true)
let size = 1024
let c = CGContext(data: nil, width: size, height: size, bitsPerComponent: 8, bytesPerRow: 4 * size,
                  space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)!
c.translateBy(x: 0, y: CGFloat(size))
c.scaleBy(x: 1024/48.0, y: -1024/48.0)
let blue = CGColor(red: 36/255, green: 141/255, blue: 220/255, alpha: 1)
c.setFillColor(blue)
c.fill(CGRect(x: 0, y: 0, width: 48, height: 48))
c.setFillColor(CGColor(gray: 1, alpha: 1))
c.addPath(CGPath(roundedRect: CGRect(x: 10, y: 12, width: 28, height: 21), cornerWidth: 4, cornerHeight: 4, transform: nil))
c.fillPath()
c.move(to: CGPoint(x: 13, y: 31))
c.addLine(to: CGPoint(x: 13, y: 39))
c.addLine(to: CGPoint(x: 23, y: 31))
c.fillPath()
c.setFillColor(blue)
c.fill(CGRect(x: 16, y: 19, width: 16, height: 2))
c.fill(CGRect(x: 16, y: 24, width: 10, height: 2))
let image = CGImageDestinationCreateWithURL(output.appendingPathComponent("Icon.png") as CFURL, "public.png" as CFString, 1, nil)!
CGImageDestinationAddImage(image, c.makeImage()!, nil)
precondition(CGImageDestinationFinalize(image))
try Data(#"{"images":[{"filename":"Icon.png","idiom":"universal","platform":"ios","size":"1024x1024"}],"info":{"version":1,"author":"xcode"}}"#.utf8)
    .write(to: output.appendingPathComponent("Contents.json"))
