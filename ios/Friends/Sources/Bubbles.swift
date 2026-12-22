// Small UIKit adapter for TelegramPresentationData's ChatMessageBubbleImages.swift.
import UIKit

public struct PresentationThemeBubbleShadow {
    let verticalOffset: CGFloat
    let radius: CGFloat
    let color: UIColor
}

public enum TelegramWallpaper {
    case color(UInt32)
    case none
}

var UIScreenPixel: CGFloat { 1 / UIScreen.main.scale }

extension UIColor {
    convenience init(rgb: UInt32) {
        self.init(red: CGFloat((rgb >> 16) & 255) / 255, green: CGFloat((rgb >> 8) & 255) / 255,
                  blue: CGFloat(rgb & 255) / 255, alpha: 1)
    }
}

func generateImage(_ size: CGSize, contextGenerator: (CGSize, CGContext) -> Void) -> UIImage? {
    UIGraphicsImageRenderer(size: size).image { contextGenerator(size, $0.cgContext) }
}

final class DrawingContext {
    let size: CGSize
    private var image: UIImage?

    init?(size: CGSize) { self.size = size }

    func withFlippedContext(_ draw: (CGContext) -> Void) {
        image = UIGraphicsImageRenderer(size: size).image { draw($0.cgContext) }
    }

    func generateImage() -> UIImage? { image }
}
