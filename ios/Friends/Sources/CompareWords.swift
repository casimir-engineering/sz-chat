import SwiftUI

/// Two friends have this page open at the same time and tell each other the three words they see.
/// Being subscribed is being on the page. The words appear nowhere else.
struct CompareWords: View {
    let id: String
    @EnvironmentObject private var core: Friends
    @StateObject private var live = LiveView()
    @State private var busy = false
    @State private var slow = false
    @ScaledMetric(relativeTo:.title) private var sign = 44.0

    var body: some View {
        let page = live.data
        let words = page.rows("words")
        ScrollView {
            VStack(spacing:24) {
                if live.failed {
                    Words("Couldn’t open this page.").foregroundStyle(.secondary)
                    Button(words:"Try again") { live.open("compare",["conversation_id":id],core:core) }.buttonStyle(.bordered)
                } else if page.isEmpty {
                    if slow { ProgressView() }
                } else {
                    VStack(spacing:12) {
                        mark(page.text("state"))
                        Text(verbatim:page.text("title")).font(.title2.bold())
                        Text(verbatim:page.text("text")).foregroundStyle(.secondary)
                    }
                    if !words.isEmpty {
                        VStack(alignment:.leading,spacing:20) {
                            ForEach(words.indices,id:\.self) { index in
                                HStack(spacing:16) {
                                    Text(verbatim:words[index].text("emoji")).font(.system(size:sign)).accessibilityHidden(true)
                                    Text(verbatim:words[index].text("name")).font(.title.bold()).multilineTextAlignment(.leading)
                                        .fixedSize(horizontal:false,vertical:true)
                                }
                            }
                        }
                        .padding(24).frame(maxWidth:.infinity)
                        .background(Color(uiColor:.secondarySystemGroupedBackground),in:RoundedRectangle(cornerRadius:22))
                    }
                    VStack(spacing:12) {
                        let actions = page.rows("actions").filter { ["compare_answer","compare_again"].contains($0.text("action")) }
                        ForEach(actions.indices,id:\.self) { button(actions[$0],round:page.text("round")) }
                    }
                }
            }
            .multilineTextAlignment(.center).padding(24).frame(maxWidth:560).frame(maxWidth:.infinity)
        }
        .scrollBounceBehavior(.basedOnSize)
        .background(Color(uiColor:.systemGroupedBackground))
        .screen("Compare").navigationBarTitleDisplayMode(.inline)
        .follows(live,"compare",["conversation_id":id])
        // Waiting for the friend and reading the words out takes longer than the screen stays on.
        .onAppear { UIApplication.shared.isIdleTimerDisabled = true }
        .onDisappear { UIApplication.shared.isIdleTimerDisabled = false }
        .task {
            try? await Task.sleep(for:.milliseconds(700))
            slow = !Task.isCancelled
        }
        .onChange(of:page.text("state") + page.text("round")) { _,_ in busy = false }
    }

    @ViewBuilder private func mark(_ state: String) -> some View {
        switch state {
        case "waiting": ProgressView().controlSize(.large)
        case "same": Image(systemName:"checkmark.seal.fill").shown().font(.largeTitle).foregroundStyle(.green).accessibilityHidden(true)
        case "different": Image(systemName:"exclamationmark.triangle.fill").shown().font(.largeTitle).foregroundStyle(.red).accessibilityHidden(true)
        default: EmptyView()
        }
    }

    @ViewBuilder private func button(_ action: JSON, round: String) -> some View {
        let label = Text(verbatim:action.text("label")).frame(maxWidth:.infinity)
        let answers = action.text("action") == "compare_answer"
        let press = {
            guard !busy else { return }
            busy = true
            // The words that were on screen at the tap, not some that came since.
            let fields: JSON = ["conversation_id":id].merging(answers ? ["round":round,"same":action.flag("same")] : [:]) { $1 }
            core.call(action.text("action"),fields,showResultMessage:false,failure:{ error in
                busy = false
                // The page shows by itself that these words are over.
                if error.text("code") != "stale" { core.notice = error.text("message").nonempty ?? "That didn’t work. Try again." }
            }) { _ in busy = false }
        }
        Group {
            if action.text("style") == "primary" { Button(action:press) { label }.buttonStyle(.borderedProminent) }
            else { Button(action:press) { label }.buttonStyle(.bordered) }
        }
        .controlSize(.large).disabled(busy || !core.ready)
    }
}

/// Above the field while a friend is on that page and this person isn’t.
struct CompareLine: View {
    let waiting: JSON
    let open: () -> Void

    var body: some View {
        let action = waiting.object("action")
        if action.text("action") == "compare" {
            HStack(spacing:8) {
                Text(verbatim:waiting.text("text")).font(.subheadline.weight(.medium)).frame(maxWidth:.infinity,alignment:.leading)
                Button(action:open) { Text(verbatim:action.text("label")) }.buttonStyle(.borderedProminent).buttonBorderShape(.capsule).controlSize(.small)
            }.padding(.horizontal,6).frame(minHeight:36)
        }
    }
}
