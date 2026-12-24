import SwiftUI

struct GalleryStage: View {
    @ObservedObject var video: CallVideo
    @ObservedObject var player: GalleryPlayer
    var clean = false
    @Environment(\.accessibilityReduceMotion) private var reduced
    @State private var picking = false

    private var layout: VideoGallery.Layout { video.gallery.layout }
    private var focused: Bool { video.gallery.presenter != nil }

    var body: some View {
        VStack(spacing:5) {
            if !clean {
                HStack(spacing:12) {
                    menu
                    if focused {
                        Button { video.layout(.grid) } label: {
                            Label("Grid",systemImage:"square.grid.2x2.fill").shown()
                        }.accessibilityHint("Keep cameras and screens side by side")
                    } else if layout == .grid {
                        Button("Auto") { video.layout(.automatic) }
                            .accessibilityHint("Focus a single shared screen automatically")
                    }
                    Spacer(minLength:0)
                    if let camera = video.camera {
                        LocalCamera(session:camera).frame(width:32,height:40)
                            .clipShape(RoundedRectangle(cornerRadius:7))
                            .accessibilityLabel("Your camera")
                    }
                    Button { video.hide() } label: {
                        Image(systemName:"eye.slash.fill").shown().frame(width:38,height:40)
                    }.accessibilityLabel("Hide group video")
                }
                .font(.subheadline.weight(.semibold))
                .padding(.leading,12).padding(.trailing,4)
                .foregroundStyle(.white)
                .buttonStyle(.plain)
            }
            GeometryReader { geometry in
                let size = geometry.size
                let count = player.tiles.count
                let columns = count == 1 || (count == 2 && size.height > size.width) ? 1 : 2
                let rows = max(1,(count + columns - 1) / columns)
                let width = max(1,(size.width - CGFloat(columns - 1)*4)/CGFloat(columns))
                let height = max(1,(size.height - CGFloat(rows - 1)*4)/CGFloat(rows))
                ZStack(alignment:.topLeading) {
                    ForEach(Array(player.tiles.enumerated()),id:\.element.id) { index,tile in
                        let wide = count == 3 && index == 2
                        let pin = layout != .pin(tile.id)
                        GalleryCell(tile:tile, pin:pin, clean:clean) {
                            video.layout(pin ? .pin(tile.id) : .grid)
                        }
                        .frame(width:wide ? size.width : width,height:height)
                        .offset(x:CGFloat(index % columns)*(width + 4),y:CGFloat(index / columns)*(height + 4))
                        .transition(.identity)
                    }
                }
                .animation(reduced ? nil : .snappy(duration:0.24), value:layout)
            }
        }
        .padding(clean ? 0 : 4)
        .background(clean ? Color.black : Color(uiColor:UIColor(rgb:0x101c2d)))
    }

    private var pinned: String {
        if case .pin(let id) = layout { return id }
        return ""
    }

    private var menu: some View {
        Menu {
            Button { video.layout(.automatic) } label: {
                Label("Automatic",systemImage:layout == .automatic ? "checkmark" : "sparkles.rectangle.stack").shown()
            }
            Button { video.layout(.grid) } label: {
                Label("Grid",systemImage:layout == .grid ? "checkmark" : "square.grid.2x2").shown()
            }
            if PickSearch.needed(video.gallery.catalog.count) {
                Button { picking = true } label: { Label("Pin video…",systemImage:pinned.isEmpty ? "pin" : "checkmark").shown() }
            } else { Section("Pin video") {
                ForEach(video.gallery.catalog) { source in
                    Button { video.layout(.pin(source.id)) } label: {
                        Label(source.label,systemImage:layout == .pin(source.id) ? "checkmark"
                              : source.kind == .screen ? "rectangle.on.rectangle" : "video")
                    }
                }
            } }
        } label: {
            HStack(spacing:5) {
                switch layout {
                case .automatic: Label("Automatic",systemImage:focused ? "rectangle.on.rectangle" : "square.grid.2x2.fill").shown()
                case .grid: Label("Grid",systemImage:"square.grid.2x2.fill").shown()
                case .pin: Label("Pinned",systemImage:"pin.fill").shown()
                }
                Image(systemName:"chevron.down").shown().font(.caption.bold())
            }.lineLimit(1).minimumScaleFactor(0.8).frame(height:40)
        }
        .accessibilityHint("Choose a layout or pin a participant")
        .coveredSheet(isPresented:$picking) {
            VideoPicker(sources:video.gallery.catalog,chosen:pinned) { video.layout(.pin($0.id)) }
        }
    }
}

private struct GalleryCell: View {
    @ObservedObject var tile: GalleryTile
    let pin: Bool
    let clean: Bool
    let action: () -> Void

    var body: some View {
        Button(action:action) {
            VStack(spacing:0) {
                Color.black.overlay {
                    if let image = tile.image {
                        Image(decorative:image,scale:1).resizable().scaledToFit()
                    } else {
                        Image(systemName:"video").shown().foregroundStyle(.white.opacity(0.65))
                    }
                }
                if !clean {
                    HStack(spacing:5) {
                        Image(systemName:tile.source.kind == .screen ? "rectangle.on.rectangle" : "video.fill").shown()
                        Text(verbatim:tile.source.name).lineLimit(1).truncationMode(.middle)
                        Spacer(minLength:0)
                        Image(systemName:pin ? "pin" : "pin.slash.fill").shown().opacity(0.85)
                    }
                    .font(.caption.weight(.medium)).foregroundStyle(.white)
                    .padding(.horizontal,8).frame(height:26).background(.white.opacity(0.08))
                }
            }
            .clipShape(RoundedRectangle(cornerRadius:clean ? 0 : 12))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(Text(verbatim:tile.source.label))
        .accessibilityValue(tile.image == nil ? "Waiting for video" : "Live")
        .accessibilityHint(pin ? "Pin this video" : "Return to grid")
    }
}
