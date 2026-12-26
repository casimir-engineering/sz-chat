import CoreImage.CIFilterBuiltins
import SwiftUI

/// The person’s own QR code in a linked app, from a long press on its tab.
struct TabCode: View {
    let id: String
    @EnvironmentObject private var core: Friends
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        let app = core.linkedApps.first { $0.id == id && !$0.code.isEmpty }
        NavigationStack {
            ScrollView {
                if let app {
                    VStack(spacing:16) {
                        if let code = Self.picture(app.code) {
                            Image(uiImage:code).interpolation(.none).resizable().scaledToFit().frame(maxWidth:280)
                                .clipShape(RoundedRectangle(cornerRadius:14)).accessibilityLabel(Text(verbatim:"Your \(app.name) QR code"))
                            Text(verbatim:"Others scan this in \(app.name) to add you there.").font(.footnote).foregroundStyle(.secondary)
                            ShareLink(item:Image(uiImage:code),message:Text(verbatim:"To add me in \(app.name), scan this code there."),
                                      preview:SharePreview("My \(app.name) QR code",image:Image(uiImage:code))) { Label("Share",systemImage:"square.and.arrow.up").shown() }
                                .buttonStyle(.bordered).buttonBorderShape(.capsule)
                        } else {
                            Text(verbatim:"This QR code can’t be shown. You find it in \(app.name) itself.").foregroundStyle(.secondary).padding(.top,30)
                        }
                    }.multilineTextAlignment(.center).padding(24).frame(maxWidth:.infinity)
                }
            }.scrollBounceBehavior(.basedOnSize)
            .screen("QR code of a linked app",title:app.map { "Your \($0.name) QR code" } ?? "")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement:.cancellationAction) { Button(words:"Close") { dismiss() } } }
        }
        .presentationDetents([.medium,.large])
        // It was taken away, or the app is no longer linked.
        .onChange(of:app == nil) { _,gone in if gone { dismiss() } }
    }

    /// Black on white with a white edge of four modules, or many cameras don’t find it.
    private static func picture(_ text: String) -> UIImage? {
        let filter = CIFilter.qrCodeGenerator()
        filter.message = Data(text.utf8)
        filter.correctionLevel = "M"
        guard let code = filter.outputImage, let bits = CIContext().createCGImage(code,from:code.extent) else { return nil }
        // One module of the edge is already there.
        let edge = 3, side = bits.width + 2 * edge, scale = max(4,1000 / side)
        let format = UIGraphicsImageRendererFormat()
        format.scale = 1
        format.opaque = true
        return UIGraphicsImageRenderer(size:CGSize(width:side * scale,height:side * scale),format:format).image { page in
            UIColor.white.setFill()
            page.fill(CGRect(x:0,y:0,width:side * scale,height:side * scale))
            page.cgContext.interpolationQuality = .none
            UIImage(cgImage:bits).draw(in:CGRect(x:edge * scale,y:edge * scale,width:bits.width * scale,height:bits.width * scale))
        }
    }
}

/// Under the tabs for a moment, after a tap on one whose code is there.
struct TabCodeHint: View {
    /// Counts the taps. A new one starts the time again.
    let taps: Int
    @State private var shown = false
    @Environment(\.accessibilityReduceMotion) private var reduced

    var body: some View {
        ZStack {
            if shown {
                Words("Long press for QR code").font(.subheadline).padding(.horizontal,14).padding(.vertical,8)
                    .background(.regularMaterial,in:Capsule()).shadow(color:.black.opacity(0.15),radius:6,y:2)
                    .fixedSize().transition(.opacity)
            }
        }
        // The tab itself offers it to those who don’t see this.
        .allowsHitTesting(false).accessibilityHidden(true)
        .animation(reduced ? nil : .easeOut(duration:0.2),value:shown)
        .task(id:taps) {
            guard taps > 0 else { return }
            shown = true
            do { try await Task.sleep(for:.seconds(2)) } catch { return }
            shown = false
        }
    }
}
