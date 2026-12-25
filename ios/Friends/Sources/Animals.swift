import SwiftUI

/// The animals that people choose as their picture: the set every app has, `avatars/animals` of the library.
enum Animals {
    static let set = 1
    static let all: [(name: String, color: UInt32)] = [
        ("Goose",0x5a4a7a), ("Dove",0x2f6474), ("Bear",0x3f5f80), ("Cat",0x7a3f4f),
        ("Duck",0x4a6a2f), ("Panda",0x7a5a34), ("Penguin",0x2f6a8a), ("Fox",0x3f6b4f),
        ("Rabbit",0x6a4a86), ("Owl",0x4f4f86), ("Frog",0x5a5a66), ("Cow",0x6a4a6a),
        ("Dog",0x2f6a62), ("Pig",0x4a5a7a), ("Hedgehog",0x864a46), ("Otter",0x38607a),
        ("Sloth",0x5a6a3a), ("Raccoon",0x6a5a2a), ("Koala",0x7a3f66), ("Chicken",0x3a6a4a),
        ("Seal",0x4a4a6a), ("Turtle",0x80463a), ("Capybara",0x2f5a7a), ("Sheep",0x5f5a4a),
    ]

    /// Nil for any other picture, and for an animal that this version doesn’t have.
    static func index(_ avatar: JSON) -> Int? {
        guard avatar.text("kind") == "animal", avatar["set"] as? Int == set, let index = avatar["index"] as? Int, all.indices.contains(index) else { return nil }
        return index
    }
}

struct AnimalPicture: View {
    let index: Int
    let size: CGFloat

    var body: some View {
        Image("Animal\(Animals.set)-\(index)").resizable().scaledToFit().frame(width:size * 0.8,height:size * 0.8)
            .frame(width:size,height:size).background(Color(uiColor:UIColor(rgb:Animals.all[index].color)).opacity(0.25),in:Circle())
            .background(Color(uiColor:.systemBackground),in:Circle())
    }
}

struct AnimalChooser: View {
    let selected: Int?
    @EnvironmentObject private var core: Friends
    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var phase
    @State private var query = ""
    @State private var busy = false
    @State private var failed = false

    var body: some View {
        let shown = Animals.all.indices.filter { PickMatch.matches(query,Animals.all[$0].name) }
        NavigationStack {
            ScrollView {
                if failed { Words("Couldn’t update your profile photo.").foregroundStyle(.red).padding(.top,8) }
                LazyVGrid(columns:[GridItem(.adaptive(minimum:72),spacing:12)],spacing:12) {
                    ForEach(shown,id:\.self) { index in
                        Button { choose(index) } label: {
                            AnimalPicture(index:index,size:68).padding(3)
                                .overlay { if selected == index { Circle().stroke(.tint,lineWidth:2.5) } }
                        }
                        .buttonStyle(.plain).accessibilityLabel(Animals.all[index].name)
                        .accessibilityAddTraits(selected == index ? .isSelected : [])
                    }
                }.padding(16)
                if shown.isEmpty { NothingFound() }
            }
            .disabled(busy || !core.ready)
            .searchable(text:$query,placement:.navigationBarDrawer(displayMode:.always))
            .screen("Choose animal").navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement:.cancellationAction) { Button(words:"Cancel") { dismiss() } } }
        }
        .overlay { if phase != .active { Color(uiColor:.systemBackground).ignoresSafeArea() } }
    }

    private func choose(_ index: Int) {
        busy = true
        failed = false
        core.call("set_picture",["picture":["kind":"animal","set":Animals.set,"index":index]],showResultMessage:false,failure:{ _ in
            busy = false
            failed = true
        }) { _ in busy = false; dismiss() }
    }
}
