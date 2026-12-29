import ImageIO
import SwiftUI

struct QuotedText: View {
    var sender = ""
    let text: String
    @Environment(\.hidesWords) private var hides
    var body: some View {
        VStack(alignment:.leading,spacing:1) {
            if !sender.isEmpty { Text(verbatim:sender).font(.caption.bold()).foregroundStyle(.tint).lineLimit(1) }
            MessageWords.line(text,hides:hides).font(.subheadline).foregroundStyle(.primary).lineLimit(3)
        }
        .padding(.leading, 9).padding(.vertical, 3)
        .overlay(alignment: .leading) { Capsule().fill(.tint).frame(width: 3) }
    }
}

/// Pictures in the conversation, read once and kept only in memory.
enum BubblePictures {
    private static let images = NSCache<NSString, UIImage>()
    private static var sizes = [String: CGSize]()
    private static let bound = CGSize(width:250,height:300)

    static func cached(_ path: String) -> UIImage? { images.object(forKey:path as NSString) }

    /// The picture’s place is known before it is drawn, so the conversation doesn’t move.
    static func size(_ path: String) -> CGSize? {
        if let size = sizes[path] { return size }
        guard let source = CGImageSourceCreateWithURL(URL(fileURLWithPath:path) as CFURL,nil),
              let info = CGImageSourceCopyPropertiesAtIndex(source,0,nil) as? [CFString:Any],
              let width = info[kCGImagePropertyPixelWidth] as? CGFloat, width > 0,
              let height = info[kCGImagePropertyPixelHeight] as? CGFloat, height > 0 else { return nil }
        let turned = (info[kCGImagePropertyOrientation] as? Int ?? 1) >= 5
        let size = turned ? CGSize(width:height,height:width) : CGSize(width:width,height:height)
        let fitted = fitted(size)
        sizes[path] = fitted
        return fitted
    }

    /// The place of a picture that is still elsewhere, from the size that came with the message.
    static func place(_ thumbnail: JSON) -> CGSize? {
        if let width = thumbnail["width"] as? Int, let height = thumbnail["height"] as? Int, width > 0, height > 0 {
            return fitted(CGSize(width:width,height:height),enlarge:true)
        }
        return ChatPictures.image(thumbnail.text("path")).map { fitted($0.size,enlarge:true) }
    }

    static func fitted(_ size: CGSize, enlarge: Bool = false) -> CGSize {
        let scale = min(bound.width / max(size.width,1),bound.height / max(size.height,1))
        let used = enlarge ? scale : min(scale,1)
        return CGSize(width:max(90,size.width * used),height:max(60,size.height * used))
    }

    static func load(_ path: String) async -> UIImage? {
        if let image = cached(path) { return image }
        let image = await Task.detached(priority:.userInitiated) { () -> UIImage? in
            let options: [CFString:Any] = [kCGImageSourceCreateThumbnailFromImageAlways:true,
                kCGImageSourceCreateThumbnailWithTransform:true,kCGImageSourceThumbnailMaxPixelSize:900]
            guard let source = CGImageSourceCreateWithURL(URL(fileURLWithPath:path) as CFURL,nil),
                  let image = CGImageSourceCreateThumbnailAtIndex(source,0,options as CFDictionary) else { return nil }
            return UIImage(cgImage:image)
        }.value
        if let image { images.setObject(image,forKey:path as NSString) }
        return image
    }
}

private struct BubblePicture: View {
    let path: String
    let size: CGSize
    @State private var image: UIImage?

    var body: some View {
        ZStack {
            Color.secondary.opacity(0.15)
            if let image = image ?? BubblePictures.cached(path) {
                Image(uiImage:image).resizable().scaledToFill()
            }
        }
        .frame(width:size.width,height:size.height)
        .clipShape(RoundedRectangle(cornerRadius:11))
        .contentShape(RoundedRectangle(cornerRadius:11))
        .task(id:path) { image = await BubblePictures.load(path) }
    }
}

/// What a message says, however it arrived.
struct MessageContent {
    let sender: String
    /// Who wrote the quoted message.
    let quoted: String
    let quote: String
    let body: String
    /// A file that is on this device.
    let path: String?
    let isFile: Bool
    let name: String
    let media: String
    let sticker: Bool
    private let ext: String

    init(_ item: JSON) {
        sender = item.text("group_sender").nonempty ?? item.text("sender")
        let file = item.object("file")
        isFile = item.text("kind") == "transfer"
        let offered = item.rows("actions").first { ["open_file", "open"].contains($0.text("action")) }?["path"] as? String
        path = isFile ? offered ?? file["path"] as? String : nil
        name = file.text("name")
        ext = (path.map { URL(fileURLWithPath:$0).pathExtension } ?? URL(fileURLWithPath:file.text("name")).pathExtension).lowercased()
        let coming = ComingPicture.kind(item)
        media = coming ?? (isFile && VoiceTake.isVoice(name) ? "voice" : item.text("media").nonempty ?? (!isFile ? "" : PrivateMedia.photos.contains(ext) ? "photo" : PrivateMedia.videos.contains(ext) ? "video" : "file"))
        sticker = isFile && item.flag("sticker") || coming == "sticker"
        let original = item.object("quote")
        if original.isEmpty && !isFile {
            let parsed = Draft.parse(item.text("text"))
            quoted = ""
            quote = parsed.quote
            // The word that stands for a picture is for apps that can't show its place.
            body = coming != nil ? item.object("coming").text("caption") : parsed.body.isEmpty ? item.text("label") : parsed.body
        } else {
            // The text can also carry the quote for apps that know no other form.
            let (answered, caption) = Draft.caption(isFile ? item.text("caption") : "")
            quoted = original.text("sender")
            quote = original.isEmpty ? answered : Self.plain(original.text("text"))
            body = coming != nil ? item.object("coming").text("caption") : isFile ? (Self.words[caption] == nil ? caption : "") : quote.isEmpty ? item.text("text") : Draft.parse(item.text("text")).body
        }
    }

    /// Apps name what isn’t text in brackets. Under the picture itself the name says nothing.
    private static let words = ["[Photo]":"Photo", "[Sticker]":"Sticker", "[Video]":"Video", "[Voice]":"Voice message"]

    private static func plain(_ text: String) -> String {
        if let word = words[text] { return word }
        for kind in ["[File] ", "[Link] "] where text.hasPrefix(kind) { return String(text.dropFirst(kind.count)) }
        return text
    }

    /// How the message is named where it can’t be shown: in a quote or before forwarding.
    var title: String {
        if !body.isEmpty { return body }
        if sticker { return "Sticker" }
        switch media {
        case "photo": return "Photo"
        case "video": return "Video"
        case "voice": return "Voice message"
        default: return name
        }
    }

    /// One that this app can play in the chat.
    var isVoice: Bool { isFile && media == "voice" && (path == nil || ext == "m4a") }

    var picture: String? {
        guard let path, PrivateMedia.photos.contains(ext), PrivateMedia.shows(path) else { return nil }
        return path
    }

    var icon: String {
        switch media {
        case "photo": return "photo"
        case "video": return "film"
        case "voice": return "waveform"
        default: return ext == "m4a" ? "waveform" : "doc.fill"
        }
    }
}

struct MessageBubble: View {
    @Environment(\.colorScheme) private var scheme
    let item: JSON
    /// The private chat it is in, for the text of its voice messages.
    var chat: String?
    /// In the chat of a linked app.
    var linked = false
    var react: ((String) -> Void)?
    var quotes: QuoteTaps?
    var openSender: (() -> Void)?
    /// Asks for the address of something shared.
    var resolveCard: (() -> Void)?
    /// Asks for a picture that didn't come.
    var load: (() -> Void)?
    /// The person switched this message back to how it was written.
    var original = false
    /// The whole chat is being translated.
    var translated = false
    /// What the quote says in the reader's language.
    var quoteWords: String?
    var translation: ((TranslationLine.Tap) -> Void)?
    /// Writes to somebody who sent feedback.
    var answer: ((FeedbackSender) -> Void)?
    var showDone: (() -> Void)?
    /// Asks whether to delete it. For one that wasn’t sent.
    var delete: (() -> Void)?
    /// Among those that the same person sent in a row.
    var place = RowPlacing.alone
    @State private var preview = false
    /// Only its small picture is here, and that is what a tap shows.
    @State private var glimpse = false
    @AppStorage(ChatLook.size) private var textSize = 17.0
    private var outgoing: Bool { item.text("direction") == "out" }

    var body: some View {
        if HistoryLine.shows(item) { HistoryLine(item:item,chat:chat) }
        else if linked, outgoing || MessageContent(item).sender.isEmpty, let call = SpokenCall.shown(item) { CallLine(item:call,chat:nil).padding(.horizontal,8) }
        else {
            let message = MessageContent(item)
            let end = MessageEnd(item,state:state(message))
            let named = !outgoing && !message.sender.isEmpty
            let large = message.isFile || SharedCard(item) != nil ? nil : LargeEmoji.size(message.body)
            let bare = message.sticker || large != nil && message.quote.isEmpty
            let inside = !bare && large == nil && endsInWords(message) && end.isShort && !end.isEmpty
            BubbleRow(outgoing:outgoing,place:place,item:named ? item : nil,openSender:openSender,failed:MessageEnd.failed(item) ? FailedSign(item:item,delete:delete) : nil,bare:bare) {
                VStack(alignment: .leading, spacing: 4) {
                    if named && place.isFirst {
                        SenderName(name:message.sender,open:openSender)
                            .padding(.horizontal,bare ? 8 : 0).padding(.vertical,bare ? 3 : 0)
                            .background { if bare { Capsule().fill(.regularMaterial).shown() } }
                    }
                    if !message.quote.isEmpty {
                        if message.sticker { quote(message).padding(.trailing,9).background(.regularMaterial,in:RoundedRectangle(cornerRadius:6)) }
                        else { quote(message) }
                    }
                    if message.isFile { Group { attachment(message) }.keepsTaps() }
                    else if ComingPicture.kind(item) != nil {
                        ComingPicture(coming:item.object("coming"),again:item.rows("actions").contains { $0.text("action") == "load_item" } ? load : nil).keepsTaps()
                    }
                    if message.isVoice, message.body.isEmpty, let chat { VoiceWords(item:item,chat:chat,path:message.path,original:original,translated:translated,translation:translation).keepsTaps() }
                    if let card = SharedCard(item) {
                        if !card.caption.isEmpty { MessageText(raw:card.caption,item:item.text("item_id"),places:MessagePlace.all(item)) }
                        MessageCard(card:card,resolve:resolveCard).keepsTaps()
                    } else if let large { Text(verbatim:LargeEmoji.colored(message.body)).font(.system(size:large)) }
                    else if !message.body.isEmpty {
                        TranslatedText(item:item,text:message.body,original:original,whole:translated,tail:inside ? end.room : nil) { translation?($0) }
                    }
                    if let rest = item.object("partial").text("label").nonempty { Text(verbatim:rest).font(.footnote).foregroundStyle(.secondary) }
                    if Actions.shows(item,without:covered(message)) {
                        Actions(item: item, key: message.isFile ? "transfer_id" : "item_id", without: covered(message)).keepsTaps()
                    }
                    if !item.rows("reactions").isEmpty { reactions.keepsTaps() }
                    if !item.object("feedback").isEmpty || !item.object("done").isEmpty {
                        ChannelLines(item:item,answer:answer,showDone:showDone).keepsTaps()
                    }
                    if !inside && !end.isEmpty {
                        // Without a bubble the time stands on the wallpaper.
                        if bare { MessageEnd.Line(end:end).padding(.horizontal,8).padding(.vertical,3).background(.regularMaterial,in:RoundedRectangle(cornerRadius:12)) }
                        // Its room. It stands at the right end of it.
                        else { MessageEnd.Line(end:end).hidden() }
                    }
                }
                .overlay(alignment:.bottomTrailing) { if !bare && !end.isEmpty { MessageEnd.Line(end:end) } }
                .font(ChatLook.font(textSize))
                .padding(.horizontal, bare ? 6 : 17).padding(.vertical, bare ? 2 : 7)
            }
            .opensFile($preview,path:message.path,name:message.name)
        }
    }

    /// Whether the time has room on the last line: nothing comes after the words.
    private func endsInWords(_ message: MessageContent) -> Bool {
        let translation = item.object("translation")
        guard !message.body.isEmpty, SharedCard(item) == nil, item.object("partial").isEmpty, item.rows("reactions").isEmpty,
              item.object("feedback").isEmpty, item.object("done").isEmpty, !Actions.shows(item,without:covered(message)),
              translation.isEmpty || translated && ["ready","waiting"].contains(translation.text("state")) && !["uncertain","asked","new"].contains(where:translation.flag) else { return false }
        return MessageText.endsInLine(original ? message.body : Translation.words(item) ?? message.body)
    }

    @ViewBuilder private func quote(_ message: MessageContent) -> some View {
        let words = quoteWords ?? message.quote
        if let quotes { QuotedWords(item:item,sender:message.quoted,words:words,taps:quotes) }
        else { QuotedText(sender:message.quoted,text:words) }
    }

    private func state(_ message: MessageContent) -> String {
        item.object("status").text("label").nonempty ?? (outgoing || message.path == nil && (arrival == nil || !shows(message)) ? item.text("status_label") : "")
    }

    private var reactions: some View {
        WrappingRow(gap:5) {
            let rows = item.rows("reactions")
            ForEach(rows.indices, id:\.self) { index in
                let row = rows[index]
                let mine = row.flag("mine")
                let count = row["count"] as? Int ?? 1
                Button { react?(mine ? "" : row.text("emoji")) } label: {
                    Text(verbatim:count > 1 ? "\(row.text("emoji")) \(count)" : row.text("emoji")).font(.caption)
                        .padding(.horizontal,8).padding(.vertical,4)
                        .background(mine ? Color.accentColor.opacity(0.28) : Color.secondary.opacity(0.16),in:Capsule())
                }.buttonStyle(.plain).disabled(react == nil)
            }
        }
    }

    private func get() {
        guard item.rows("actions").contains(where:{ $0.text("action") == "accept_offer" }) else { return }
        Friends.shared.call("accept_offer",["transfer_id":item.text("transfer_id")])
    }

    /// Whether a file that isn’t here waits for a tap or is on its way.
    private var arrival: PicturePlace.Sign? {
        guard MessageContent(item).path == nil else { return nil }
        if item.rows("actions").contains(where:{ $0.text("action") == "accept_offer" }) { return .get }
        guard !outgoing else { return nil }
        let progress = item.object("progress")
        return progress.isEmpty ? nil : .coming(progress.flag("determinate") ? progress["fraction"] as? Double : nil)
    }

    /// Drawn in its place, with a sign on it that says how far it is.
    private func shows(_ message: MessageContent) -> Bool { ["photo","video","voice"].contains(message.media) && !item.flag("too_big") }

    private var fileSize: String {
        let file = item.object("file")
        let bytes = file["size_bytes"] as? Int ?? file["size"] as? Int ?? 0
        return file.text("size_label").nonempty ?? (bytes > 0 ? ByteCountFormatter.string(fromByteCount:Int64(bytes),countStyle:.file) : "")
    }

    /// The buttons a file doesn’t need: a tap on its place gets it, the rest is in the menu of the message.
    private func covered(_ message: MessageContent) -> Set<String> {
        if MessageEnd.failed(item) { return ["retry_item"] }
        guard message.isFile, arrival != nil, shows(message) else { return [] }
        return ["accept_offer","decline_offer","cancel_transfer"]
    }

    @ViewBuilder private func attachment(_ message: MessageContent) -> some View {
        let thumbnail = item.object("thumbnail")
        let progress = item.object("progress")
        if message.sticker {
            let sides = thumbnail["width"] == nil ? thumbnail.merging(item.filter { ["width","height"].contains($0.key) }) { one,_ in one } : thumbnail
            if message.path == nil, let arrival, !item.flag("too_big") {
                // It isn’t here yet, and can wait for a tap like any photo.
                Button(action:get) {
                    PicturePlace(picture:ChatPictures.image(thumbnail.text("path")),icon:message.icon,size:Sticker.size(sides) ?? CGSize(width:160,height:160),sign:arrival,note:"")
                }
                .buttonStyle(.plain).allowsHitTesting(arrival == .get).accessibilityLabel(arrival == .get ? "Download sticker" : "Sticker")
            } else { Sticker(path:message.path,thumbnail:sides) }
        } else if message.isVoice {
            VoiceBubble(id:item.text("item_id"),path:message.path,seconds:Double(item["duration_ms"] as? Int ?? 0) / 1000,outgoing:outgoing,
                        fetch:item.rows("actions").contains { $0.text("action") == "accept_offer" } ? get : nil)
        } else if let path = message.picture, let size = BubblePictures.size(path) {
            Button { preview = true } label: { BubblePicture(path:path,size:size) }
                .buttonStyle(.plain).accessibilityLabel("Photo")
        } else if message.path == nil, ["photo","video"].contains(message.media),
                  let size = BubblePictures.place(thumbnail) ?? (arrival == nil ? nil : CGSize(width:220,height:220)) {
            // The picture itself isn’t here yet. Its preview takes the same place, also before that has arrived.
            // One that never can be here has nothing to tap.
            let never = item.flag("too_big")
            let waits = arrival == .get && !never, small = ChatPictures.image(thumbnail.text("path"))
            Button { if waits { get() } else { glimpse = true } } label: {
                PicturePlace(picture:small,icon:message.icon,size:size,
                             sign:never ? .none : arrival ?? (outgoing && message.media == "video" ? .play : .none),
                             note:waits ? fileSize : "",film:message.media == "video")
            }
            .buttonStyle(.plain).allowsHitTesting(waits || small != nil)
            .opensGlimpse($glimpse,path:thumbnail.text("path"),name:message.name)
            .accessibilityLabel(waits ? item.object("get").text("label").nonempty ?? (message.media == "video" ? "Download video" : "Download photo")
                                : message.media == "video" ? "Video" : "Photo")
        } else if let path = message.path, message.media == "video", FilmPicture.place(path) != nil {
            Button { preview = true } label: {
                FilmPicture(path:path,icon:message.icon,seconds:Double(item["duration_ms"] as? Int ?? 0) / 1000)
            }.buttonStyle(.plain).accessibilityLabel("Video")
        } else {
            let row = HStack(spacing:10) {
                Image(systemName:message.icon).shown().font(.title2).foregroundStyle(.tint)
                VStack(alignment:.leading,spacing:2) {
                    Text(verbatim:message.name).font(.headline).lineLimit(2).multilineTextAlignment(.leading)
                    Text(verbatim:item.text("meta_label")).font(.caption).foregroundStyle(.secondary)
                }
            }.contentShape(Rectangle())
            if message.path != nil {
                Button { preview = true } label: { row }.buttonStyle(.plain).accessibilityHint("Opens the file")
            } else { row }
        }
        if message.path == nil && (arrival == nil || !shows(message)) || outgoing, progress.flag("determinate"), let fraction = progress["fraction"] as? Double, fraction < 1 {
            ProgressView(value:min(max(fraction,0),1)).frame(width:180)
        }
    }
}

/// A message at its side of the chat, on its ground, with the picture of whoever wrote it.
struct BubbleRow<Content: View>: View {
    let outgoing: Bool
    let place: RowPlacing
    /// The message whose writer is shown beside it. Nil where that is clear.
    let item: JSON?
    var openSender: (() -> Void)?
    var failed: FailedSign?
    /// Without a ground.
    var bare = false
    @ViewBuilder let content: () -> Content
    @Environment(\.colorScheme) private var scheme
    @AppStorage(ChatLook.corners) private var corners = 16.0

    var body: some View {
        HStack(alignment:.bottom,spacing:0) {
            if outgoing {
                Spacer(minLength:38)
                if let failed { failed.padding(.bottom,6).padding(.trailing,2) }
            } else if let item {
                if place.isLast { SenderFace(item:item,open:openSender) } else { Color.clear.frame(width:SenderFace.side,height:1) }
            }
            content().background {
                if !bare {
                    let image = BubbleGround.image(dark:scheme == .dark,outgoing:outgoing,place:place,corners:corners), inset = image.capInsets
                    Image(uiImage: image).resizable(capInsets: EdgeInsets(top: inset.top, leading: inset.left, bottom: inset.bottom, trailing: inset.right)).shown()
                }
            }
            if !outgoing { Spacer(minLength:38) }
        }
    }
}

/// The ground of a message: a tail on the last one of a person, and small corners where the next one follows.
enum BubbleGround {
    private static var known = [String:UIImage]()

    static func image(dark: Bool, outgoing: Bool, place: RowPlacing, corners: Double) -> UIImage {
        let key = "\(dark) \(outgoing) \(place) \(corners)"
        if let image = known[key] { return image }
        let fill = outgoing ? UIColor(rgb: dark ? 0x23547e : 0xd9fdd3) : UIColor(rgb: dark ? 0x263141 : 0xffffff)
        let beside: MessageBubbleImageNeighbors = place == .alone ? .none : place == .first ? .top(side:false) : place == .last ? .bottom : .both
        let image = messageBubbleImage(maxCornerRadius: corners, minCornerRadius: min(6,corners), incoming: !outgoing,
                                       fillColor: fill, strokeColor: .clear, neighbors: beside, shadow: nil,
                                       wallpaper: .none, knockout: false)
        known[key] = image
        return image
    }
}

struct SenderName: View {
    let name: String
    let open: (() -> Void)?
    var body: some View {
        let text = Text(name:name).font(.subheadline.bold()).foregroundStyle(.tint).lineLimit(1)
        if let open { Button(action:open) { text.contentShape(Rectangle()) }.buttonStyle(.plain).keepsTaps().accessibilityHint("Opens the profile") } else { text }
    }
}

/// One after the other, on more lines where there is no room.
struct WrappingRow: Layout {
    let gap: CGFloat
    private func places(_ width: CGFloat, _ views: Subviews) -> ([CGPoint],CGSize) {
        var at = CGPoint.zero, high: CGFloat = 0, wide: CGFloat = 0
        let places = views.map { view -> CGPoint in
            let size = view.sizeThatFits(.unspecified)
            if at.x > 0, at.x + size.width > width { at = CGPoint(x:0,y:at.y + high + gap); high = 0 }
            defer { at.x += size.width + gap }
            high = max(high,size.height)
            wide = max(wide,at.x + size.width)
            return at
        }
        return (places,CGSize(width:wide,height:at.y + high))
    }
    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize { places(proposal.width ?? .infinity,subviews).1 }
    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        for (view,at) in zip(subviews,places(bounds.width + 0.5,subviews).0) { view.place(at:CGPoint(x:bounds.minX + at.x,y:bounds.minY + at.y),proposal:.unspecified) }
    }
}
