import CoreTransferable
import ImageIO
import PhotosUI
import SwiftUI
import UniformTypeIdentifiers

/// Makes stickers of any pictures: one that moves as it is, of a photo the part that the person chooses.
@MainActor final class StickerMaker: ObservableObject {
    static let shared = StickerMaker()

    enum Source { case photo(PhotosPickerItem), file(URL), message(String) }

    /// The photo to cut now.
    struct Cut {
        let id = UUID()
        let photo: EditedPhoto
        let index: Int?
    }

    private enum Failure: Error { case unfit, refused(String), late }

    /// The library takes none that is larger, in bytes.
    private nonisolated static let largest = 2_000_000
    /// The longest side of a sticker made from a photo.
    private nonisolated static let side: CGFloat = 512
    private static let again = "Couldn’t add the sticker. Try again."
    private static let unfit = "This picture can’t be made into a sticker."

    /// It stays open from one photo to the next.
    @Published private(set) var cut: Cut?
    /// Which of how many is being made, where there are several.
    @Published private(set) var part: (Int, Int)?
    /// Something is being read or made.
    @Published private(set) var busy = false
    /// The person has been waiting for a moment.
    @Published private(set) var late = false
    /// Where it is said and asked: over the photo on the whole screen, or else in the chat.
    @Published var viewers = Set<UUID>()
    var chats = Set<UUID>()
    private var work: Task<Void,Never>?
    private var answer: CheckedContinuation<PhotoEdit?,Error>?

    /// Whether a sticker can be made of the picture of a message. One that is among the person’s stickers already offers something else.
    nonisolated static func can(_ item: JSON) -> Bool {
        let message = MessageContent(item)
        guard Friends.shared.supportsStickers, Friends.shared.makesStickers, item.text("sticker_id").isEmpty,
              message.sticker || message.media == "photo", let path = message.path, PrivateMedia.directory(of:path) != nil else { return false }
        return PrivateMedia.photos.contains(URL(fileURLWithPath:path).pathExtension.lowercased())
    }

    func stop() {
        work?.cancel()
        reply(.failure(CancellationError()))
    }

    /// Nil leaves this one out.
    func use(_ edit: PhotoEdit?) { reply(.success(edit)) }

    private func reply(_ with: Result<PhotoEdit?,Error>) {
        answer?.resume(with:with)
        answer = nil
    }

    /// In the order they were chosen. The first one stands first.
    func make(_ sources: [Source]) {
        guard !sources.isEmpty, work == nil else { return }
        work = Task {
            wait(true)
            var added = 0, unfit = 0
            var wrong: String?
            do {
                for (index, source) in sources.enumerated() {
                    part = sources.count > 1 ? (index + 1,sources.count) : nil
                    do { if try await add(source,at:added) { added += 1 } }
                    catch Failure.unfit { unfit += 1 }
                }
            } catch is CancellationError {
            } catch Failure.refused(let words) { wrong = words }
            catch { wrong = Self.full(error) ? "There isn’t enough space on this iPhone." : Self.again }
            wait(false)
            let page = cut != nil
            cut = nil
            if page && viewers.isEmpty { await ScreenCover.settled() }
            work = nil
            let good = added == 1 ? "Added to your stickers" : "\(added) stickers added"
            if let wrong { fail(added > 0 ? good + ". " + wrong : wrong); return }
            let bad = unfit == 1 ? "1 picture can’t be made into a sticker." : "\(unfit) pictures can’t be made into stickers."
            if added > 0 { Stickers.shared.say(good + (unfit > 0 ? ". " + bad : "")) }
            else if unfit > 0 { fail(sources.count == 1 ? Self.unfit : bad) }
        }
    }

    private func fail(_ words: String) {
        if viewers.isEmpty { Friends.shared.notice = words } else { Stickers.shared.say(words) }
    }

    private func wait(_ on: Bool) {
        busy = on
        late = false
        guard on else { return }
        Task {
            try? await Task.sleep(for:.milliseconds(400))
            if busy { late = true }
        }
    }

    /// Whether it was added, and not left out by the person.
    private func add(_ source: Source, at place: Int) async throws -> Bool {
        // The copy is gone with this.
        let (file, copy) = try await read(source)
        defer { withExtendedLifetime(copy) {} }
        try Task.checkCancellation()
        if let made = try await Self.stoppable({ try Self.moving(file) }) {
            // The file made is gone with this too.
            defer { withExtendedLifetime(made) {} }
            try await keep(made.file ?? file,place)
            return true
        }
        guard let photo = await Task.detached(priority:.userInitiated,operation:{ EditedPhoto(file,side:2048) }).value else { throw Failure.unfit }
        // Nobody is there to cut it.
        guard !viewers.isEmpty || !chats.isEmpty else { throw CancellationError() }
        try Task.checkCancellation()
        // The place to choose photos closes first.
        if cut == nil && viewers.isEmpty { await ScreenCover.settled(); try Task.checkCancellation() }
        wait(false)
        let edit = try await withCheckedThrowingContinuation { answer = $0; cut = Cut(photo:photo,index:part?.0) }
        wait(true)
        guard let edit else { return false }
        let still = try await Task.detached(priority:.userInitiated) { try Self.still(photo,edit) }.value
        try Task.checkCancellation()
        defer { withExtendedLifetime(still) {} }
        try await keep(still.url,place)
        return true
    }

    private func keep(_ file: URL, _ place: Int) async throws {
        try await withCheckedThrowingContinuation { (done: CheckedContinuation<Void,Error>) in
            Stickers.shared.add(file,at:place) { error in
                switch error {
                case nil: done.resume()
                case let error? where error.text("code") == "limit" && !error.text("message").isEmpty: done.resume(throwing:Failure.refused(error.text("message")))
                case let error? where error.text("code") == "invalid_field": done.resume(throwing:Failure.unfit)
                default: done.resume(throwing:Failure.late)
                }
            }
        }
    }

    /// The file to read, and what keeps a copy of it.
    private func read(_ source: Source) async throws -> (URL, PendingMedia?) {
        switch source {
        case .message(let path):
            guard PrivateMedia.shows(path) else { throw Failure.unfit }
            return (URL(fileURLWithPath:path),nil)
        case .photo(let item):
            let copy = try await Self.stoppable {
                guard let taken = try await item.loadTransferable(type:Taken.self) else { throw Failure.late }
                return try taken.copy.get()
            }
            return (copy.url,copy)
        case .file(let url):
            let copy = try await Self.stoppable {
                let open = url.startAccessingSecurityScopedResource()
                defer { if open { url.stopAccessingSecurityScopedResource() } }
                return try Self.copied(url)
            }
            return (copy.url,copy)
        }
    }

    /// Ends as soon as it is cancelled, whatever `act` still waits for, such as a photo that has to come from iCloud.
    private nonisolated static func stoppable<Value>(_ act: @escaping @Sendable () async throws -> Value) async throws -> Value {
        let first = First<Value>()
        let task = Task.detached(priority:.userInitiated) {
            do { first.end(.success(try await act())) } catch { first.end(.failure(error)) }
        }
        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { first.begin($0) }
        } onCancel: {
            task.cancel()
            first.end(.failure(CancellationError()))
        }
    }

    /// Only what comes first counts.
    private final class First<Value>: @unchecked Sendable {
        private let lock = NSLock()
        private var ended = false
        private var early: Result<Value,Error>?
        private var waiting: CheckedContinuation<Value,Error>?

        func begin(_ who: CheckedContinuation<Value,Error>) {
            let result = lock.withLock { () -> Result<Value,Error>? in
                defer { early = nil }
                if early == nil { waiting = who }
                return early
            }
            if let result { who.resume(with:result) }
        }

        func end(_ result: Result<Value,Error>) {
            let who = lock.withLock { () -> CheckedContinuation<Value,Error>? in
                guard !ended else { return nil }
                ended = true
                defer { waiting = nil }
                if waiting == nil { early = result }
                return waiting
            }
            who?.resume(with:result)
        }
    }

    /// A picture as it lies in the photo library, whatever its kind.
    private struct Taken: Transferable {
        /// What went wrong is kept too, as the system would hand on an error of its own.
        let copy: Result<PendingMedia,Error>
        static var transferRepresentation: some TransferRepresentation {
            FileRepresentation(importedContentType:.image) { file in Taken(copy:Result { try StickerMaker.copied(file.file) }) }
        }
    }

    private nonisolated static func copied(_ file: URL) throws -> PendingMedia {
        try fits(file)
        let copy = try PendingMedia(name:"Picture." + (file.pathExtension.lowercased().nonempty ?? "image"))
        try FileManager.default.copyItem(at:file,to:copy.url)
        return copy
    }

    private nonisolated static func fits(_ file: URL) throws {
        let facts = try file.resourceValues(forKeys:[.isRegularFileKey,.fileSizeKey])
        guard facts.isRegularFile == true, let bytes = facts.fileSize, bytes > 0, bytes <= 64 * 1024 * 1024 else { throw Failure.unfit }
    }

    private nonisolated static func full(_ error: Error) -> Bool {
        let error = error as NSError
        return error.domain == NSCocoaErrorDomain && error.code == NSFileWriteOutOfSpaceError || error.domain == NSPOSIXErrorDomain && error.code == Int(ENOSPC)
    }

    private struct Moving {
        /// Nil: the file as it is.
        var file: URL? { made?.url }
        let made: PendingMedia?
    }

    /// Nil for a picture that stands still. Read from what is in the file, never from its name.
    private nonisolated static func moving(_ file: URL) throws -> Moving? {
        try fits(file)
        guard let source = CGImageSourceCreateWithURL(file as CFURL,[kCGImageSourceShouldCache:false] as CFDictionary), let type = CGImageSourceGetType(source) as String?,
              CGImageSourceGetCount(source) > 0, let facts = CGImageSourceCopyPropertiesAtIndex(source,0,nil) as? [CFString:Any],
              let width = facts[kCGImagePropertyPixelWidth] as? Int, let height = facts[kCGImagePropertyPixelHeight] as? Int,
              width > 0, height > 0 else { throw Failure.unfit }
        // Other kinds hold a second picture that isn’t the next one, such as the other eye’s.
        guard [UTType.gif,.webP,.png].contains(where:{ $0.identifier == type }), CGImageSourceGetCount(source) > 1 else {
            guard width <= 30_000, height <= 30_000, width * height <= 120_000_000 else { throw Failure.unfit }
            return nil
        }
        let bytes = try file.resourceValues(forKeys:[.fileSizeKey]).fileSize ?? .max
        if type != UTType.png.identifier, bytes <= largest, width <= 8192, height <= 8192 {
            guard type == UTType.webP.identifier else { return Moving(made:nil) }
            guard let plain = withoutNotes(try Data(contentsOf:file)) else { throw Failure.unfit }
            return Moving(made:try written(plain,"webp"))
        }
        guard width <= 8192, height <= 8192, width * height <= 16_000_000 else { throw Failure.unfit }
        do { return Moving(made:try written(try SmallerMovie(source:source,width:width,height:height).gif(most:largest),"gif")) }
        catch is SmallerMovie.Failure { throw Failure.unfit }
    }

    /// Without the notes in a WebP, which can say where it was made. Nil for one that isn’t whole.
    private nonisolated static func withoutNotes(_ file: Data) -> Data? {
        let from = [UInt8](file)
        guard from.count > 12, from[0..<4].elementsEqual("RIFF".utf8), from[8..<12].elementsEqual("WEBP".utf8) else { return nil }
        var made = [UInt8]("RIFF".utf8) + [0,0,0,0] + [UInt8]("WEBP".utf8)
        var at = 12
        while at + 8 <= from.count {
            let size = Int(from[at + 4]) | Int(from[at + 5]) << 8 | Int(from[at + 6]) << 16 | Int(from[at + 7]) << 24
            guard at + 8 + size <= from.count else { return nil }
            let end = min(from.count,at + 8 + size + size % 2)
            let name = from[at..<at + 4]
            if !name.elementsEqual("EXIF".utf8), !name.elementsEqual("XMP ".utf8) {
                let start = made.count
                made += from[at..<end]
                if name.elementsEqual("VP8X".utf8), size > 0 { made[start + 8] &= ~0x0c }
                if made.count % 2 != 0 { made.append(0) }
            }
            at = end
        }
        for byte in 0..<4 { made[4 + byte] = UInt8((made.count - 8) >> (8 * byte) & 0xff) }
        return Data(made)
    }

    private nonisolated static func still(_ photo: EditedPhoto, _ edit: PhotoEdit) throws -> PendingMedia {
        let made = photo.sticker(edit,side:side)
        return try written(made.bytes,made.clear ? "png" : "jpg")
    }

    private nonisolated static func written(_ bytes: Data, _ ending: String) throws -> PendingMedia {
        let made = try PendingMedia(name:"Sticker." + ending)
        try bytes.write(to:made.url,options:[.atomic,.completeFileProtection])
        return made
    }
}

/// The part of a photo that becomes a sticker.
struct StickerCut: View {
    @ObservedObject private var maker = StickerMaker.shared
    /// Until the page has closed.
    @State private var last: StickerMaker.Cut?
    @State private var edit = PhotoEdit()
    @State private var square = false

    private var cut: StickerMaker.Cut? { maker.cut ?? last }

    var body: some View {
        VStack(spacing:8) {
            HStack {
                // Skip leaves out only this one.
                if maker.part != nil { sign("xmark","Close") { maker.stop() } } else { Color.clear.frame(width:48,height:48) }
                Spacer(minLength:0)
                Text(verbatim:maker.part.map { "New sticker, \($0.0) of \($0.1)" } ?? "New sticker").shown().font(.headline)
                    .multilineTextAlignment(.center).accessibilityAddTraits(.isHeader)
                Spacer(minLength:0)
                Color.clear.frame(width:48,height:48)
            }.padding(.horizontal,8)
            ZStack {
                // Behind a photo that is clear in places something has to show dark lines too.
                if let cut { CropArea(photo:cut.photo,edit:edit,square:square,ground:cut.photo.clear ? Color(uiColor:UIColor(rgb:0x8a8f94)) : nil) { edit.crop = $0 }
                    // The next one moves and isn’t shown. The one before is done.
                    .opacity(cut.index == maker.part?.0 ? 1 : 0) }
                if maker.late {
                    HStack(spacing:12) { ProgressView().tint(.white); Words("Making the sticker…") }
                        .padding(14).background(.black.opacity(0.7),in:RoundedRectangle(cornerRadius:14))
                }
            }.frame(maxHeight:.infinity).allowsHitTesting(!maker.busy)
            ViewThatFits(in:.horizontal) {
                HStack(spacing:0) { frames; Spacer(); turns }
                VStack(spacing:4) { HStack { frames }; HStack { turns } }
            }.padding(.horizontal,20).disabled(maker.busy).opacity(maker.busy ? 0.4 : 1)
            HStack {
                if maker.part == nil { Button { maker.stop() } label: { Words("Cancel").frame(minHeight:44).contentShape(Rectangle()) } }
                else { Button { maker.use(nil) } label: { Words("Skip").opacity(maker.busy ? 0.4 : 1).frame(minHeight:44).contentShape(Rectangle()) }.disabled(maker.busy) }
                Spacer()
                Button { maker.use(edit) } label: { Words("Add").bold().opacity(maker.busy ? 0.4 : 1).frame(minHeight:44).contentShape(Rectangle()) }.disabled(maker.busy)
            }.padding(.horizontal,20)
        }
        .foregroundStyle(.white)
        .background(Color.black.ignoresSafeArea())
        .environment(\.colorScheme,.dark)
        .screenMark("New sticker")
        .onChange(of:maker.cut?.id,initial:true) { _,_ in
            guard let now = maker.cut else { return }
            last = now
            edit = PhotoEdit()
            square = false
        }
    }

    @ViewBuilder private var frames: some View {
        frame("Free",false)
        frame("Square",true)
    }

    @ViewBuilder private var turns: some View {
        sign("rotate.left","Turn left") { edit.turnLeft() }
        sign("arrow.left.and.right.righttriangle.left.righttriangle.right","Mirror") { edit.mirror() }
    }

    private func frame(_ name: StaticString, _ equal: Bool) -> some View {
        Button {
            square = equal
            if equal, let photo = cut?.photo { edit.makeSquare(photo.size) }
        } label: {
            Words(name).font(.subheadline.weight(square == equal ? .semibold : .regular)).padding(.horizontal,14).frame(minHeight:36)
                .background(square == equal ? Color.white.opacity(0.24) : .clear,in:Capsule()).frame(minHeight:44).contentShape(Rectangle())
        }.buttonStyle(.plain).fixedSize().accessibilityAddTraits(square == equal ? .isSelected : [])
    }

    private func sign(_ icon: String, _ name: StaticString, _ action: @escaping () -> Void) -> some View {
        Button(action:action) { Image(systemName:icon).shown().font(.title2).frame(width:48,height:48).contentShape(Rectangle()) }
            .buttonStyle(.plain).accessibilityLabel(ScreenCover.own(name))
    }
}

/// The first place among the stickers: makes new ones.
struct NewStickerButton: View {
    let photos: () -> Void
    let files: () -> Void

    var body: some View {
        Menu {
            Button(action:photos) { Label("Photos",systemImage:"photo.on.rectangle").shown() }
            Button(action:files) { Label("Files",systemImage:"folder").shown() }
        } label: {
            RoundedRectangle(cornerRadius:12).fill(Color.secondary.opacity(0.12))
                .overlay { Image(systemName:"plus").shown().font(.system(size:26,weight:.medium)).foregroundStyle(.secondary) }
                .padding(4).contentShape(Rectangle())
        }
        .menuOrder(.fixed).buttonStyle(.plain).accessibilityLabel(ScreenCover.own("New sticker"))
    }
}

/// Where new stickers can come from.
struct StickerSources: ViewModifier {
    @Binding var photos: Bool
    @Binding var files: Bool
    @State private var picked = [PhotosPickerItem]()

    func body(content: Content) -> some View {
        content
            .photosPicker(isPresented:$photos,selection:$picked,maxSelectionCount:30,selectionBehavior:.ordered,matching:.images,preferredItemEncoding:.current)
            .onChange(of:picked) { _,now in
                guard !now.isEmpty else { return }
                StickerMaker.shared.make(now.map { .photo($0) })
                picked = []
            }
            // Not `fileImporter`: inside a page that has one of its own, a second one never opens.
            .sheet(isPresented:$files) {
                PictureFiles { urls in
                    files = false
                    if !urls.isEmpty { StickerMaker.shared.make(urls.map { .file($0) }) }
                }.ignoresSafeArea()
            }
    }
}

private struct PictureFiles: UIViewControllerRepresentable {
    /// Nothing if it was closed without a choice.
    let chosen: ([URL]) -> Void

    func makeCoordinator() -> Keeper { Keeper() }

    func makeUIViewController(context: Context) -> UIDocumentPickerViewController {
        let page = UIDocumentPickerViewController(forOpeningContentTypes:[.image])
        page.allowsMultipleSelection = true
        page.delegate = context.coordinator
        return page
    }

    func updateUIViewController(_ page: UIDocumentPickerViewController, context: Context) { context.coordinator.chosen = chosen }

    final class Keeper: NSObject, UIDocumentPickerDelegate {
        var chosen: (([URL]) -> Void)?
        func documentPicker(_ page: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) {
            // The one that was tapped last comes first.
            chosen?(urls.reversed())
        }
        func documentPickerWasCancelled(_ page: UIDocumentPickerViewController) { chosen?([]) }
    }
}
