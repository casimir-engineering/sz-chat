import PhotosUI
import SwiftUI

struct IconColor: Identifiable, Equatable {
    let id: String
    let rgb: UInt32
    var color: UIColor { UIColor(rgb:rgb) }
    static let all = [IconColor(id:"Blue",rgb:0x2F74B5), IconColor(id:"Teal",rgb:0x1E786A), IconColor(id:"Green",rgb:0x3F8440),
                      IconColor(id:"Orange",rgb:0xB8601A), IconColor(id:"Red",rgb:0xC04343), IconColor(id:"Pink",rgb:0xA8447F),
                      IconColor(id:"Purple",rgb:0x764F9D), IconColor(id:"Gray",rgb:0x5D6773)]
}

struct PictureIcon: Identifiable, Equatable {
    /// What screen readers say.
    let id: String
    let symbol: String
    static let all = [("Work","briefcase.fill"),("Office","building.2.fill"),("Home","house.fill"),("Family","figure.2.and.child.holdinghands"),
        ("Person","person.fill"),("Smile","face.smiling"),("Heart","heart.fill"),("Star","star.fill"),("Gift","gift.fill"),("Food","fork.knife"),
        ("Shopping","cart.fill"),("Money","banknote.fill"),("Bank card","creditcard.fill"),("Travel","airplane"),("Car","car.fill"),
        ("Delivery","shippingbox.fill"),("Place","mappin.and.ellipse"),("Map","map.fill"),("World","globe"),("Mountains","mountain.2.fill"),
        ("Sun","sun.max.fill"),("School","graduationcap.fill"),("Notes","note.text"),("Tasks","checklist"),("Calendar","calendar"),
        ("Clock","clock.fill"),("Health","cross.case.fill"),("Pets","pawprint.fill"),("Sport","figure.run"),("Games","gamecontroller.fill"),
        ("Music","music.note"),("Theater","theatermasks.fill"),("Camera","camera.fill"),("Art","paintpalette.fill"),
        ("Tools","wrench.and.screwdriver.fill"),("Gear","gearshape.fill"),("Computer","desktopcomputer"),("Robot","cpu.fill"),
        ("Ideas","lightbulb.fill"),("Charts","chart.bar.fill"),("News","newspaper.fill"),("Mail","envelope.fill"),("Phone","phone.fill"),
        ("Lock","lock.fill"),("Key","key.fill"),("Fire","flame.fill"),("Energy","bolt.fill"),("Flag","flag.fill")]
        .map { PictureIcon(id:$0.0,symbol:$0.1) }

    /// An ordinary picture: every device shows it without knowing about icons.
    func photo(on color: IconColor) -> ProfilePhoto? {
        guard let symbol = UIImage(systemName:symbol,withConfiguration:UIImage.SymbolConfiguration(pointSize:128))?
            .withTintColor(.white,renderingMode:.alwaysOriginal) else { return nil }
        let format = UIGraphicsImageRendererFormat()
        format.scale = 1
        format.opaque = true
        format.preferredRange = .standard
        let image = UIGraphicsImageRenderer(size:CGSize(width:256,height:256),format:format).image { context in
            color.color.setFill()
            context.fill(CGRect(x:0,y:0,width:256,height:256))
            // Not every icon is square.
            let share = 128 / max(symbol.size.width,symbol.size.height)
            let size = CGSize(width:symbol.size.width * share,height:symbol.size.height * share)
            symbol.draw(in:CGRect(x:128 - size.width / 2,y:128 - size.height / 2,width:size.width,height:size.height))
        }
        return image.pngData().flatMap(ProfilePhoto.prepare)
    }
}

private struct IconFace: View {
    let icon: PictureIcon
    let color: IconColor
    let size: CGFloat
    var body: some View {
        Image(systemName:icon.symbol).resizable().scaledToFit().shown().frame(width:size / 2,height:size / 2).foregroundStyle(.white)
            .frame(width:size,height:size).background(Color(uiColor:color.color),in:Circle())
    }
}

/// A picture with the sign that a tap changes it.
struct ChangeablePicture<Picture: View>: View {
    let size: CGFloat
    let change: () -> Void
    @ViewBuilder let picture: Picture

    var body: some View {
        Button(action:change) {
            picture.overlay(alignment:.bottomTrailing) {
                ChangeSign(size:size)
            }.contentShape(Circle())
        }.buttonStyle(.borderless).accessibilityLabel("Change picture")
    }
}

/// A picture that is being generated, or was and isn’t used yet. It stays until the sheet closes.
@MainActor private final class PictureMaker: ObservableObject {
    @Published var words: String
    @Published private(set) var made: PictureModels.Made?
    @Published private(set) var busy = false
    @Published private(set) var stopped = false
    @Published private(set) var problem: PictureModels.Failure?
    private var work: Task<Void,Never>?

    init(_ name: String) { words = name.cut(80) }
    deinit { work?.cancel() }

    func start(_ model: String, key: String) {
        guard !busy else { return }
        busy = true
        stopped = false
        problem = nil
        let words = words.trimmingCharacters(in:.whitespacesAndNewlines)
        work = Task { [weak self] in
            var next: PictureModels.Made?
            var failure: PictureModels.Failure?
            do { next = try await PictureModels.all.make(words,model:model,key:key) }
            catch { failure = error as? PictureModels.Failure ?? .silent }
            guard !Task.isCancelled, let self else { return }
            busy = false
            if let next { made = next } else { problem = failure }
        }
    }

    func stop() {
        work?.cancel()
        busy = false
        stopped = true
    }

    /// The other way is tried now.
    func quiet() { problem = nil; stopped = false }
}

/// Where a folder or a group gets another picture. Nothing changes before the person chooses to use what they see.
struct PictureSheet<Picture: View>: View {
    let place: PictureUse
    /// There is one to remove.
    let own: Bool
    let picture: (CGFloat) -> Picture
    /// Without a photo the picture goes. Answers whether it worked.
    let save: (ProfilePhoto?, @escaping (Bool) -> Void) -> Void

    private enum Choice: Equatable {
        case photo(ProfilePhoto), icon(PictureIcon)
        static func == (a: Choice, b: Choice) -> Bool {
            switch (a,b) {
            case (.photo(let a),.photo(let b)): a.id == b.id
            case (.icon(let a),.icon(let b)): a == b
            default: false
            }
        }
    }
    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var phase
    @StateObject private var maker: PictureMaker
    @StateObject private var finder: PictureFinder
    @State private var generating = false
    @State private var choice: Choice?
    @State private var color = IconColor.all[0]
    @State private var picked: PhotosPickerItem?
    @State private var saving = false
    @State private var problem: String?

    init(place: PictureUse, own: Bool, picture: @escaping (CGFloat) -> Picture, save: @escaping (ProfilePhoto?, @escaping (Bool) -> Void) -> Void) {
        self.place = place
        self.own = own
        self.picture = picture
        self.save = save
        _maker = StateObject(wrappedValue:PictureMaker(place.name))
        _finder = StateObject(wrappedValue:PictureFinder(place))
    }

    private func use(_ photo: ProfilePhoto?) {
        guard !saving else { return }
        saving = true
        problem = nil
        save(photo) { saved in
            saving = false
            if saved { dismiss() } else { problem = "Couldn’t change the picture. Try again." }
        }
    }

    private func use() {
        switch choice {
        case .photo(let photo): use(photo)
        case .icon(let icon): if let photo = icon.photo(on:color) { use(photo) }
        case nil: break
        }
    }

    @ViewBuilder private var face: some View {
        switch choice {
        case .photo(let photo): if let image = photo.image { Image(uiImage:image).resizable().scaledToFill().frame(width:72,height:72).clipShape(Circle()) }
        case .icon(let icon): IconFace(icon:icon,color:color,size:72)
        case nil: picture(72)
        }
    }

    var body: some View {
        NavigationStack {
            List {
                Section {
                    face.accessibilityHidden(true).frame(maxWidth:.infinity).listRowBackground(Color.clear)
                    if let problem { Text(problem).shown().foregroundStyle(.red) }
                }
                Section {
                    PhotosPicker(selection:$picked,matching:.images) { Label("Choose photo",systemImage:"photo").shown() }
                    Button { problem = nil; generating = true } label: {
                        HStack {
                            Label("Find or generate a picture",systemImage:"wand.and.stars").shown()
                            Spacer()
                            Image(systemName:"chevron.right").shown().font(.caption.bold()).foregroundStyle(.tertiary)
                        }
                    }
                    if own { Button(role:.destructive) { use(nil) } label: { Label("Remove picture",systemImage:"trash").shown().foregroundStyle(.red) } }
                }
                Section(words:"Icons") {
                    HStack(spacing:0) {
                        ForEach(IconColor.all) { each in
                            Button { color = each } label: {
                                Circle().fill(Color(uiColor:each.color)).frame(width:30,height:30)
                                    .overlay { if each == color { Image(systemName:"checkmark").shown().font(.footnote.bold()).foregroundStyle(.white) } }
                                    .frame(maxWidth:.infinity,minHeight:48).contentShape(Rectangle())
                            }.accessibilityLabel(each.id).accessibilityAddTraits(each == color ? .isSelected : [])
                        }
                    }
                    LazyVGrid(columns:[GridItem(.adaptive(minimum:48),spacing:6)],spacing:8) {
                        ForEach(PictureIcon.all) { icon in
                            Button { choice = .icon(icon); problem = nil } label: {
                                IconFace(icon:icon,color:color,size:46)
                                    .overlay { if choice == .icon(icon) { Circle().stroke(Color.primary,lineWidth:2.5).padding(-2) } }
                                    .frame(minWidth:48,minHeight:50).contentShape(Rectangle())
                            }.accessibilityLabel(icon.id).accessibilityAddTraits(choice == .icon(icon) ? .isSelected : [])
                        }
                    }.padding(.vertical,6)
                }.buttonStyle(.plain)
            }
            .disabled(saving)
            .screen("Change picture").navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement:.cancellationAction) { Button(words:"Cancel") { dismiss() }.disabled(saving) }
                ToolbarItem(placement:.confirmationAction) {
                    if saving { ProgressView() } else if choice != nil { Button(words:"Use",action:use) }
                }
            }
            .task(id:picked) {
                guard let item = picked else { return }
                let photo = await item.portrait()
                guard !Task.isCancelled else { return }
                picked = nil
                if let photo { choice = .photo(photo); problem = nil } else { problem = "Couldn’t open that picture. Choose another one." }
            }
            .navigationDestination(isPresented:$generating) { FindOrGenerate(place:place,maker:maker,finder:finder,saving:saving,notSaved:problem) { use($0) } }
        }
        // What is being made, or was just paid for, isn’t lost by a careless swipe.
        .interactiveDismissDisabled(saving || (generating && (maker.busy || maker.made != nil || finder.busy || finder.shown != nil)))
        .onDisappear { finder.stop() }
        .overlay { if phase != .active { Color(uiColor:.systemBackground).ignoresSafeArea() } }
    }
}

private struct FindOrGenerate: View {
    let place: PictureUse
    @ObservedObject var maker: PictureMaker
    @ObservedObject var finder: PictureFinder
    let saving: Bool
    let notSaved: String?
    let use: (ProfilePhoto) -> Void
    @EnvironmentObject private var core: Friends
    @ObservedObject private var list = PictureModels.all
    @ObservedObject private var models = RouterModels.shared
    @ObservedObject private var translation = Translation.shared
    @Environment(\.colorScheme) private var scheme
    /// For pictures only.
    @AppStorage("pictureModel") private var last = ""
    @State private var asking = false
    /// What goes on once there is a key.
    @State private var finding = false
    @State private var typed = ""
    @State private var keyProblem = false
    @FocusState private var writing: Bool

    private var model: String { list.chosen(last) }
    private var key: String { translation.key }
    private var working: Bool { maker.busy || finder.busy }

    private func find() {
        writing = false
        maker.quiet()
        if key.isEmpty { finding = true; asking = true } else { finder.start(maker.words,key:key,dark:scheme == .dark,core:core) }
    }

    private func make() {
        writing = false
        finder.quiet()
        if key.isEmpty { finding = false; asking = true } else { maker.start(model,key:key) }
    }

    private func keep() {
        let next = typed.trimmingCharacters(in:.whitespacesAndNewlines)
        typed = ""
        guard translation.keep(next) else { keyProblem = true; return }
        if finding { find() } else { make() }
    }

    /// Who gets what.
    private var note: String {
        let eyes = finder.eyes, one = models.models?.first { $0.id == eyes }
        let name = one?.name ?? String(eyes.drop { $0 != "/" }.dropFirst())
        let price = one?.look.map(PictureModels.cost).map { $0.hasPrefix("less") ? ", usually for \($0) each time" : ", usually for about \($0) each time" } ?? ""
        return "“Find” has \(name) choose a picture from the internet\(price). OpenRouter and the company behind \(name) get your description"
            + (place.name.isEmpty ? ". " : " and the name of the \(place.what). ")
            + "Bing and Openverse get only a few search words. The pictures are loaded from the websites they are on.\n\n"
            + "“Generate” makes a new picture. OpenRouter and the company behind the model above get your description.\n\n"
            + "We ask OpenRouter and these companies not to keep any of it."
    }

    @ViewBuilder private func preview(_ image: UIImage?, _ label: String) -> some View {
        HStack(spacing:24) {
            ZStack {
                Circle().fill(Color(uiColor:.tertiarySystemFill))
                if let image {
                    Image(uiImage:image).resizable().scaledToFill().clipShape(Circle()).opacity(working ? 0.35 : 1).accessibilityLabel(label)
                }
                if working { ProgressView().controlSize(.large) }
            }.frame(width:180,height:180)
            // As it will look in the list.
            if let image {
                Image(uiImage:image).resizable().scaledToFill().frame(width:42,height:42).clipShape(Circle()).opacity(working ? 0.35 : 1).accessibilityHidden(true)
            }
        }
    }

    var body: some View {
        let option = list.models?.first { $0.id == model }
        let described = !maker.words.trimmingCharacters(in:.whitespacesAndNewlines).isEmpty
        // One picture at a time: the last one that was found or made.
        let made = maker.made.flatMap { one in maker.busy || !finder.busy && finder.shown.map { one.at > $0.at } ?? true ? one : nil }
        let found = made == nil && !maker.busy ? finder.shown : nil
        let image = (made?.photo ?? found?.photo)?.image
        let problems = working ? [] : [finder.problem,maker.problem].compactMap { $0 }
        ScrollViewReader { page in
            List {
                if image != nil || working {
                    Section {
                        VStack(spacing:10) {
                            preview(image,made != nil ? "The generated picture" : "The picture that was found")
                            Group {
                                if maker.busy { Words("This can take a minute or two.") }
                                else if finder.busy { Words("Looking for a picture that fits…") }
                                else if let made { if !made.cost.isEmpty { Text(verbatim:"This picture cost \(made.cost).").shown() } }
                                else if let found {
                                    Text(verbatim:"From \(found.site)")
                                    if !finder.cost.isEmpty { Text(verbatim:"This search cost \(finder.cost).").shown() }
                                }
                            }.font(.subheadline).foregroundStyle(.secondary).multilineTextAlignment(.center)
                        }.frame(maxWidth:.infinity).listRowBackground(Color.clear)
                    }.id("picture")
                }
                Section {
                    TextField("Describe the picture",text:$maker.words,axis:.vertical).lineLimit(1...5).focused($writing)
                        .onChange(of:maker.words) { _,text in if text.unicodeScalars.count > 400 { maker.words = text.cut(400) } }
                } header: { Words("Describe the picture") }
                    .disabled(working || saving)
                Section {
                    if working { Button(words:"Stop",role:.destructive) { if maker.busy { maker.stop() } else { finder.stop() } } }
                    else {
                        if let photo = made?.photo ?? found?.photo {
                            if saving { ProgressView().frame(maxWidth:.infinity) } else { Button(words:"Use") { use(photo) }.bold() }
                        }
                        Button(words:found != nil && finder.same(maker.words) ? "Another one" : "Find",action:find).disabled(saving || !described && place.name.isEmpty)
                        Button(words:made != nil ? "Try again" : "Generate",action:make).disabled(saving || !described)
                    }
                } footer: {
                    VStack(alignment:.leading,spacing:6) {
                        if let notSaved { Text(verbatim:notSaved).shown().foregroundStyle(.red) }
                        ForEach(problems,id:\.words) { Text(verbatim:$0.words).foregroundStyle(.red) }
                        if let problem = problems.first(where:\.key) {
                            Button(words:"Enter another key") { finding = problem.words == finder.problem?.words; asking = true }.font(.footnote)
                        }
                        if found == nil, finder.problem != nil, !working, !finder.cost.isEmpty { Text(verbatim:"This search cost \(finder.cost).").shown() }
                        if (maker.stopped || finder.stopped) && !working { Words("Stopped. OpenRouter may still charge for it.") }
                    }
                }
                Section {
                    NavigationLink {
                        ModelPicker(model:Binding(get:{ model },set:{ last = $0 }),list:list)
                    } label: {
                        HStack {
                            VStack(alignment:.leading,spacing:3) {
                                Text(verbatim:option?.name ?? model).shown()
                                Text(verbatim:option?.detail.nonempty ?? "Model").shown().font(.footnote).foregroundStyle(.secondary)
                            }
                            Spacer()
                            Words("Change").foregroundStyle(.tint)
                        }
                    }.disabled(working || saving)
                } footer: { Text(verbatim:note).shown() }
            }
            .onChange(of:working) { _,now in if now { withAnimation { page.scrollTo("picture",anchor:.top) } } }
        }
        .onChange(of:problems.map(\.words)) { _,now in if let first = now.first { AccessibilityNotification.Announcement(first).post() } }
        .screen("Find or generate a picture").navigationBarTitleDisplayMode(.inline)
        .navigationBarBackButtonHidden(working || saving)
        .scrollDismissesKeyboard(.interactively)
        .task {
            if translation.key.isEmpty { translation.readKey() }
            await list.load()
        }
        .task { await finder.prepare(core) }
        .alert("OpenRouter key",isPresented:$asking) {
            SecureField("OpenRouter key",text:$typed).textContentType(.oneTimeCode)
            Button("Cancel",role:.cancel) { typed = "" }
            Button("Save",action:keep).disabled(!Translation.valid(typed.trimmingCharacters(in:.whitespacesAndNewlines)))
        } message: { Text("Create a key at openrouter.ai/keys. It’s saved only on this device. The assistant, translations and pictures you find or generate use its credit.") }
        .alert("Couldn’t save the key. Try again.",isPresented:$keyProblem) { Button("OK") {} }
    }
}
