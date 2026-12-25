import SwiftUI

/// A picture that was sent to the Assistant. It is never saved.
struct SentPicture {
    let small: UIImage
    /// As the model gets it, while it goes along.
    var bytes: Data?
}

enum AssistantPictures {
    /// So many go with one message.
    static let most = 6
    static let blind = "This agent’s model can’t look at pictures. Choose another model for it, or remove the pictures."

    /// Where pictures wait until they are sent.
    static func place(_ agent: String) -> String { "assistant " + agent }

    static func count(_ pictures: Int) -> String { pictures == 1 ? "1 picture" : "\(pictures) pictures" }

    /// Large enough to read a screenshot. Nil if one of them can't be read.
    static func ready(_ files: [URL]) async -> [Data]? {
        await Task.detached(priority:.userInitiated) {
            let made = files.compactMap(SmallPicture.readable)
            return made.count == files.count ? made : nil
        }.value
    }

    /// `words` with pictures, in the form of a chat completion.
    static func content(_ words: String, _ pictures: [Data]) -> [JSON] {
        [["type":"text","text":words.isEmpty ? "(The person sent this without any words.)" : words]]
            + pictures.map { ["type":"image_url","image_url":["url":"data:image/jpeg;base64," + $0.base64EncodedString()] as JSON] }
    }

    /// `messages` without their pictures.
    static func words(_ messages: [JSON]) -> [JSON] {
        messages.map { message in
            guard let parts = message["content"] as? [JSON] else { return message }
            return message.merging(["content":parts.filter { $0.text("type") == "text" }]) { _,new in new }
        }
    }
}

/// The pictures of a message that was sent, above its words.
struct SentPictures: View {
    let pictures: [SentPicture]
    /// How many there were.
    let count: Int
    /// They don't go along any more.
    var away = false

    var body: some View {
        Group {
            if pictures.isEmpty {
                Text(AssistantPictures.count(count) + ", not kept after SZ Chat was closed").font(.footnote).foregroundStyle(.secondary)
                    .padding(.horizontal,10).padding(.vertical,5).background(.regularMaterial,in:RoundedRectangle(cornerRadius:8))
            } else {
                VStack(alignment:.trailing,spacing:3) {
                    if away {
                        Text(pictures.count == 1 ? "Add it again to ask about it." : "Add them again to ask about them.").font(.footnote).foregroundStyle(.secondary)
                            .padding(.horizontal,10).padding(.vertical,5).background(.regularMaterial,in:RoundedRectangle(cornerRadius:8))
                    }
                    ForEach(Array(stride(from:0,to:pictures.count,by:3)),id:\.self) { first in
                        HStack(spacing:3) {
                            ForEach(first..<min(first + 3,pictures.count),id:\.self) { place in
                                Image(uiImage:pictures[place].small).resizable().scaledToFill().frame(width:100,height:100)
                                    .clipShape(RoundedRectangle(cornerRadius:12)).accessibilityLabel("Picture")
                            }
                        }
                    }
                }
            }
        }.frame(maxWidth:.infinity,alignment:.trailing)
    }
}
