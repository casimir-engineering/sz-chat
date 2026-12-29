import SwiftUI

private struct SolarKey: EnvironmentKey {
    static let defaultValue: Solar? = nil
}

extension EnvironmentValues {
    var solar: Solar? {
        get { self[SolarKey.self] }
        set { self[SolarKey.self] = newValue }
    }
}

extension Appearance {
    var icon: String {
        switch self {
        case .day: return "sun.max.fill"
        case .night: return "moon.stars.fill"
        case .system: return "circle.lefthalf.filled"
        case .sunset: return "sunset.fill"
        }
    }
}

struct AppearanceModifier: ViewModifier {
    @AppStorage("appearance") private var mode = Appearance.system
    @Environment(\.accessibilityReduceMotion) private var reduced
    @Environment(\.scenePhase) private var phase
    @AppStorage(ChatLook.city) private var chosen = ""
    @State private var date = Date()

    private var sun: Solar? { mode == .sunset ? Solar.at(date, city: City.chosen(chosen)) : nil }

    private var scheme: ColorScheme? {
        switch mode {
        case .system: return nil
        case .day: return .light
        case .night: return .dark
        case .sunset: return sun?.night == true ? .dark : .light
        }
    }

    static func accent(_ sun: Solar?) -> UIColor {
        if let sun { return UIColor(rgb: sun.accent) }
        return UIColor { traits in UIColor(rgb: traits.userInterfaceStyle == .dark ? 0x61a8fa : 0x168acd) }
    }

    func body(content: Content) -> some View {
        content
            .tint(Color(uiColor: Self.accent(sun)))
            .environment(\.solar, sun)
            .preferredColorScheme(scheme)
            .animation(reduced ? nil : .easeInOut(duration: 0.24), value: sun)
            .task { await ChatBackground.prepare() }
            .task(id: mode == .sunset && phase == .active) {
                guard mode == .sunset, phase == .active else { return }
                while !Task.isCancelled {
                    date = Date()
                    let wait = 60 - date.timeIntervalSince1970.truncatingRemainder(dividingBy: 60)
                    do { try await Task.sleep(for: .seconds(wait)) } catch { return }
                }
            }
    }
}

struct Wallpaper: View {
    @Environment(\.solar) private var sun
    @Environment(\.colorScheme) private var scheme
    let chat: Bool

    var body: some View {
        if chat { OwnBackground { colors } } else { colors }
    }

    @ViewBuilder private var colors: some View {
        if let sun {
            LinearGradient(colors: [Color(uiColor: UIColor(rgb: sun.top)), Color(uiColor: UIColor(rgb: sun.horizon))],
                           startPoint: .top, endPoint: .bottom)
        } else if chat {
            let colors: [UInt32] = scheme == .dark ? [0x16222f,0x0e1822] : [0xd8ebde,0xc3dfe7]
            LinearGradient(colors: colors.map { Color(uiColor: UIColor(rgb:$0)) }, startPoint: .topLeading, endPoint: .bottomTrailing)
        } else {
            Color(uiColor: .systemBackground)
        }
    }
}

struct AppearancePane: View {
    @AppStorage("appearance") private var mode = Appearance.system
    @AppStorage(ChatLook.city) private var chosen = ""
    @Environment(\.accessibilityReduceMotion) private var reduced

    var body: some View {
        List {
            Section {
                LookPreview().padding(12).background(Wallpaper(chat: true))
                .listRowInsets(EdgeInsets())
                .allowsHitTesting(false)
            }
            Section {
                ForEach(Appearance.allCases, id: \.self) { option in
                    Button {
                        withAnimation(reduced ? nil : .spring(response: 0.3, dampingFraction: 0.86)) { mode = option }
                    } label: {
                        HStack {
                            Image(systemName: option.icon).shown().frame(width: 24)
                            Text(option.rawValue).foregroundStyle(.primary)
                            Spacer()
                            if mode == option {
                                Image(systemName: "checkmark").shown().bold().transition(.scale.combined(with: .opacity))
                            }
                        }
                    }
                    .accessibilityAddTraits(mode == option ? .isSelected : [])
                    .findable(option.rawValue)
                }
                if mode == .sunset {
                    NavigationLink { SunsetCity() } label: {
                        LabeledContent { Text(verbatim:City.chosen(chosen).name) } label: { Words("Follow the sun in") }
                    }.findable("Follow the sun in")
                }
            }
            MessageLook()
        }
        .leadsToRow()
        .screen("Appearance")
        .scanButton()
        .navigationBarTitleDisplayMode(.inline)
    }
}
