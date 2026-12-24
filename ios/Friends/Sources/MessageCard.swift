import SwiftUI

/// Something shared in a linked chat: a link, a place, a contact. Its words and picture come from someone else and may be meant to mislead,
/// so nothing is loaded for it, nothing opens without a tap, and the server a link leads to is always shown.
struct SharedCard {
    struct Door { let url: String; let label: String; let failed: String }

    let kind: String
    let title: String
    let description: String
    let site: String
    let caption: String
    /// Nil without a picture, empty while it is still on its way.
    let picture: String?
    let url: URL?
    let host: String
    let door: Door?
    let state: String
    let note: String
    /// What the button says that asks for a missing address.
    let ask: String?

    init?(_ item: JSON) {
        let card = item.object("card")
        guard item.text("kind") == "message", !card.text("title").isEmpty else { return nil }
        kind = card.text("kind")
        title = card.text("title")
        description = card.text("description")
        site = card.text("site")
        caption = card.text("caption")
        picture = card.object("picture").isEmpty ? nil : card.object("picture").text("path")
        host = card.text("host")
        // Exactly as given, or not at all.
        let address = URL(string:card.text("url"),encodingInvalidCharacters:false)
        url = !host.isEmpty && address?.scheme?.lowercased() == "https" ? address : nil
        let open = card.object("open")
        door = open.text("url").isEmpty || open.text("label").isEmpty ? nil
            : Door(url:open.text("url"),label:open.text("label"),failed:open.text("failed"))
        state = card.text("state")
        note = card.text("note")
        ask = item.rows("actions").first { $0.text("action") == "resolve_card" }?.text("label").nonempty
    }

    /// Changes when the card needs another height.
    var shape: String { [title,description,site,caption,picture == nil ? "" : "picture",url == nil ? "" : host,door?.label ?? "",note,ask ?? ""].joined(separator:"\n") }

    var symbol: String {
        switch kind {
        case "link": return "link"
        case "app": return "square.grid.2x2"
        case "place": return "mappin.and.ellipse"
        case "contact": return "person.crop.circle"
        case "record": return "text.bubble"
        default: return "doc.text"
        }
    }

    @MainActor static func open(_ door: Door, _ openURL: OpenURLAction) {
        let failed = { if !door.failed.isEmpty { Friends.shared.notice = door.failed } }
        // Never back into this app.
        guard let url = URL(string:door.url,encodingInvalidCharacters:false), let scheme = url.scheme?.lowercased(),
              !own.contains(scheme) else { failed(); return }
        openURL(url) { opened in if !opened { failed() } }
    }

    private static let own: [String] = ((Bundle.main.object(forInfoDictionaryKey:"CFBundleURLTypes") as? [[String:Any]]) ?? [])
        .flatMap { $0["CFBundleURLSchemes"] as? [String] ?? [] }.map { $0.lowercased() }
}

struct MessageCard: View {
    let card: SharedCard
    /// Asks for the address.
    let resolve: (() -> Void)?
    /// The system opens it: the browser, or the app it belongs to.
    @Environment(\.openURL) private var openURL

    private var tap: (() -> Void)? {
        if let url = card.url { return { openURL(url) } }
        if let door = card.door { return { SharedCard.open(door,openURL) } }
        if card.ask != nil, card.state != "asking", let resolve { return resolve }
        return nil
    }

    var body: some View {
        VStack(alignment:.leading,spacing:8) {
            if let tap {
                Button(action:tap) { content.contentShape(Rectangle()) }.buttonStyle(.plain)
            } else { content.accessibilityElement(children:.combine) }
            if card.url != nil, let door = card.door {
                Divider()
                Button { SharedCard.open(door,openURL) } label: { Text(verbatim:door.label).frame(maxWidth:.infinity,alignment:.leading).contentShape(Rectangle()) }
                    .buttonStyle(.plain).foregroundStyle(.tint).font(.subheadline)
            }
        }
        .padding(10).frame(width:250,alignment:.leading)
        .background(Color.secondary.opacity(0.12),in:RoundedRectangle(cornerRadius:11))
    }

    private var content: some View {
        VStack(alignment:.leading,spacing:8) {
            HStack(alignment:.top,spacing:10) {
                VStack(alignment:.leading,spacing:3) {
                    Text(verbatim:card.title).font(.subheadline.bold()).lineLimit(3)
                    if !card.description.isEmpty { Text(verbatim:card.description).font(.caption).foregroundStyle(.secondary).lineLimit(3) }
                    if !card.site.isEmpty { Text(verbatim:card.site).font(.caption2).foregroundStyle(.secondary).lineLimit(1) }
                }.multilineTextAlignment(.leading).frame(maxWidth:.infinity,alignment:.leading)
                ZStack {
                    Color.secondary.opacity(0.15)
                    if let image = card.picture.flatMap({ ChatPictures.image($0,side:180) }) {
                        Image(uiImage:image).resizable().scaledToFill()
                    } else { Image(systemName:card.symbol).shown().font(.title3).foregroundStyle(.secondary) }
                }
                .frame(width:56,height:56).clipShape(RoundedRectangle(cornerRadius:8)).accessibilityHidden(true)
            }
            if card.url != nil {
                // On a line and with a symbol of its own, apart from what the card says about itself. The end of the name counts.
                Divider()
                HStack(spacing:5) {
                    Image(systemName:"globe").shown()
                    Text(verbatim:card.host).lineLimit(1).truncationMode(.head)
                }.font(.caption.monospaced()).foregroundStyle(.tint)
            } else if let door = card.door {
                Divider()
                Text(verbatim:door.label).font(.subheadline).foregroundStyle(.tint)
            } else if let ask = card.ask, card.state != "asking", resolve != nil {
                Divider()
                Text(verbatim:ask).shown(ifFixed:ask).font(.subheadline).foregroundStyle(.tint)
            }
            if !card.note.isEmpty {
                HStack(spacing:6) {
                    if card.state == "asking" { ProgressView().controlSize(.small) }
                    Text(verbatim:card.note)
                }.font(.caption).foregroundStyle(.secondary)
            }
        }
    }
}
