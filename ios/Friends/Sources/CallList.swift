import SwiftUI

/// The calls of this phone, newest first. A tap calls again, the button at the end opens the chat.
struct CallList: View {
    let go: (ChatDestination) -> Void
    @EnvironmentObject private var core: Friends
    @ObservedObject private var history = CallHistory.shared
    @ObservedObject private var phone = DirectCalls.shared
    @State private var onlyMissed = false
    @State private var clearing = false

    var body: some View {
        let calls = history.shown.filter { !onlyMissed || $0.missed }
        let known = Dictionary((core.groupRows + core.list.rows("rows")).map { ($0.text("conversation_id"),$0) }) { a,_ in a }
        List {
            ForEach(calls) { call in
                row(call,known[call.chat])
                    .listRowBackground(Color.clear)
                    .listRowInsets(EdgeInsets(top:8,leading:16,bottom:8,trailing:12))
                    .swipeActions { Button("Remove",role:.destructive) { history.forget(call.id) } }
            }
        }
        .listStyle(.plain).scrollContentBackground(.hidden)
        .background(Wallpaper(chat:false).ignoresSafeArea())
        .overlay {
            if calls.isEmpty {
                ContentUnavailableView { Label(onlyMissed ? "No missed calls" : "No calls yet",systemImage:"phone").shown() }
            }
        }
        .onAppear { history.seen() }
        .screen("Calls").navigationBarTitleDisplayMode(.inline)
        .toolbar {
            if !history.shown.isEmpty {
                ToolbarItem(placement:.principal) {
                    Picker("Calls",selection:$onlyMissed) {
                        Text("All").shown().tag(false)
                        Text("Missed").shown().tag(true)
                    }.pickerStyle(.segmented).fixedSize()
                }
                ToolbarItem(placement:.topBarTrailing) { Button(words:"Clear") { clearing = true } }
            }
        }
        .alert("Clear the list of calls?",isPresented:$clearing) {
            Button("Clear",role:.destructive) { history.clear() }
            Button("Cancel",role:.cancel) {}
        } message: { Text("Your chats stay as they are.") }
    }

    private func row(_ call: PastCall, _ chat: JSON?) -> some View {
        let name = chat?.text("title").nonempty ?? call.name.nonempty ?? (call.group ? "Group call" : "Unknown caller")
        let again = !call.group && core.callable(call.peer) && phone.current.state == .idle
        return HStack(spacing:12) {
            Button {
                if !again { if chat != nil { go(ChatDestination(conversation:call.chat)) } }
                else if call.video { phone.startVideo(call.peer) }
                else { phone.start(call.peer) }
            } label: {
                HStack(spacing:12) {
                    Avatar(row:chat ?? ["conversation_id":call.chat,"avatar":["initials":String(name.prefix(1))]],size:46)
                    VStack(alignment:.leading,spacing:2) {
                        Text(verbatim:name).fontWeight(.medium).lineLimit(1).foregroundStyle(call.missed ? Color.red : .primary)
                        HStack(spacing:5) {
                            Image(systemName:call.video ? "video.fill" : call.outgoing ? "phone.arrow.up.right" : "phone.arrow.down.left").shown().font(.caption)
                            Text(call.label).shown().lineLimit(1)
                        }.font(.subheadline).foregroundStyle(.secondary)
                    }
                    Spacer(minLength:4)
                    Text(moment(call.date)).shown().font(.subheadline).foregroundStyle(.secondary).fixedSize()
                }.contentShape(Rectangle())
            }
            .buttonStyle(.borderless).foregroundStyle(.primary)
            .accessibilityElement(children:.combine)
            .accessibilityHint(again ? "Calls again" : chat != nil ? "Opens the chat" : "")
            if chat != nil {
                Button { go(ChatDestination(conversation:call.chat)) } label: {
                    Image(systemName:"bubble.left").shown().font(.title3).frame(width:36,height:40).contentShape(Rectangle())
                }.buttonStyle(.borderless).accessibilityLabel("Open the chat")
            }
        }
    }

    private func moment(_ date: Date) -> String {
        let calendar = Calendar.current
        if calendar.isDateInToday(date) { return date.formatted(date:.omitted,time:.shortened) }
        if calendar.isDateInYesterday(date) { return "Yesterday" }
        let recent = date > Date().addingTimeInterval(-6 * 86_400)
        return recent ? date.formatted(.dateTime.weekday(.wide)) : date.formatted(date:.numeric,time:.omitted)
    }
}
