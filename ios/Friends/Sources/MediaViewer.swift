import SwiftUI

extension View {
    /// Opens the file of a message: a photo or video over the whole screen, with the others of the chat beside it,
    /// anything else on a sheet. There is nothing to it until it is asked for.
    func opensFile(_ open: Binding<Bool>, path: String?, name: String, gallery: [JSON]? = nil) -> some View {
        background { if open.wrappedValue, let path { FileOpener(path:path,name:name,gallery:gallery) { open.wrappedValue = false } } }
    }
}

private struct FileOpener: View {
    let path: String
    let name: String
    var gallery: [JSON]?
    let closed: () -> Void
    @State private var viewer = false
    @State private var sheet = false

    var body: some View {
        Color.clear
            .coveredFull(isPresented:$viewer) {
                MediaViewer(path:path,gallery:gallery) { still { viewer = false } }.modifier(OpensMessageLinks()).onDisappear(perform:closed)
            }
            .coveredSheet(isPresented:$sheet,onDismiss:closed) { PrivatePreview(path:path,name:name) }
            .onAppear {
                if MediaPage.kind(path) == nil { sheet = true } else { still { viewer = true } }
            }
    }

    private func still(_ change: () -> Void) {
        var plain = Transaction()
        plain.disablesAnimations = true
        withTransaction(plain,change)
    }
}

/// A photo or video of the chat.
struct MediaPage: Identifiable {
    let path: String
    let video: Bool
    /// Nil once the message itself isn’t loaded anymore.
    var item: JSON?
    var id: String { path }
    var file: URL { URL(fileURLWithPath:path) }

    static func kind(_ path: String) -> PrivateMedia.Kind? {
        guard let folder = PrivateMedia.directory(of:path), let kind = PrivateMedia.inspect(URL(fileURLWithPath:path),below:folder),
              kind == .photo || kind == .video else { return nil }
        return kind
    }

    init?(_ path: String, item: JSON? = nil) {
        guard let kind = Self.kind(path) else { return nil }
        self.path = path
        self.item = item
        video = kind == .video
    }
}

/// The photos and videos of the chat, one after the other, oldest first.
struct MediaViewer: View {
    let path: String
    /// What to turn through instead of the photos of the open chat.
    var gallery: [JSON]?
    let close: () -> Void
    @EnvironmentObject private var core: Friends
    @ObservedObject private var phone = DirectCalls.shared
    @StateObject private var film = FilmPlayer()
    @State private var pages = [MediaPage]()
    @State private var current: String
    @State private var pictures = [String:UIImage]()
    @State private var failed = Set<String>()
    @State private var turns = [String:Int]()
    @State private var controls = true
    @State private var here = false
    @State private var pulled: CGFloat = 0
    /// The photo whose text and codes can be touched.
    @State private var touched: String?
    @State private var codes: [PhotoCode]?
    @State private var text: Bool?
    /// Something couldn’t be looked through.
    @State private var missed = false
    @State private var content: CodeText?
    @State private var copied: UUID?
    @State private var forwarding: ForwardBatch?
    @State private var saved = [String:Bool]()
    @Environment(\.openURL) private var openURL
    @Environment(\.scenePhase) private var phase
    @Environment(\.accessibilityReduceMotion) private var reduced
    @Environment(\.accessibilityVoiceOverEnabled) private var voiceOver

    init(path: String, gallery: [JSON]? = nil, close: @escaping () -> Void) {
        self.path = path
        self.gallery = gallery
        self.close = close
        _current = State(initialValue:path)
    }

    private var page: MediaPage? { pages.first { $0.path == current } }

    /// The one that was opened stays, also when its message isn’t among the loaded ones.
    private func read(_ chat: JSON) {
        let old = Dictionary(pages.map { ($0.path,$0) }) { a,_ in a }
        var seen = Set<String>()
        var next = (gallery ?? chat.rows("items")).compactMap { item -> MediaPage? in
            let message = MessageContent(item)
            guard let path = message.path, !message.sticker, ["photo","video"].contains(message.media), seen.insert(path).inserted else { return nil }
            if var known = old[path] { known.item = item; return known }
            return MediaPage(path,item:item)
        }
        if !next.contains(where:{ $0.path == current }) {
            // The chat behind it changed as a whole. What is being looked at stays alone.
            next = (old[current] ?? MediaPage(current)).map { [MediaPage($0.path)].compactMap { $0 } } ?? []
        }
        pages = next
    }

    private func leave() {
        film.pause()
        guard !reduced else { close(); return }
        withAnimation(.easeOut(duration:0.18)) { here = false } completion: { close() }
    }

    private func pull(_ way: CGFloat, _ speed: CGFloat?) {
        guard let speed else { pulled = way; return }
        if way > 110 || way > 0 && speed > 900 { leave() } else { withAnimation(.snappy(duration:0.25)) { pulled = 0 } }
    }

    private func tapped() {
        guard !voiceOver else { return }
        withAnimation(reduced ? nil : .easeInOut(duration:0.2)) { controls.toggle() }
    }

    var body: some View {
        ZStack {
            Color.black.opacity(here ? max(0.35,1 - pulled / 500) : 0)
            TabView(selection:$current) {
                ForEach(pages) { page in content(page).tag(page.path) }
            }
            .tabViewStyle(.page(indexDisplayMode:.never))
            .offset(y:pulled).opacity(here ? 1 : 0).scaleEffect(here ? 1 : 0.92)
        }
        .ignoresSafeArea()
        .overlay { if controls, pulled == 0, here, page?.video == true, film.player != nil { FilmButton(film:film) } }
        .overlay(alignment:.top) { if controls, pulled == 0, here { top } }
        .overlay(alignment:.bottom) { if controls, pulled == 0, here { bottom } }
        .modifier(StickerNote(viewer:true))
        .statusBarHidden(!controls)
        .overlay { if phase != .active { Color(uiColor:.systemBackground).ignoresSafeArea() } }
        .screenMark("Photo")
        .presentationBackground(.clear)
        .environment(\.colorScheme,.dark)
        .accessibilityAction(.escape) { leave() }
        .onAppear { withAnimation(reduced ? nil : .easeOut(duration:0.2)) { here = true } }
        .onReceive(core.$chat) { read($0) }
        .onChange(of:current) { _,_ in touched = nil }
        .task(id:touched.map { "\(turns[$0] ?? 0) " + $0 }) {
            look()
            guard let touched, let image = pictures[touched]?.cgImage else { return }
            let found = await PhotoCode.find(image,turns:turns[touched] ?? 0)
            if !Task.isCancelled { codes = found ?? []; if found == nil { missed = true } }
        }
        .task(id:copied) {
            guard copied != nil else { return }
            do { try await Task.sleep(for:.seconds(2)) } catch { return }
            copied = nil
        }
        .task(id:current) {
            film.close()
            if gallery == nil && current == pages.first?.path && core.chat.flag("has_earlier") { core.earlier() }
            // What was tapped plays at once, one that was only swiped to waits.
            if let page = MediaPage(current), page.video { await film.open(page.file,play:current == path && phone.current.state == .idle) }
        }
        // A video that plays has the screen for itself after a moment.
        .task(id:[film.playing,controls]) {
            guard film.playing, controls, !voiceOver else { return }
            do { try await Task.sleep(for:.seconds(3)) } catch { return }
            withAnimation { controls = false }
        }
        .onChange(of:film.playing) { _,playing in if !playing { controls = true } }
        .onChange(of:voiceOver) { _,on in if on { controls = true } }
        .onChange(of:phase) { _,now in if now == .background { film.pause() } }
        .onChange(of:phone.current.state) { _,now in if now != .idle { film.pause() } }
        .onChange(of:core.ready) { _,ready in if !ready { close() } }
        // What the app has to say appears below this page.
        .onChange(of:core.notice) { _,said in if said != nil { leave() } }
        .onDisappear { film.close() }
        .coveredSheet(item:$content) { CodeContent(text:$0.text) }
        .coveredSheet(item:$forwarding) { ForwardSheet(source:core.chat.text("conversation_id"),batch:$0) }
    }

    @ViewBuilder private func content(_ page: MediaPage) -> some View {
        if page.video { FilmPage(file:page.file,film:page.path == current ? film : nil,pull:pull,tapped:tapped) }
        else {
            ZStack {
                if let image = pictures[page.path] { ZoomedPhoto(image:turned(image,turns[page.path] ?? 0),pull:pull,reading:reading(page.path),toggle:tapped) }
                else if failed.contains(page.path) { Words("This photo can’t be shown.").foregroundStyle(.white).padding(24) }
                else { ProgressView().tint(.white) }
            }
            .ignoresSafeArea()
            // Only the photos nearby stay in memory.
            .task {
                guard pictures[page.path] == nil else { return }
                let image = await SmallPicture.still(page.file,2400)
                guard !Task.isCancelled else { return }
                if let image { pictures[page.path] = image } else { failed.insert(page.path) }
            }
            .onDisappear { pictures[page.path] = nil }
        }
    }

    private struct CodeText: Identifiable { let id = UUID(); let text: String }

    /// Nothing is known of the photo yet, or not of the way it is turned now.
    private func look() {
        codes = nil
        text = nil
        missed = false
        copied = nil
    }

    private func reading(_ path: String) -> PhotoReading? {
        guard path == touched else { return nil }
        return PhotoReading(codes:codes ?? [],menu:menu) { text = $0 ?? false; if $0 == nil { missed = true } }
    }

    /// What a tap on a QR code offers.
    private func menu(_ code: PhotoCode) -> UIMenu? {
        func row(_ name: StaticString, _ icon: String, _ action: @escaping () -> Void) -> UIAction {
            UIAction(title:"\(name)",image:UIImage(systemName:icon)) { _ in action() }
        }
        let copy = row("Copy","doc.on.doc") { ScanClipboard.copy(code.value); copied = UUID() }
        switch code.value {
        case .unreadable: return nil
        case .binary: return UIMenu(children:[copy])
        case .text(let value):
            var rows = [copy,row("Show content","text.alignleft") { content = CodeText(text:value) }]
            switch ScanCode(value) {
            // Their questions are asked by the app itself, below this page.
            case .app, .channel: rows.append(row("Open link","link") { leave(); after { core.openedLink = OpenedLink(text:value) } })
            case .friend(let id): rows.append(row("Add friend","person.badge.plus") { leave(); after { core.openedTarget = .friend(id) } })
            case .link, .unknown:
                let words = value.trimmingCharacters(in:.whitespacesAndNewlines)
                if !words.contains(where:\.isWhitespace), ["http","https","mailto","tel"].contains(URL(string:words)?.scheme?.lowercased() ?? ""),
                   let link = MessageLink(start:0,end:0,address:words).tap { rows.append(row("Open link","link") { openURL(link) }) }
            }
            return UIMenu(title:String(value.prefix(160)),children:rows)
        }
    }

    private func after(_ action: @escaping () -> Void) {
        Task { try? await Task.sleep(for:.seconds(0.5)); action() }
    }

    /// What can be done with the text and the codes of this photo.
    private var hint: StaticString? {
        guard touched == current else { return nil }
        if copied != nil { return "Copied for 1 minute" }
        guard let codes, let text else { return "Looking for text and QR codes…" }
        let readable = codes.filter { if case .unreadable = $0.value { false } else { true } }.count
        switch (text,readable) {
        case (true,0): return "Hold text to select it."
        case (true,1): return "Hold text to select it, or tap the QR code."
        case (true,_): return "Hold text to select it, or tap a QR code."
        case (false,0): return missed ? "Couldn’t look for text and QR codes." : "No text or QR codes found."
        case (false,1): return "Tap the QR code."
        default: return "Tap a QR code."
        }
    }

    private func turned(_ image: UIImage, _ turns: Int) -> UIImage {
        guard turns > 0, let picture = image.cgImage else { return image }
        return UIImage(cgImage:picture,scale:1,orientation:[.up,.right,.down,.left][turns])
    }

    private var top: some View {
        HStack {
            sign("xmark","Close") { leave() }
            Spacer()
            if pages.count > 1, let place = pages.firstIndex(where:{ $0.path == current }) {
                Text(verbatim:"\(place + 1) of \(pages.count)").shown().font(.headline.monospacedDigit())
            }
            Spacer()
            if page?.video == false { sign("rotate.right","Rotate") { look(); turns[current] = ((turns[current] ?? 0) + 1) % 4 } }
            else { Color.clear.frame(width:44,height:44) }
        }
        .foregroundStyle(.white).padding(.horizontal,8)
        .background(alignment:.top) { shade(.top) }
        .transition(.opacity)
    }

    private var bottom: some View {
        VStack(spacing:10) {
            if saved[current] == false {
                Words("Couldn’t save. Allow SZ Chat to add photos in iPhone Settings → Privacy & Security → Photos.")
                    .font(.footnote).multilineTextAlignment(.center).padding(.horizontal,16)
            }
            if let hint { Words(hint).font(.footnote).multilineTextAlignment(.center).padding(.horizontal,16) }
            if page?.video == true, film.player != nil { FilmBar(film:film) }
            HStack(alignment:.top,spacing:0) {
                control(saved[current] == true ? "Saved to Photos" : "Save",saved[current] == true ? "checkmark" : "square.and.arrow.down") {
                    let path = current
                    MessageClipboard.save(path) { saved[path] = $0 }
                }.disabled(saved[current] == true)
                control("Share","square.and.arrow.up") { film.pause(); MessageShare.open(current) }
                if let item = page?.item, !core.chat.text("conversation_id").isEmpty {
                    control("Forward","arrowshape.turn.up.right") { film.pause(); forwarding = ForwardBatch([item]) }
                }
                if let item = page?.item, StickerMaker.can(item) {
                    let path = current
                    control("Add to stickers","plus.circle") { StickerMaker.shared.make([.message(path)]) }
                }
                if page?.video == false { 
                    control("Text & QR","text.viewfinder") { touched = touched == current ? nil : current }.disabled(pictures[current] == nil)
                        .foregroundStyle(touched == current ? AnyShapeStyle(.yellow) : AnyShapeStyle(.white))
                        .accessibilityAddTraits(touched == current ? .isSelected : [])
                }
            }.padding(.horizontal,8)
        }
        .foregroundStyle(.white).padding(.bottom,8)
        .background(alignment:.bottom) { shade(.bottom) }
        .transition(.opacity)
    }

    private func shade(_ edge: VerticalEdge) -> some View {
        LinearGradient(colors:[.black.opacity(0.7),.clear],startPoint:edge == .top ? .top : .bottom,endPoint:edge == .top ? .bottom : .top)
            .padding(edge == .top ? .bottom : .top,-30).ignoresSafeArea().allowsHitTesting(false)
    }

    private func sign(_ icon: String, _ name: StaticString, _ action: @escaping () -> Void) -> some View {
        Button(action:action) { Image(systemName:icon).shown().font(.headline).frame(width:44,height:44).contentShape(Rectangle()) }
            .buttonStyle(.plain).accessibilityLabel(ScreenCover.own(name))
    }

    private func control(_ title: StaticString, _ icon: String, _ action: @escaping () -> Void) -> some View {
        Button(action:action) {
            VStack(spacing:5) {
                Image(systemName:icon).shown().font(.title3).frame(height:26)
                Words(title).font(.caption).multilineTextAlignment(.center)
            }.frame(maxWidth:.infinity,minHeight:54,alignment:.top).contentShape(Rectangle())
        }.buttonStyle(.plain)
    }
}
