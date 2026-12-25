import SwiftUI

/// Four colours that run into each other, one from every corner. They say how the call is going.
private struct CallColors: View {
    let corners: [UInt32]

    static let calling = CallColors(corners:[0x2D60D6,0x2C6ADF,0x009595,0x0291C9])
    static let callingToo = CallColors(corners:[0xA736D0,0x6A2BDD,0x0F95C9,0x287AE1])
    static let connected = CallColors(corners:[0x008B8E,0x01934C,0x6F9A26,0x319D27])
    static let lost = CallColors(corners:[0xE23F29,0xE6306F,0xC77616,0xD75A16])

    var body: some View {
        GeometryReader { page in
            let reach = hypot(page.size.width,page.size.height) * 0.62
            ZStack {
                color(1)
                glow(0,.init(x:0.85,y:0.08),reach)
                glow(2,.init(x:0.15,y:0.92),reach)
                glow(3,.init(x:0.9,y:0.75),reach)
            }
        }
    }

    private func color(_ index: Int) -> Color { Color(uiColor:UIColor(rgb:corners[index])) }
    private func glow(_ index: Int, _ at: UnitPoint, _ reach: CGFloat) -> some View {
        RadialGradient(colors:[color(index),color(index).opacity(0)],center:at,startRadius:0,endRadius:reach)
    }
}

/// Blue and violet until somebody answers, then green; red while the connection is lost.
struct CallBackground: View {
    let active: Bool
    let lost: Bool
    @State private var violet = false
    @Environment(\.accessibilityReduceMotion) private var reduced

    var body: some View {
        ZStack {
            CallColors.calling
            // Moves only while waiting: a call can last for hours.
            if !active {
                CallColors.callingToo.opacity(violet ? 1 : 0)
                    .onAppear {
                        guard !reduced else { return }
                        withAnimation(.linear(duration:6).repeatForever(autoreverses:true)) { violet = true }
                    }
            }
            CallColors.connected.opacity(active ? 1 : 0)
            CallColors.lost.opacity(lost ? 1 : 0)
            // What stands at the bottom is small.
            LinearGradient(colors:[.clear,.black.opacity(0.3)],startPoint:.center,endPoint:.bottom)
        }
        .animation(.easeInOut(duration:0.3),value:active)
        .animation(.easeInOut(duration:0.3),value:lost)
        .ignoresSafeArea()
        .accessibilityHidden(true)
    }
}

/// The picture of the other one, with rings around it that breathe until the call begins.
struct CallPicture: View {
    let row: JSON
    let waiting: Bool
    @State private var wide = false
    @Environment(\.accessibilityReduceMotion) private var reduced
    /// Large words need the room.
    @Environment(\.dynamicTypeSize) private var type

    var body: some View {
        let small = type.isAccessibilitySize
        ZStack {
            if waiting {
                Group {
                    Circle().fill(.white.opacity(0.08)).frame(width:164,height:164).scaleEffect(wide ? 1.1 : 1)
                    Circle().fill(.white.opacity(0.12)).frame(width:148,height:148).scaleEffect(wide ? 1.07 : 1)
                }
                .onAppear {
                    guard !reduced else { return }
                    withAnimation(.easeInOut(duration:1.5).repeatForever(autoreverses:true)) { wide = true }
                }
                .transition(.opacity)
            }
            Avatar(row:row,marked:false,size:136)
        }
        .scaleEffect(small ? 0.6 : 1)
        .frame(width:small ? 108 : 180,height:small ? 108 : 180)
        .accessibilityHidden(true)
    }
}

/// The face of a round button on the page of a call, with its word below.
struct CallFace: View {
    let title: String
    let symbol: String
    var color = Color.white.opacity(0.2)
    /// White, with a dark sign.
    var chosen = false

    var body: some View {
        VStack(spacing:6) {
            Image(systemName:symbol).shown().font(.title2).foregroundStyle(chosen ? Color(uiColor:UIColor(rgb:0x193956)) : .white)
                .frame(width:60,height:60).background(chosen ? .white : color,in:Circle())
            Text(verbatim:title).shown().font(.footnote).lineLimit(1).minimumScaleFactor(0.8).frame(maxWidth:84)
        }
        // Up to four stand beside each other.
        .dynamicTypeSize(...DynamicTypeSize.xxLarge)
    }
}

extension CallState {
    /// How the voices travel, in the words that Android uses too.
    var way: String {
        switch route {
        case "lan": return "Local network"
        case "p2p_wifi": return "Wi-Fi Direct"
        case "bluetooth": return "Bluetooth"
        case "internet": return "Internet"
        default: return ""
        }
    }
}
