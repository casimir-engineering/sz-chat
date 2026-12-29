import SwiftUI

/// Photos and videos that were sent together, in one frame. Each stays a message of its own.
struct AlbumBubble<Photo: View>: View {
    let row: HistoryRow
    let openSender: (() -> Void)?
    let quotes: QuoteTaps
    /// What the photo that has words says, in the reader's language where there is a translation.
    let words: (JSON) -> AnyView
    @ViewBuilder let photo: (JSON) -> Photo

    var body: some View {
        let first = row.item, outgoing = first.text("direction") == "out"
        let sender = MessageContent(first).sender
        let named = !outgoing && !sender.isEmpty
        let shapes = row.items.map { item -> CGFloat in
            let size = AlbumPhoto.size(MessageContent(item),item) ?? CGSize(width:1,height:1)
            return size.width / max(size.height,1)
        }
        let said = row.items.first { !$0.text("caption").isEmpty && !MessageContent($0).body.isEmpty }
        BubbleRow(outgoing:outgoing,place:row.place,item:named ? first : nil,openSender:openSender) {
            VStack(alignment:.leading,spacing:4) {
                if named && row.place.isFirst { SenderName(name:sender,open:openSender).padding(.horizontal,6) }
                if let answer = row.items.first(where:{ !MessageContent($0).quote.isEmpty }) {
                    let quoted = MessageContent(answer)
                    QuotedWords(item:answer,sender:quoted.quoted,words:quoted.quote,taps:quotes)
                        .modifier(RowMenu(menu:{ _ in quotes.menu(answer) })).padding(.horizontal,6)
                }
                Mosaic(shapes:shapes) { ForEach(row.items.indices,id:\.self) { at in photo(row.items[at]).id(row.items[at].text("item_id")) } }
                    .clipShape(RoundedRectangle(cornerRadius:11))
                if let said { words(said).padding(.horizontal,6) }
                let last = row.items[row.items.count - 1]
                HStack { Spacer(minLength:0); MessageEnd.Line(end:MessageEnd(last,state:last.object("status").text("label"))) }.padding(.horizontal,6)
            }
            .frame(width:280).padding(.horizontal,10).padding(.vertical,5)
        }
    }
}

/// Rows of up to three pictures, cut so that the whole is about as high as it is wide.
struct Mosaic: Layout {
    let shapes: [CGFloat]
    static let gap: CGFloat = 0.008

    /// Where each picture goes, in parts of the width.
    static func places(_ ratios: [CGFloat]) -> [CGRect] {
        let shapes = ratios.map { min(max($0,0.6),1.9) }
        guard shapes.count > 1 else { return [CGRect(x:0,y:0,width:1,height:min(1.2,1 / (shapes.first ?? 1)))] }
        if (3...4).contains(shapes.count), shapes[0] < 0.85 {
            // A tall one, with the others beside it.
            let wide: CGFloat = 0.62, high = min(wide / shapes[0],1.05), count = shapes.count - 1
            let each = (high - gap * CGFloat(count - 1)) / CGFloat(count)
            return [CGRect(x:0,y:0,width:wide,height:high)] + (0..<count).map { CGRect(x:wide + gap,y:CGFloat($0) * (each + gap),width:1 - wide - gap,height:each) }
        }
        func height(_ from: Int, _ count: Int) -> CGFloat {
            min(max((1 - gap * CGFloat(count - 1)) / shapes[from..<(from + count)].reduce(0,+),0.24),0.95)
        }
        var best = [Int](), least = CGFloat.greatestFiniteMagnitude
        func search(_ from: Int, _ cuts: [Int], _ high: CGFloat) {
            if from == shapes.count {
                let far = abs(high - 1) + (cuts.contains(1) ? 0.1 : 0)
                if far < least { least = far; best = cuts }
                return
            }
            for count in 1...min(3,shapes.count - from) { search(from + count,cuts + [count],high + height(from,count) + (from > 0 ? gap : 0)) }
        }
        search(0,[],0)
        var places = [CGRect](), top: CGFloat = 0
        for count in best {
            let high = height(places.count,count), row = shapes[places.count..<(places.count + count)], room = 1 - gap * CGFloat(count - 1), sum = row.reduce(0,+)
            var left: CGFloat = 0
            for shape in row {
                let wide = room * shape / sum
                places.append(CGRect(x:left,y:top,width:wide,height:high))
                left += wide + gap
            }
            top += high + gap
        }
        return places
    }

    func makeCache(subviews: Subviews) -> [CGRect] { Self.places(shapes) }
    func updateCache(_ cache: inout [CGRect], subviews: Subviews) { cache = Self.places(shapes) }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout [CGRect]) -> CGSize {
        let width = proposal.width ?? 280
        return CGSize(width:width,height:(cache.map(\.maxY).max() ?? 0) * width)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout [CGRect]) {
        for (view,spot) in zip(subviews,cache) {
            view.place(at:CGPoint(x:bounds.minX + spot.minX * bounds.width,y:bounds.minY + spot.minY * bounds.width),
                       proposal:ProposedViewSize(width:spot.width * bounds.width,height:spot.height * bounds.width))
        }
    }
}

/// One picture of an album.
struct AlbumPhoto: View {
    let item: JSON
    /// Nil while messages aren’t being selected.
    var picked: Bool?
    var delete: (() -> Void)?
    @State private var preview = false
    @State private var glimpse = false
    @State private var picture: UIImage?

    /// How large it is, or nil where nothing of it is known.
    static func size(_ message: MessageContent, _ item: JSON) -> CGSize? {
        if message.media == "photo", let path = message.path, let size = BubblePictures.size(path) { return size }
        return BubblePictures.place(item.object("thumbnail"))
    }

    private var waits: Bool { item.rows("actions").contains { $0.text("action") == "accept_offer" } }

    var body: some View {
        let message = MessageContent(item), video = message.media == "video"
        let progress = item.object("progress")
        let state: PicturePlace.Sign = item.flag("too_big") ? .none : waits ? .get
            : !progress.isEmpty ? .coming(progress.flag("determinate") ? progress["fraction"] as? Double : nil)
            : video ? .play : .none
        let small = ChatPictures.image(item.object("thumbnail").text("path"))
        Button(action:tap) {
            Color.secondary.opacity(0.15)
                .overlay { if let shown = picture ?? message.path.flatMap(BubblePictures.cached) ?? small { Image(uiImage:shown).resizable().scaledToFill() } }
                .overlay { sign(state) }
                .overlay(alignment:.bottomLeading) { reactions }
                .overlay { if picked == true { Color.accentColor.opacity(0.3) } }
                .modifier(JumpMark(on:item.flag("highlighted"),strength:0.3,corner:0))
                .overlay(alignment:.topTrailing) {
                    if let picked {
                        Image(systemName:picked ? "checkmark.circle.fill" : "circle").shown().font(.title3)
                            .foregroundStyle(.white,picked ? Color.accentColor : .clear).shadow(radius:1).padding(5)
                    }
                }
                .clipped().contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(waits ? (video ? "Download video" : "Download photo") : video ? "Video" : "Photo")
        .task(id:message.path) {
            guard let path = message.path else { return }
            picture = video ? await FilmPicture.load(path) : await BubblePictures.load(path)
        }
        .opensFile($preview,path:message.path,name:message.name)
        .opensGlimpse($glimpse,path:item.object("thumbnail").text("path"),name:message.name)
        .overlay { if MessageEnd.failed(item) { FailedSign(item:item,delete:delete) } }
    }

    private func tap() {
        if waits { Friends.shared.call("accept_offer",["transfer_id":item.text("transfer_id")]) }
        else if MessageContent(item).path != nil { preview = true }
        else { glimpse = true }
    }

    @ViewBuilder private func sign(_ sign: PicturePlace.Sign) -> some View {
        switch sign {
        case .none: EmptyView()
        case .play: round { Image(systemName:"play.fill").shown() }
        case .get: round { Image(systemName:"arrow.down").shown().fontWeight(.semibold) }
        case .coming(let part):
            round {
                if let part {
                    Circle().trim(from:0,to:min(max(part,0.03),1)).stroke(style:StrokeStyle(lineWidth:2.5,lineCap:.round)).rotationEffect(.degrees(-90)).padding(5)
                } else { ProgressView().tint(.white) }
            }
        }
    }

    private func round<Content: View>(@ViewBuilder _ content: () -> Content) -> some View {
        content().foregroundStyle(.white).frame(width:38,height:38).background(.black.opacity(0.45),in:Circle())
    }

    @ViewBuilder private var reactions: some View {
        let shown = item.rows("reactions").map { row -> String in
            let count = row["count"] as? Int ?? 1
            return count > 1 ? "\(row.text("emoji")) \(count)" : row.text("emoji")
        }
        if !shown.isEmpty {
            Text(verbatim:shown.joined(separator:" ")).font(.caption).foregroundStyle(.white).lineLimit(1)
                .padding(.horizontal,7).padding(.vertical,2).background(.black.opacity(0.5),in:Capsule()).padding(5)
        }
    }
}
