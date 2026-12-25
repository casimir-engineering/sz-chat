import SwiftUI

/// Where the mark stands on a round picture, as shares of the picture’s width. SwiftUI mirrors it where one reads from the right.
private enum FolderMarkPlace {
    static func disc(_ width: CGFloat) -> CGRect {
        let size = width * 20 / 52, center = width * 43 / 52
        return CGRect(x:center - size / 2,y:center - size / 2,width:size,height:size)
    }
}

/// A round picture with room for the mark: the row shows through the gap around it.
private struct MarkedCircle: Shape {
    func path(in rect: CGRect) -> Path {
        Path(ellipseIn:rect).subtracting(Path(ellipseIn:FolderMarkPlace.disc(rect.width).insetBy(dx:-2,dy:-2).offsetBy(dx:rect.minX,dy:rect.minY)))
    }
}

private struct FolderShape: Shape {
    func path(in rect: CGRect) -> Path {
        var path = Path()
        path.move(to:CGPoint(x:1.9,y:0))
        path.addLine(to:CGPoint(x:5.5,y:0))
        path.addCurve(to:CGPoint(x:6.9,y:0.6),control1:CGPoint(x:6,y:0),control2:CGPoint(x:6.5,y:0.2))
        path.addLine(to:CGPoint(x:8.1,y:1.8))
        path.addArc(tangent1End:CGPoint(x:16,y:1.8),tangent2End:CGPoint(x:16,y:13),radius:1.9)
        path.addArc(tangent1End:CGPoint(x:16,y:13),tangent2End:CGPoint(x:0,y:13),radius:1.9)
        path.addArc(tangent1End:CGPoint(x:0,y:13),tangent2End:CGPoint(x:0,y:0),radius:1.9)
        path.addArc(tangent1End:CGPoint(x:0,y:0),tangent2End:CGPoint(x:5.5,y:0),radius:1.9)
        path.closeSubpath()
        return path.applying(CGAffineTransform(a:rect.width / 16,b:0,c:0,d:rect.height / 13,tx:rect.minX,ty:rect.minY))
    }
}

/// Cuts a folder’s own picture round and puts a small folder at its corner, as it looks like a chat otherwise.
struct FolderMark: ViewModifier {
    let size: CGFloat
    @Environment(\.colorScheme) private var scheme

    func body(content: Content) -> some View {
        let disc = FolderMarkPlace.disc(size), width = size * 11 / 52
        content.clipShape(MarkedCircle())
            .overlay {
                ZStack {
                    Circle().fill(scheme == .dark ? Color(red:0x55 / 255.0,green:0x58 / 255.0,blue:0x5D / 255.0)
                                                  : Color(red:0x7F / 255.0,green:0x87 / 255.0,blue:0x8E / 255.0))
                    FolderShape().fill(.white).frame(width:width,height:width * 13 / 16)
                }
                .frame(width:disc.width,height:disc.height)
                .offset(x:disc.midX - size / 2,y:disc.midY - size / 2)
                .allowsHitTesting(false)
            }
    }
}
