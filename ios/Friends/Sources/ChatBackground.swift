import CoreImage
import PhotosUI
import SwiftUI

/// What lies behind the messages of every chat: the usual colors, others, or a photo of the person's own.
enum ChatBackground {
    /// Empty for the usual one, the name of a tone, or "photo " and which one.
    static let key = "chatBackground", blur = "chatBackgroundBlur"

    /// From one corner to the other, by day and by night.
    struct Tone: Identifiable {
        let name: StaticString
        let day: [UInt32], night: [UInt32]
        var id: String { "\(name)" }
        func colors(_ scheme: ColorScheme) -> [Color] { (scheme == .dark ? night : day).map { Color(uiColor:UIColor(rgb:$0)) } }
    }

    static let usual = Tone(name:"Standard",day:[0xd8ebde,0xc3dfe7],night:[0x16222f,0x0e1822])
    static let tones = [usual,
        Tone(name:"Blue",day:[0xd3e4f7,0xb7d0ee],night:[0x14233c,0x0c1628]),
        Tone(name:"Purple",day:[0xe6def6,0xcfc6ec],night:[0x251d3b,0x161126]),
        Tone(name:"Pink",day:[0xf8dfe7,0xeec7d6],night:[0x351c28,0x201119]),
        Tone(name:"Orange",day:[0xfbe6d2,0xf3cfb0],night:[0x35241a,0x1f150f]),
        Tone(name:"Yellow",day:[0xf8f0cf,0xebdfae],night:[0x2e2a18,0x1b180d]),
        Tone(name:"Green",day:[0xdcefcf,0xbfe0b6],night:[0x1b2e1c,0x0f1b11]),
        Tone(name:"Gray",day:[0xe9ebee,0xd5d9de],night:[0x1f2226,0x121416])]

    static func isPhoto(_ choice: String) -> Bool { choice.hasPrefix("photo ") }
    static func tone(_ choice: String) -> Tone? { tones.dropFirst().first { $0.id == choice } }

    private static var file: URL { PrivateMedia.root.appendingPathComponent("Chat background.jpg") }
    /// The one in use, read once.
    @MainActor private static var known: (name: String, image: UIImage)?

    @MainActor static func photo(_ choice: String, blurred: Bool) -> UIImage? {
        guard isPhoto(choice) else { return nil }
        let name = name(choice,blurred)
        if let known, known.name == name { return known.image }
        guard let image = read(blurred) else {
            // It doesn't come along to another iPhone. Before the first unlock it is only out of reach.
            if !FileManager.default.fileExists(atPath:file.path) {
                DispatchQueue.main.async { if UserDefaults.standard.string(forKey:key) == choice { UserDefaults.standard.set("",forKey:key) } }
            }
            return nil
        }
        known = (name,image)
        return image
    }

    /// Reads the photo when the app starts, so that the first chat opens without a wait.
    @MainActor static func prepare() async {
        let choice = UserDefaults.standard.string(forKey:key) ?? "", blurred = UserDefaults.standard.bool(forKey:blur)
        guard isPhoto(choice), known == nil, let image = await Task.detached(priority:.userInitiated,operation:{ read(blurred) }).value,
              known == nil, UserDefaults.standard.string(forKey:key) == choice else { return }
        known = (name(choice,blurred),image)
    }

    private static func name(_ choice: String, _ blurred: Bool) -> String { choice + (blurred ? " blurred" : "") }

    private static func read(_ blurred: Bool) -> UIImage? {
        guard let image = UIImage(contentsOfFile:file.path)?.preparingForDisplay() else { return nil }
        return blurred ? soft(image) ?? image : image
    }

    private static func soft(_ image: UIImage) -> UIImage? {
        guard let whole = CIImage(image:image) else { return nil }
        // Smaller first: nothing fine is left of it anyway.
        let scale = min(1,900 / max(whole.extent.width,whole.extent.height))
        let small = whole.transformed(by:CGAffineTransform(scaleX:scale,y:scale)), area = small.extent.integral
        let done = small.clampedToExtent().applyingGaussianBlur(sigma:12).cropped(to:area)
        return CIContext().createCGImage(done,from:area).map { UIImage(cgImage:$0) }
    }

    /// Keeps a photo of its own for the chats, without its place and camera details. Gives the choice, or nil if it can't be read.
    static func keep(_ photo: URL) async -> String? {
        await Task.detached(priority:.userInitiated) {
            guard let image = SmallPicture.photo(photo,2600) else { return nil }
            var file = file
            guard (try? FileManager.default.createDirectory(at:PrivateMedia.root,withIntermediateDirectories:true)) != nil,
                  // The app can start behind the lock screen, for a message.
                  (try? SmallPicture.jpeg(image,2600).write(to:file,options:[.atomic,.completeFileProtectionUntilFirstUserAuthentication])) != nil else { return nil }
            var values = URLResourceValues()
            values.isExcludedFromBackup = true
            try? file.setResourceValues(values)
            return "photo " + UUID().uuidString
        }.value
    }

    @MainActor static func forgetPhoto() {
        known = nil
        try? FileManager.default.removeItem(at:file)
    }
}

/// Fills its place behind the messages. Nothing where the usual background belongs.
struct OwnBackground<Usual: View>: View {
    @ViewBuilder let usual: () -> Usual
    @AppStorage(ChatBackground.key) private var choice = ""
    @AppStorage(ChatBackground.blur) private var blurred = false
    @Environment(\.colorScheme) private var scheme
    @Environment(\.redactionReasons) private var hidden

    var body: some View {
        // The photo is left out of a screenshot with hidden messages.
        if !hidden.contains(.placeholder), let photo = ChatBackground.photo(choice,blurred:blurred) {
            GeometryReader { space in
                Image(uiImage:photo).resizable().scaledToFill().frame(width:space.size.width,height:space.size.height).clipped()
                    // By night a bright photo would outshine the messages.
                    .overlay { if scheme == .dark { Color.black.opacity(0.45) } }
            }.accessibilityHidden(true).allowsHitTesting(false)
        } else if let tone = ChatBackground.tone(choice) {
            LinearGradient(colors:tone.colors(scheme),startPoint:.topLeading,endPoint:.bottomTrailing).overlay { ChatPattern() }
        } else { usual().overlay { ChatPattern() } }
    }
}

/// Words that stand on the background itself get a ground of their own on a photo.
struct ReadableOnPhoto: ViewModifier {
    @AppStorage(ChatBackground.key) private var choice = ""
    func body(content: Content) -> some View {
        if ChatBackground.isPhoto(choice) {
            content.fixedSize(horizontal:false,vertical:true).padding(12).background(.regularMaterial,in:RoundedRectangle(cornerRadius:18)).padding(.horizontal,24)
        } else { content }
    }
}

/// The system picks the color of a title by the messages far below it, also where a bar lies between them: white on white over a dark photo.
struct TitleOnBar: ViewModifier {
    let bar: Bool
    /// That of the page.
    let scheme: ColorScheme
    @AppStorage(ChatBackground.key) private var choice = ""
    func body(content: Content) -> some View {
        content.transformEnvironment(\.colorScheme) { if bar || ChatBackground.isPhoto(choice) { $0 = scheme } }
    }
}

/// The bar above a chat: its title and the time of the iPhone would stand on the photo itself.
struct BarOnPhoto: ViewModifier {
    @AppStorage(ChatBackground.key) private var choice = ""
    func body(content: Content) -> some View {
        content.overlay(alignment:.top) {
            if ChatBackground.isPhoto(choice) {
                // Reaches from the lower end of the bar to the top of the screen.
                Color.clear.frame(height:0).background(.regularMaterial,ignoresSafeAreaEdges:.top).allowsHitTesting(false).accessibilityHidden(true)
            }
        }
    }
}

/// Two messages as they look now.
struct LookPreview: View {
    var body: some View {
        VStack(spacing:9) {
            ForEach(["in","out"],id:\.self) { direction in
                MessageBubble(item:["kind":"message", "direction":direction, "time_label":"12:30",
                                    "text":direction == "in" ? "How does this look?" : "Just right."])
            }
        }
    }
}

struct ChatBackgroundPage: View {
    @AppStorage(ChatBackground.key) private var choice = ""
    @AppStorage(ChatBackground.blur) private var blurred = false
    @AppStorage(ChatLook.pattern) private var pattern = true
    @Environment(\.colorScheme) private var scheme
    @State private var picked: PhotosPickerItem?
    @State private var problem = false

    private var photo: Bool { ChatBackground.isPhoto(choice) }

    var body: some View {
        List {
            Section {
                LookPreview().padding(12).frame(maxWidth:.infinity,minHeight:260,alignment:.bottom)
                    .background(Wallpaper(chat:true)).listRowInsets(EdgeInsets()).allowsHitTesting(false)
            } footer: { Words("Used in all your chats. Only you see it.") }
            Section {
                PhotosPicker(selection:$picked,matching:.images,preferredItemEncoding:.current) {
                    HStack {
                        Label(photo ? "Choose another photo" : "Choose a photo",systemImage:"photo").shown()
                        if picked != nil { Spacer(); ProgressView() }
                    }
                }.disabled(picked != nil).findable(photo ? "Choose another photo" : "Choose a photo")
                if photo { Toggle(words:"Blur the photo",isOn:$blurred).findable("Blur the photo") }
            }
            Section {
                LazyVGrid(columns:[GridItem(.adaptive(minimum:68),spacing:12)],spacing:14) {
                    ForEach(ChatBackground.tones) { tone in swatch(tone) }
                }.padding(.vertical,6).findable("Colors")
                if !photo { Toggle(words:"Wallpaper pattern",isOn:$pattern).findable("Wallpaper pattern") }
            } header: { Words("Colors") }
        }
        .leadsToRow()
        .screen("Chat background").navigationBarTitleDisplayMode(.inline)
        .task(id:picked) {
            guard let picked else { return }
            let media = try? await picked.loadTransferable(type:ImportedMedia.self)
            guard !Task.isCancelled else { return }
            if let media, let kept = await ChatBackground.keep(media.pending.url) { choice = kept } else { problem = true }
            self.picked = nil
        }
        .alert("Couldn’t open this photo. Choose another one.",isPresented:$problem) { Button("OK",role:.cancel) {} }
    }

    private func swatch(_ tone: ChatBackground.Tone) -> some View {
        let value = tone.id == ChatBackground.usual.id ? "" : tone.id
        return Button {
            choice = value
            ChatBackground.forgetPhoto()
        } label: {
            VStack(spacing:5) {
                RoundedRectangle(cornerRadius:12).fill(LinearGradient(colors:tone.colors(scheme),startPoint:.topLeading,endPoint:.bottomTrailing)).frame(height:68)
                    .overlay { RoundedRectangle(cornerRadius:12).strokeBorder(choice == value ? AnyShapeStyle(.tint) : AnyShapeStyle(Color.primary.opacity(0.12)),lineWidth:choice == value ? 3 : 1) }
                    .overlay { if choice == value { Image(systemName:"checkmark").shown().bold().foregroundStyle(.tint) } }
                Words(tone.name).font(.caption).foregroundStyle(Color.primary).lineLimit(1).minimumScaleFactor(0.7)
            }
        }.buttonStyle(.plain).disabled(picked != nil).accessibilityAddTraits(choice == value ? .isSelected : [])
    }
}

/// The way to it in Appearance, with what is chosen now.
struct ChatBackgroundRow: View {
    @AppStorage(ChatBackground.key) private var choice = ""
    var body: some View {
        NavigationLink { ChatBackgroundPage() } label: {
            LabeledContent { Words(ChatBackground.isPhoto(choice) ? "Photo" : (ChatBackground.tone(choice) ?? ChatBackground.usual).name) } label: { Words("Chat background") }
        }
    }
}
