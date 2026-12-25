import SwiftUI

/// The message one jumped to is marked for a moment. The library names it for as long as the chat stays there.
struct JumpMark: ViewModifier {
    let on: Bool
    var strength = 0.18
    var corner: CGFloat = 14
    @EnvironmentObject private var core: Friends
    @State private var lit = false

    /// The jump that was marked last: a row that is made again doesn't light up again.
    nonisolated(unsafe) static var seen: UUID?

    func body(content: Content) -> some View {
        content
            .overlay { if strength > 0.18 { mark } }
            .background { if strength <= 0.18 { mark } }
            .task(id:on ? core.selection : nil) {
                guard on, Self.seen != core.selection else { lit = false; return }
                Self.seen = core.selection
                lit = true
                do { try await Task.sleep(for:.seconds(2)) } catch { return }
                withAnimation(.easeOut(duration:0.4)) { lit = false }
            }
    }

    private var mark: some View {
        RoundedRectangle(cornerRadius:corner).fill(Color.accentColor.opacity(lit ? strength : 0)).allowsHitTesting(false)
    }
}
