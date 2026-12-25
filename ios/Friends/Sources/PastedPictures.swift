import CryptoKit
import ImageIO
import SwiftUI
import UniformTypeIdentifiers

/// Pictures pasted into a chat's message field. They wait with its draft until they are sent or removed.
struct PastedPicture: Identifiable, Equatable {
    let url: URL
    let small: UIImage
    var id: String { url.path }

    private static var root: URL { PrivateMedia.root.appendingPathComponent("Pasted",isDirectory:true) }

    private static func folder(_ chat: String, _ account: String) -> URL {
        let name = SHA256.hash(data:Data((account + "\n" + chat).utf8)).map { String(format:"%02x",$0) }.joined()
        return root.appendingPathComponent(name,isDirectory:true)
    }

    static func all(_ chat: String, account: String) -> [PastedPicture] {
        ((try? FileManager.default.contentsOfDirectory(at:folder(chat,account),includingPropertiesForKeys:nil)) ?? [])
            .sorted { $0.lastPathComponent < $1.lastPathComponent }
            .compactMap { try? FileManager.default.contentsOfDirectory(at:$0,includingPropertiesForKeys:nil).first }
            .compactMap { file in picture(file).map { PastedPicture(url:file,small:$0) } }
    }

    static func keep(_ media: PendingMedia, for chat: String, account: String) -> PastedPicture? {
        let place = folder(chat,account).appendingPathComponent(String(format:"%015.0f-",Date().timeIntervalSince1970 * 1000) + media.id.uuidString)
        let file = place.appendingPathComponent(media.url.lastPathComponent)
        guard (try? FileManager.default.createDirectory(at:place,withIntermediateDirectories:true)) != nil,
              (try? FileManager.default.moveItem(at:media.url,to:file)) != nil, let small = picture(file) else {
            try? FileManager.default.removeItem(at:place)
            return nil
        }
        return PastedPicture(url:file,small:small)
    }

    func remove() { try? FileManager.default.removeItem(at:url.deletingLastPathComponent()) }

    static func forget(_ chat: String, account: String) { try? FileManager.default.removeItem(at:folder(chat,account)) }

    private static func picture(_ file: URL) -> UIImage? {
        guard let source = CGImageSourceCreateWithURL(file as CFURL,nil) else { return nil }
        return CGImageSourceCreateThumbnailAtIndex(source,0,[kCGImageSourceCreateThumbnailFromImageAlways:true,
            kCGImageSourceCreateThumbnailWithTransform:true,kCGImageSourceThumbnailMaxPixelSize:320] as CFDictionary).map { UIImage(cgImage:$0) }
    }
}

/// A picture above the message field.
struct FieldPicture: View {
    let image: UIImage
    let remove: () -> Void

    var body: some View {
        Image(uiImage:image).resizable().scaledToFill().frame(width:72,height:72)
            .clipShape(RoundedRectangle(cornerRadius:11)).accessibilityLabel("Photo")
            .overlay(alignment:.topTrailing) {
                Button(action:remove) {
                    Image(systemName:"xmark.circle.fill").shown().symbolRenderingMode(.palette).foregroundStyle(.white,.black.opacity(0.6))
                }.font(.title3).padding(3).accessibilityLabel("Remove photo")
            }
    }
}

/// Lets the text field it lies behind take pictures from Paste and from the keyboard. What is on the clipboard is
/// read only once the person pastes.
struct PicturePaste: UIViewRepresentable {
    /// Nil for a picture that can't be opened. Without it the field takes text only.
    let use: ((PendingMedia?) -> Void)?
    var cursor: FieldCursor?

    func makeUIView(context: Context) -> Finder { Finder() }
    func updateUIView(_ view: Finder, context: Context) {
        view.use = use
        view.cursor = cursor
        view.set()
    }

    final class Finder: UIView, UITextPasteDelegate {
        var use: ((PendingMedia?) -> Void)?
        var cursor: FieldCursor?
        private weak var field: UITextView?

        override init(frame: CGRect) {
            super.init(frame:frame)
            isUserInteractionEnabled = false
            NotificationCenter.default.addObserver(self,selector:#selector(began),name:UITextView.textDidBeginEditingNotification,object:nil)
        }
        required init?(coder: NSCoder) { nil }

        @objc private func began(_ note: Notification) {
            guard let text = note.object as? UITextView, let window, text.window == window,
                  convert(bounds,to:window).intersects(text.convert(text.bounds,to:window)) else { return }
            field = text
            cursor?.field = text
            set()
        }

        func set() {
            guard let field else { return }
            let types = UIPasteConfiguration(forAccepting:NSString.self)
            if use != nil { types.addAcceptableTypeIdentifiers([UTType.image.identifier]) }
            field.pasteConfiguration = types
            field.pasteDelegate = self
            Self.offerPaste(in:field)
        }

        /// A text view offers Paste for text only, whatever its paste configuration says. SwiftUI makes the field, so
        /// this one gets a class of its own that asks for pictures too. That looks at the kinds on the clipboard only.
        private static func offerPaste(in field: UITextView) {
            guard let old = object_getClass(field) else { return }
            let name = "SZPicturePaste_" + NSStringFromClass(old)
            guard !NSStringFromClass(old).hasPrefix("SZPicturePaste_") else { return }
            if let made = objc_getClass(name) as? AnyClass { object_setClass(field,made); return }
            let action = #selector(UIResponder.canPerformAction(_:withSender:))
            guard let method = class_getInstanceMethod(old,action), let made = objc_allocateClassPair(old,name,0) else { return }
            typealias Can = @convention(c) (AnyObject, Selector, Selector, Any?) -> Bool
            let before = unsafeBitCast(method_getImplementation(method),to:Can.self)
            let now: @convention(block) (UITextView, Selector, Any?) -> Bool = { view, wanted, sender in
                if before(view,action,wanted,sender) { return true }
                return wanted == #selector(UIResponderStandardEditActions.paste(_:)) && view.isEditable
                    && (view.pasteDelegate as? Finder)?.use != nil && UIPasteboard.general.hasImages
            }
            class_addMethod(made,action,imp_implementationWithBlock(now),method_getTypeEncoding(method))
            objc_registerClassPair(made)
            object_setClass(field,made)
        }

        func textPasteConfigurationSupporting(_ field: UITextPasteConfigurationSupporting, transform item: UITextPasteItem) {
            let source = item.itemProvider
            // Copied text can have a picture of itself beside it.
            guard let use, let type = Self.type(source), !source.hasItemConformingToTypeIdentifier(UTType.plainText.identifier) else {
                item.setDefaultResult()
                return
            }
            item.setNoResult()
            source.loadFileRepresentation(forTypeIdentifier:type) { file, _ in
                // The file is gone when this returns.
                let media = file.flatMap(Self.media)
                DispatchQueue.main.async { use(media) }
            }
        }

        /// One that moves is taken as it is.
        private static func type(_ source: NSItemProvider) -> String? {
            let pictures = source.registeredTypeIdentifiers.compactMap { UTType($0) }.filter { $0.conforms(to:.image) }
            let sent = pictures.filter { PrivateMedia.photos.contains($0.preferredFilenameExtension ?? "") }
            return (sent.first { $0 == .gif } ?? sent.first ?? pictures.first)?.identifier
        }

        private static func media(_ file: URL) -> PendingMedia? {
            if let whole = try? PendingMedia(importing:file) { return whole }
            guard let bytes = SmallPicture.fitting(file,limit:8 * 1024 * 1024) else { return nil }
            let copy = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString + ".jpg")
            defer { try? FileManager.default.removeItem(at:copy) }
            guard (try? bytes.write(to:copy,options:[.atomic,.completeFileProtection])) != nil else { return nil }
            return try? PendingMedia(importing:copy)
        }
    }
}
