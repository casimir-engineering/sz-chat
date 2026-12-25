import CryptoKit
import ImageIO
import SwiftUI
import UniformTypeIdentifiers

/// Photos and videos to be sent from a chat. They wait with its draft until they are sent or removed.
struct PastedPicture: Identifiable, Equatable {
    let url: URL
    let small: UIImage
    /// Stays the same when the photo is changed.
    var id: String { String(folder.lastPathComponent.prefix(52)) }
    var video: Bool { PrivateMedia.videos.contains(url.pathExtension.lowercased()) }
    var changeable: Bool { !video && url.pathExtension.lowercased() != "gif" }
    private var folder: URL { url.deletingLastPathComponent() }

    private static var root: URL { PrivateMedia.root.appendingPathComponent("Pasted",isDirectory:true) }

    private static func folder(_ chat: String, _ account: String) -> URL {
        let name = SHA256.hash(data:Data((account + "\n" + chat).utf8)).map { String(format:"%02x",$0) }.joined()
        return root.appendingPathComponent(name,isDirectory:true)
    }

    static func all(_ chat: String, account: String) -> [PastedPicture] {
        ((try? FileManager.default.contentsOfDirectory(at:folder(chat,account),includingPropertiesForKeys:nil)) ?? [])
            .sorted { $0.lastPathComponent < $1.lastPathComponent }
            // If the app ended while a changed photo was being kept, the one before the change goes.
            .reduce(into:[URL]()) { kept, one in
                // Its photo isn’t written yet, or never was.
                guard (try? FileManager.default.contentsOfDirectory(atPath:one.path))?.isEmpty != true else { return }
                if let last = kept.last, one.lastPathComponent.hasPrefix(last.lastPathComponent) {
                    try? FileManager.default.removeItem(at:last)
                    kept.removeLast()
                }
                kept.append(one)
            }
            .compactMap { try? FileManager.default.contentsOfDirectory(at:$0,includingPropertiesForKeys:nil).first }
            .compactMap { file in picture(file).map { PastedPicture(url:file,small:$0) } }
    }

    static func keep(_ media: PendingMedia, for chat: String, account: String) -> PastedPicture? {
        let place = folder(chat,account).appendingPathComponent(String(format:"%015.0f-",Date().timeIntervalSince1970 * 1000) + media.id.uuidString)
        return put(place,media.url.lastPathComponent) { try FileManager.default.moveItem(at:media.url,to:$0) }
    }

    /// The same one with another picture, in the same place of the row.
    func changed(_ bytes: Data, name: String = "Photo.jpg") -> PastedPicture? {
        guard let made = Self.put(URL(fileURLWithPath:folder.path + "e"),name,{ try bytes.write(to:$0,options:[.atomic,.completeFileProtection]) }) else { return nil }
        try? FileManager.default.removeItem(at:folder)
        return made
    }

    private static func put(_ place: URL, _ name: String, _ write: (URL) throws -> Void) -> PastedPicture? {
        let file = place.appendingPathComponent(name)
        guard (try? FileManager.default.createDirectory(at:place,withIntermediateDirectories:true)) != nil,
              (try? write(file)) != nil, let small = picture(file) else {
            try? FileManager.default.removeItem(at:place)
            return nil
        }
        return PastedPicture(url:file,small:small)
    }

    func remove() {
        PhotoOriginals.forget(id)
        try? FileManager.default.removeItem(at:folder)
    }

    static func forget(_ chat: String, account: String) {
        let place = folder(chat,account)
        for one in (try? FileManager.default.contentsOfDirectory(atPath:place.path)) ?? [] { PhotoOriginals.forget(String(one.prefix(52))) }
        try? FileManager.default.removeItem(at:place)
    }

    private static func picture(_ file: URL) -> UIImage? {
        (PrivateMedia.videos.contains(file.pathExtension.lowercased()) ? SmallPicture.frame(file,320) : SmallPicture.photo(file,320)).map { UIImage(cgImage:$0) }
    }
}

/// How a photo in the row was before it was changed, so that it can be changed again. Until it is sent or the app ends.
enum PhotoOriginals {
    private static let lock = NSLock()
    private static var kept = [String:(photo: PendingMedia, edit: PhotoEdit)]()

    static func of(_ id: String) -> (photo: PendingMedia, edit: PhotoEdit)? { lock.withLock { kept[id] } }
    static func keep(_ photo: PendingMedia, _ edit: PhotoEdit, for id: String) { lock.withLock { kept[id] = (photo,edit) } }
    static func forget(_ id: String) { _ = lock.withLock { kept.removeValue(forKey:id) } }
}

/// A picture above the message field.
struct FieldPicture: View {
    let image: UIImage
    var video = false
    let open: () -> Void
    let remove: () -> Void

    var body: some View {
        Button(action:open) {
            Image(uiImage:image).resizable().scaledToFill().frame(width:72,height:72)
                .overlay { if video { Image(systemName:"play.fill").shown().foregroundStyle(.white).shadow(radius:2) } }
                .clipShape(RoundedRectangle(cornerRadius:11)).contentShape(RoundedRectangle(cornerRadius:11))
        }.buttonStyle(.plain).accessibilityLabel(video ? "Video" : "Photo")
            .overlay(alignment:.topTrailing) {
                Button(action:remove) {
                    Image(systemName:"xmark.circle.fill").shown().symbolRenderingMode(.palette).foregroundStyle(.white,.black.opacity(0.6))
                }.font(.title3).padding(3).accessibilityLabel(video ? "Remove video" : "Remove photo")
            }
    }
}

/// Lets the text field it lies behind take pictures from Paste and from the keyboard. What is on the clipboard is
/// read only once the person pastes.
struct PicturePaste: UIViewRepresentable {
    /// Nil for a picture that can't be opened. Without it the field takes text only.
    let use: ((PendingMedia?) -> Void)?
    var cursor: FieldCursor?
    /// Whether marked words can be made bold and so on.
    var styles = false

    func makeUIView(context: Context) -> Finder { Finder() }
    func updateUIView(_ view: Finder, context: Context) {
        view.use = use
        view.cursor = cursor
        view.styles = styles ? view.styles ?? StyledField() : nil
        view.set()
    }

    final class Finder: UIView, UITextPasteDelegate {
        var use: ((PendingMedia?) -> Void)?
        var cursor: FieldCursor?
        var styles: StyledField?
        private weak var field: UITextView?

        override init(frame: CGRect) {
            super.init(frame:frame)
            isUserInteractionEnabled = false
            NotificationCenter.default.addObserver(self,selector:#selector(began),name:UITextView.textDidBeginEditingNotification,object:nil)
            NotificationCenter.default.addObserver(self,selector:#selector(typed),name:UITextView.textDidChangeNotification,object:nil)
        }
        required init?(coder: NSCoder) { nil }

        @objc private func began(_ note: Notification) {
            if let text = note.object as? UITextView, lies(behind:text) { take(text) }
        }

        private func lies(behind text: UITextView) -> Bool {
            guard let window, text.window == window else { return false }
            return convert(bounds,to:window).intersects(text.convert(text.bounds,to:window))
        }

        /// Before the first tap in it too: a draft can already have styles.
        override func layoutSubviews() {
            super.layoutSubviews()
            guard styles != nil, field == nil else { return }
            var place: UIView? = superview
            for _ in 0..<4 {
                guard let here = place else { return }
                if let text = Self.text(in:here,4), lies(behind:text) { return take(text) }
                place = here.superview
            }
        }

        private static func text(in view: UIView, _ depth: Int) -> UITextView? {
            if let text = view as? UITextView { return text }
            guard depth > 0 else { return nil }
            for part in view.subviews { if let text = text(in:part,depth - 1) { return text } }
            return nil
        }

        private func take(_ text: UITextView) {
            if field !== text {
                field = text
                // SwiftUI sets the text anew now and then, without its look. This comes before it is drawn.
                NotificationCenter.default.removeObserver(self,name:NSTextStorage.willProcessEditingNotification,object:nil)
                NotificationCenter.default.addObserver(self,selector:#selector(changes),name:NSTextStorage.willProcessEditingNotification,object:text.textStorage)
            }
            cursor?.field = text
            set()
            look()
        }

        @objc private func typed(_ note: Notification) {
            if let field, note.object as? UITextView === field { look() }
        }
        @objc private func changes() { if let field { styles?.show(in:field,within:true) } }
        private func look() { if let field { styles?.show(in:field) } }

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
        private static var made = [String:AnyClass]()
        private static func offerPaste(in field: UITextView) {
            guard let old = object_getClass(field) else { return }
            let name = "SZPicturePaste_" + NSStringFromClass(old)
            guard !NSStringFromClass(old).hasPrefix("SZPicturePaste_") else { return }
            if let made = made[name] { object_setClass(field,made); return }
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
            let build = #selector(UIResponder.buildMenu(with:))
            if let method = class_getInstanceMethod(old,build) {
                typealias Build = @convention(c) (AnyObject, Selector, AnyObject) -> Void
                let before = unsafeBitCast(method_getImplementation(method),to:Build.self)
                let now: @convention(block) (UITextView, AnyObject) -> Void = { view, builder in
                    before(view,build,builder)
                    guard let builder = builder as? UIMenuBuilder, builder.system == .context,
                          let menu = (view.pasteDelegate as? Finder)?.styles?.menu(for:view) else { return }
                    builder.insertSibling(menu,afterMenu:.standardEdit)
                }
                class_addMethod(made,build,imp_implementationWithBlock(now),method_getTypeEncoding(method))
            }
            objc_registerClassPair(made)
            Self.made[name] = made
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
                let media = file.flatMap(PendingMedia.opening)
                DispatchQueue.main.async { use(media) }
            }
        }

        /// One that moves is taken as it is.
        private static func type(_ source: NSItemProvider) -> String? {
            let pictures = source.registeredTypeIdentifiers.compactMap { UTType($0) }.filter { $0.conforms(to:.image) }
            let sent = pictures.filter { PrivateMedia.photos.contains($0.preferredFilenameExtension ?? "") }
            return (sent.first { $0 == .gif } ?? sent.first ?? pictures.first)?.identifier
        }
    }
}
