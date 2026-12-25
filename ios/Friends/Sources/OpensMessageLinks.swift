import SwiftUI

/// Opens what was tapped in the words of a message, and asks before a link that can be mistaken for another one.
struct OpensMessageLinks: ViewModifier {
    private struct Doubt: Identifiable { let id = UUID(); let address: URL; let server: String }
    @State private var doubt: Doubt?
    @Environment(\.openURL) private var open

    func body(content: Content) -> some View {
        content
            .environment(\.openURL,OpenURLAction { url in
                RowTouch.last = Date()
                let given = URLComponents(url:url,resolvingAgainstBaseURL:false)?.queryItems ?? []
                func value(_ name: String) -> String { given.first { $0.name == name }?.value ?? "" }
                switch url.scheme {
                case "szchat-show": ShownWords.shared.show(value("item")); return .handled
                case "szchat-ask":
                    if let address = MessageLink.url(value("to")) { doubt = Doubt(address:address,server:value("server")) }
                    return .handled
                default: return .systemAction
                }
            })
            .alert(Text(verbatim:ScreenCover.own("Open this link?")),isPresented:Binding(get:{ doubt != nil },set:{ if !$0 { doubt = nil } }),presenting:doubt) { link in
                Button(words:"Open") { open(link.address) }
                Button(words:"Cancel",role:.cancel) {}
            } message: { Text(verbatim:"Its address can be mistaken for another one. It leads to:\n\n" + $0.server) }
    }
}
