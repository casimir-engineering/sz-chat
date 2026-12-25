import SwiftUI

/// A picture, video or sticker that isn't here yet, in the place it will have.
struct ComingPicture: View {
    let coming: JSON
    /// Asks for it once more. Nil where that isn't possible.
    let again: (() -> Void)?
    @Environment(\.accessibilityReduceMotion) private var reduced
    @State private var dim = false

    static func kind(_ item: JSON) -> String? {
        let kind = item.object("coming").text("kind")
        return item.text("kind") == "message" && ["photo","video","sticker"].contains(kind) ? kind : nil
    }

    private var size: CGSize {
        let given = CGSize(width:coming["width"] as? Int ?? 0,height:coming["height"] as? Int ?? 0)
        let known = given.width > 0 && given.height > 0
        guard coming.text("kind") == "sticker" else { return known ? BubblePictures.fitted(given,enlarge:true) : CGSize(width:200,height:200) }
        let scale = known ? 160 / max(given.width,given.height) : 0
        return known ? CGSize(width:max(44,given.width * scale),height:max(44,given.height * scale)) : CGSize(width:160,height:160)
    }

    var body: some View {
        let kind = coming.text("kind"), failed = coming.text("state") == "failed"
        let label = failed ? coming.text("label") : ""
        let place = ZStack {
            RoundedRectangle(cornerRadius:11).fill(Color.secondary.opacity(kind == "sticker" ? 0.3 : 0.2))
                .opacity(dim && !failed ? 0.45 : 1)
                .animation(failed || reduced ? nil : .easeInOut(duration:1).repeatForever(autoreverses:true),value:dim)
            VStack(spacing:8) {
                if kind == "video" { Image(systemName:"play.fill").shown().font(.title).foregroundStyle(.secondary) }
                if !label.isEmpty { Text(verbatim:label).font(.caption).foregroundStyle(.secondary) }
                if failed && again != nil { Words("Try again").font(.caption.bold()).foregroundStyle(.tint) }
            }.multilineTextAlignment(.center).padding(6)
        }
            .frame(width:size.width,height:size.height).contentShape(Rectangle())
            .onAppear { dim = !reduced }
            .accessibilityElement(children:.combine)
            .accessibilityLabel((kind == "video" ? "Video" : kind == "sticker" ? "Sticker" : "Photo") + (label.isEmpty ? ", loading" : ", " + label))
        if failed, let again { Button(action:again) { place }.buttonStyle(.plain) } else { place }
    }
}
