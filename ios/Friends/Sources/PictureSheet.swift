import PhotosUI
import SwiftUI

private struct IconColor: Identifiable, Equatable {
    let id: String
    let rgb: UInt32
    var color: UIColor { UIColor(rgb:rgb) }
    static let all = [IconColor(id:"Blue",rgb:0x2F74B5), IconColor(id:"Teal",rgb:0x1E786A), IconColor(id:"Green",rgb:0x3F8440),
                      IconColor(id:"Orange",rgb:0xB8601A), IconColor(id:"Red",rgb:0xC04343), IconColor(id:"Pink",rgb:0xA8447F),
                      IconColor(id:"Purple",rgb:0x764F9D), IconColor(id:"Gray",rgb:0x5D6773)]
}

private struct PictureIcon: Identifiable, Equatable {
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
                Image(systemName:"camera.fill").shown().font(.system(size:size * 0.12)).foregroundStyle(.white)
                    .frame(width:size * 0.27,height:size * 0.27).background(Color.accentColor,in:Circle())
                    .overlay(Circle().stroke(Color(uiColor:.secondarySystemGroupedBackground),lineWidth:2))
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
}

/// Where a folder or a group gets another picture. Nothing changes before the person chooses to use what they see.
struct PictureSheet<Picture: View>: View {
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
    @State private var generating = false
    @State private var choice: Choice?
    @State private var color = IconColor.all[0]
    @State private var picked: PhotosPickerItem?
    @State private var saving = false
    @State private var problem: String?

    init(name: String, own: Bool, picture: @escaping (CGFloat) -> Picture, save: @escaping (ProfilePhoto?, @escaping (Bool) -> Void) -> Void) {
        self.own = own
        self.picture = picture
        self.save = save
        _maker = StateObject(wrappedValue:PictureMaker(name))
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
                            Label("Generate a picture",systemImage:"wand.and.stars").shown()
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
            .navigationDestination(isPresented:$generating) { GeneratePicture(maker:maker,saving:saving,notSaved:problem) { use($0) } }
        }
        // What is being made, or was just paid for, isn’t lost by a careless swipe.
        .interactiveDismissDisabled(saving || (generating && (maker.busy || maker.made != nil)))
        .overlay { if phase != .active { Color(uiColor:.systemBackground).ignoresSafeArea() } }
    }
}

private struct GeneratePicture: View {
    @ObservedObject var maker: PictureMaker
    let saving: Bool
    let notSaved: String?
    let use: (ProfilePhoto) -> Void
    @EnvironmentObject private var core: Friends
    @ObservedObject private var list = PictureModels.all
    @ObservedObject private var translation = Translation.shared
    /// For pictures only.
    @AppStorage("pictureModel") private var last = ""
    @State private var asking = false
    @State private var typed = ""
    @State private var keyProblem = false
    @FocusState private var writing: Bool

    private var model: String { list.chosen(last) }
    private var key: String { translation.key.nonempty ?? core.assistant.key.trimmingCharacters(in:.whitespacesAndNewlines) }

    private func make() {
        writing = false
        if key.isEmpty { asking = true } else { maker.start(model,key:key) }
    }

    private func keep() {
        let next = typed.trimmingCharacters(in:.whitespacesAndNewlines)
        typed = ""
        if translation.keep(next) { maker.start(model,key:next) } else { keyProblem = true }
    }

    var body: some View {
        let option = list.models?.first { $0.id == model }
        let ready = !maker.words.trimmingCharacters(in:.whitespacesAndNewlines).isEmpty && !saving
        List {
            if maker.made != nil || maker.busy {
                Section {
                    VStack(spacing:10) {
                        ZStack {
                            Circle().fill(Color(uiColor:.tertiarySystemFill))
                            if let image = maker.made?.photo.image {
                                Image(uiImage:image).resizable().scaledToFill().clipShape(Circle()).opacity(maker.busy ? 0.35 : 1)
                                    .accessibilityLabel("The generated picture")
                            }
                            if maker.busy { ProgressView().controlSize(.large) }
                        }.frame(width:180,height:180)
                        if maker.busy { Words("This can take a minute or two.").font(.subheadline).foregroundStyle(.secondary) }
                        else if let cost = maker.made?.cost, !cost.isEmpty {
                            Text(verbatim:"This picture cost \(cost).").shown().font(.subheadline).foregroundStyle(.secondary)
                        }
                    }.frame(maxWidth:.infinity).listRowBackground(Color.clear)
                }
            }
            Section {
                TextField("Describe the picture",text:$maker.words,axis:.vertical).lineLimit(1...5).focused($writing)
                    .onChange(of:maker.words) { _,text in if text.unicodeScalars.count > 400 { maker.words = text.cut(400) } }
            } header: { Words("Describe the picture") } footer: { Words("OpenRouter and the company behind the model get this description. We ask them not to keep it.") }
                .disabled(maker.busy || saving)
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
                }
            }.disabled(maker.busy || saving)
            Section {
                if maker.busy { Button(words:"Stop",role:.destructive) { maker.stop() } }
                else if let made = maker.made {
                    if saving { ProgressView().frame(maxWidth:.infinity) } else { Button(words:"Use") { use(made.photo) }.bold() }
                    Button(words:"Try again",action:make).disabled(!ready)
                } else { Button(words:"Generate",action:make).bold().disabled(!ready) }
            } footer: {
                VStack(alignment:.leading,spacing:6) {
                    if let problem = notSaved ?? maker.problem?.words { Text(problem).shown().foregroundStyle(.red) }
                    if maker.stopped { Words("Stopped. OpenRouter may still charge for it.") }
                    if maker.problem?.key == true { Button(words:"Enter another key") { asking = true }.font(.footnote) }
                }
            }
        }
        .screen("Generate a picture").navigationBarTitleDisplayMode(.inline)
        .navigationBarBackButtonHidden(maker.busy || saving)
        .scrollDismissesKeyboard(.interactively)
        .task {
            if translation.key.isEmpty { translation.readKey() }
            await list.load()
        }
        .alert("OpenRouter key",isPresented:$asking) {
            SecureField("OpenRouter key",text:$typed)
            Button("Cancel",role:.cancel) { typed = "" }
            Button("Save",action:keep).disabled(!Translation.valid(typed.trimmingCharacters(in:.whitespacesAndNewlines)))
        } message: { Text("Create a key at openrouter.ai/keys. It’s saved only on this device. Translations and pictures you generate use its credit.") }
        .alert("Couldn’t save the key. Try again.",isPresented:$keyProblem) { Button("OK") {} }
    }
}
