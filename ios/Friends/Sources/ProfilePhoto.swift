import ImageIO
import PhotosUI
import SwiftUI
import UniformTypeIdentifiers

struct ProfilePhoto: Identifiable {
    let id = UUID()
    let jpeg: Data

    var image: UIImage? { UIImage(data: jpeg) }

    nonisolated static func prepare(_ data: Data) -> ProfilePhoto? {
        guard data.count <= 40 * 1024 * 1024,
              let source = CGImageSourceCreateWithData(data as CFData, nil),
              let decoded = CGImageSourceCreateThumbnailAtIndex(source, 0, [
                  kCGImageSourceCreateThumbnailFromImageAlways: true,
                  kCGImageSourceCreateThumbnailWithTransform: true,
                  kCGImageSourceThumbnailMaxPixelSize: 1536
              ] as CFDictionary) else { return nil }
        let side = min(decoded.width, decoded.height)
        let rect = CGRect(x: (decoded.width - side) / 2, y: (decoded.height - side) / 2, width: side, height: side)
        guard let square = decoded.cropping(to: rect),
              let context = CGContext(data: nil, width: 256, height: 256, bitsPerComponent: 8, bytesPerRow: 0,
                                       space: CGColorSpace(name: CGColorSpace.sRGB)!,
                                       bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue) else { return nil }
        let bounds = CGRect(x: 0, y: 0, width: 256, height: 256)
        context.setFillColor(CGColor(gray: 1, alpha: 1))
        context.fill(bounds)
        context.interpolationQuality = .high
        context.draw(square, in: bounds)
        guard let image = context.makeImage() else { return nil }
        for quality in [0.82, 0.70, 0.58] {
            let output = NSMutableData()
            guard let writer = CGImageDestinationCreateWithData(output, UTType.jpeg.identifier as CFString, 1, nil) else { return nil }
            CGImageDestinationAddImage(writer, image, [
                kCGImageDestinationLossyCompressionQuality: quality,
                kCGImagePropertyJFIFDictionary: [kCGImagePropertyJFIFIsProgressive: false],
            ] as CFDictionary)
            if CGImageDestinationFinalize(writer), let jpeg = imageOnly(output as Data), jpeg.count <= 48 * 1024 {
                return ProfilePhoto(jpeg: jpeg)
            }
        }
        return nil
    }

    // ImageIO adds EXIF and Photoshop segments even when encoding a new CGImage.
    // Keep only the JPEG tables, picture header and compressed scan.
    private nonisolated static func imageOnly(_ encoded: Data) -> Data? {
        let bytes = [UInt8](encoded)
        guard bytes.count > 4, bytes[0...1].elementsEqual([0xff, 0xd8]) else { return nil }
        var image = Data(bytes[0...1])
        var index = 2
        while index + 4 <= bytes.count {
            guard bytes[index] == 0xff else { return nil }
            let marker = bytes[index + 1]
            let length = Int(bytes[index + 2]) * 256 + Int(bytes[index + 3])
            let end = index + 2 + length
            guard length >= 2, end <= bytes.count else { return nil }
            if marker == 0xda {
                image.append(contentsOf: bytes[index...])
                return image
            }
            if !(0xe0...0xef).contains(marker), marker != 0xfe {
                image.append(contentsOf: bytes[index..<end])
            }
            index = end
        }
        return nil
    }
}

struct ProfileAvatar: View {
    let avatar: JSON
    @State private var image: UIImage?

    var body: some View {
        Group {
            if let image {
                Image(uiImage: image).resizable().scaledToFill()
            } else if let animal = Animals.index(avatar) {
                AnimalPicture(index: animal, size: 86)
            } else {
                let color = UInt32(avatar.text("color").dropFirst(), radix: 16) ?? 0x3498db
                Circle().fill(Color(uiColor: UIColor(rgb: color)).gradient)
                    .overlay(Text(avatar.text("initials")).font(.largeTitle.bold()).foregroundStyle(.white))
            }
        }
        .frame(width: 86, height: 86)
        .clipShape(Circle())
        .accessibilityHidden(true)
        .task(id: pictureFile) {
            image = nil
            guard let file = pictureFile else { return }
            let bytes = await Task.detached(priority: .utility) {
                guard PrivateMedia.inspect(file, below: Self.pictures) == .photo,
                      let size = try? file.resourceValues(forKeys: [.fileSizeKey]).fileSize,
                      size <= 48 * 1024 else { return nil as Data? }
                return try? Data(contentsOf: file)
            }.value
            if !Task.isCancelled, let bytes { image = UIImage(data: bytes) }
        }
    }

    private nonisolated static var pictures: URL { PrivateMedia.root.appendingPathComponent("pictures", isDirectory: true) }

    private var pictureFile: URL? {
        guard avatar.text("kind") == "image" else { return nil }
        let name = (avatar.text("path") as NSString).lastPathComponent
        guard name.range(of: #"^[0-9a-f]{64}\.jpg$"#, options: .regularExpression) != nil else { return nil }
        return Self.pictures.appendingPathComponent(name)
    }
}

struct ProfilePhotoPicker: View {
    @EnvironmentObject private var core: Friends
    let avatar: JSON
    let account: String
    /// Also asked by the button below the picture.
    @Binding var ask: Bool
    @State private var selection: PhotosPickerItem?
    @State private var pending: ProfilePhoto?
    @State private var photoAccount = ""
    @State private var busy = false
    @State private var choosing = false
    @State private var animals = false
    @State private var camera = false
    /// Offered only with the set this app has.
    private var offersAnimals: Bool { core.profile.object("picture")["animal_set"] as? Int == Animals.set }

    var body: some View {
        VStack(spacing: 6) {
            RoundPicture(path:avatar.text("kind") == "image" ? avatar.text("path") : "",name:core.profile.object("name").text("value"),size:86,
                         change:busy || !core.ready || account.isEmpty ? nil : { ask = true }) { ProfileAvatar(avatar: avatar) }
            if busy { ProgressView() }
        }
        .padding(.vertical, 8)
        .alert("Change picture",isPresented:$ask) {
            if UIImagePickerController.isSourceTypeAvailable(.camera) { Button("Take a photo") { camera = true } }
            Button("Choose a photo") { choosing = true }
            if offersAnimals { Button("Choose an animal") { animals = true } }
            Button("Cancel",role:.cancel) {}
        }
        .coveredFull(isPresented:$camera) {
            CameraPage(videos:false) { shot in
                camera = false
                if let shot { prepare(shot) }
            }.ignoresSafeArea().screenMark("Camera")
        }
        .coveredSheet(isPresented:$animals) { AnimalChooser(selected:Animals.index(avatar)) }
        .photosPicker(isPresented:$choosing,selection:$selection,matching:.images)
        .onChange(of: account) {
            pending = nil
            selection = nil
            busy = false
        }
        .task(id: selection) {
            guard let selected = selection else { return }
            let owner = account
            busy = true
            defer {
                if selection == selected {
                    selection = nil
                    busy = false
                }
            }
            guard let data = try? await selected.loadTransferable(type: Data.self) else {
                if !Task.isCancelled { core.notice = "Couldn’t open that image." }
                return
            }
            let photo = await Task.detached(priority: .userInitiated) { ProfilePhoto.prepare(data) }.value
            guard !Task.isCancelled, selection == selected,
                  owner == core.profile.object("id").text("friends_id") else { return }
            if let photo {
                photoAccount = owner
                pending = photo
            } else {
                core.notice = "Couldn’t prepare that photo. Choose a different image."
            }
        }
        .coveredSheet(item: $pending) { photo in
            NavigationStack {
                VStack(spacing: 20) {
                    if let image = photo.image {
                        Image(uiImage: image).resizable().scaledToFit().clipShape(Circle())
                            .frame(maxWidth: 240).accessibilityLabel("Profile photo preview")
                    }
                    Button(words:"Use photo") { upload(photo) }.buttonStyle(.borderedProminent).disabled(busy)
                    if busy { ProgressView() }
                }
                .padding(24)
                .screen("Profile photo")
                .navigationBarTitleDisplayMode(.inline)
                .toolbar { ToolbarItem(placement: .cancellationAction) { Button(words:"Cancel") { pending = nil }.disabled(busy) } }
                .interactiveDismissDisabled(busy)
            }
        }
    }

    private func prepare(_ shot: PendingMedia) {
        let owner = account
        busy = true
        Task {
            let photo = await Task.detached(priority:.userInitiated) { (try? Data(contentsOf:shot.url)).flatMap { ProfilePhoto.prepare($0) } }.value
            guard owner == account else { return }
            busy = false
            // The camera has to be gone before the next page can open.
            await ScreenCover.settled()
            guard owner == account else { return }
            if let photo {
                photoAccount = owner
                pending = photo
            } else {
                core.notice = "Couldn’t prepare that photo. Choose a different image."
            }
        }
    }

    private func upload(_ photo: ProfilePhoto) {
        guard !busy, core.ready, photoAccount == core.profile.object("id").text("friends_id") else { return }
        busy = true
        let fields: JSON = ["picture": ["kind": "image", "data_base64": photo.jpeg.base64EncodedString()]]
        core.call("set_picture", fields, failure: {
            busy = false
            pending = nil
            core.notice = $0.text("message").nonempty ?? "Couldn’t update your profile photo."
        }, done: { _ in
            busy = false
            pending = nil
        })
    }
}
