import SwiftUI

/// No higher than `most`. What is longer scrolls.
private struct AtMost: Layout {
    let most: CGFloat
    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout Void) -> CGSize {
        let size = subviews.first?.sizeThatFits(ProposedViewSize(width:proposal.width,height:nil)) ?? .zero
        return CGSize(width:proposal.width ?? size.width,height:min(size.height,most))
    }
    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout Void) {
        subviews.first?.place(at:bounds.origin,proposal:ProposedViewSize(bounds.size))
    }
}

private extension View {
    func atMost(_ most: CGFloat) -> some View {
        AtMost(most:most) { ScrollView { self.frame(maxWidth:.infinity,alignment:.leading) }.scrollBounceBehavior(.basedOnSize) }
    }
}

/// One line of what was done, with Undo while it can be taken back.
struct DoneRow: View {
    @ObservedObject var line: DoneLine
    let undo: () -> Void

    var body: some View {
        HStack(spacing:12) {
            if let image = line.photo?.image { Image(uiImage:image).resizable().scaledToFill().frame(width:44,height:44).clipShape(Circle()).accessibilityHidden(true) }
            VStack(alignment:.leading,spacing:2) {
                Text(verbatim:line.text).font(.subheadline).fixedSize(horizontal:false,vertical:true)
                if line.state == .undone { Words("Undone").font(.footnote).foregroundStyle(.secondary) }
                if line.state == .failed { Words("Couldn’t undo this. It may have changed since.").font(.footnote).foregroundStyle(.red) }
            }
            if line.state == .undoing { ProgressView().controlSize(.small) }
            else if line.undoable { Button(words:"Undo",action:undo).font(.subheadline.weight(.medium)) }
        }
        .padding(.horizontal,12).padding(.vertical,9)
        .background(.regularMaterial,in:RoundedRectangle(cornerRadius:14))
        .frame(maxWidth:.infinity,alignment:.leading)
    }
}

/// For how long it can read: `short`, or until the person turns it off.
struct HowLong: View {
    let short: StaticString
    @Binding var lasting: Bool
    var body: some View {
        Picker("How long",selection:$lasting) {
            Words(short).tag(false)
            Words("Until I turn it off").tag(true)
        }.pickerStyle(.segmented)
    }
}

/// Something the person decides before the task goes on.
struct PauseCard: View {
    let pause: Pause
    @State private var text = ""
    @State private var lasting = false

    var body: some View {
        VStack(alignment:.leading,spacing:10) {
            switch pause.question {
            case .card(let title,let detail,let action,let rows,let photo):
                if let image = photo?.image { Image(uiImage:image).resizable().scaledToFill().frame(width:88,height:88).clipShape(Circle()).accessibilityLabel("The new picture") }
                Text(verbatim:title).font(.headline).fixedSize(horizontal:false,vertical:true)
                if !detail.isEmpty { Text(verbatim:detail).font(.subheadline).atMost(200) }
                if !rows.isEmpty { PlanTree(rows:rows).atMost(330) }
                answers {
                    Button(words:"Don’t") { pause.answer(.no) }.buttonStyle(.bordered)
                    Button(action) { pause.answer(.yes) }.buttonStyle(.borderedProminent)
                }
            case .search(let words,let picture):
                Text(picture ? "Search the web for a picture of this?" : "Search the web for this?").font(.headline).fixedSize(horizontal:false,vertical:true)
                Text(verbatim:words).font(.subheadline).atMost(200)
                note("“Always search without asking” lets me send any words to DuckDuckGo or Bing, also from chats I read. You can take it back in Assistant settings.")
                answers {
                    Button(words:"Don’t") { pause.answer(.no) }.buttonStyle(.bordered)
                    Button(words:"Always search without asking") { pause.answer(.always) }.buttonStyle(.bordered)
                    Button(words:"Search") { pause.answer(.yes) }.buttonStyle(.borderedProminent)
                }
            case .reading(let chat,let title,let linked,let blocked):
                Text(verbatim:chat == nil ? "May I read your chats?" : "May I read the chat “\(title)”?").font(.headline).fixedSize(horizontal:false,vertical:true)
                note((linked && !blocked ? "“All chats” includes your linked apps. " : "") + "Names and messages I read go to OpenRouter and the company that runs the model.")
                if !blocked { HowLong(short:"Only this time",lasting:$lasting) }
                answers {
                    Button(words:"No") { pause.answer(.no) }.buttonStyle(.bordered)
                    if chat == nil { Button(words:"All chats") { pause.answer(.all(lasting:lasting)) }.buttonStyle(.borderedProminent) }
                    else {
                        if !blocked { Button(words:"All chats") { pause.answer(.all(lasting:lasting)) }.buttonStyle(.bordered) }
                        Button(words:"This chat") { pause.answer(.chat(lasting:lasting)) }.buttonStyle(.borderedProminent)
                    }
                }
            case .linked(let folders):
                Text(folders ? "Your chosen folders now include chats of your linked apps." : "All chats now includes your linked apps.")
                    .font(.headline).fixedSize(horizontal:false,vertical:true)
                note("Names and messages I read there also go to OpenRouter and the company that runs the model.")
                answers {
                    Button(words:"Not these") { pause.answer(.no) }.buttonStyle(.bordered)
                    Button(words:"Continue") { pause.answer(.yes) }.buttonStyle(.borderedProminent)
                }
            case .asking(let question,let choices):
                Text(verbatim:question).atMost(240)
                ForEach(choices.indices,id:\.self) { place in
                    Button { pause.answer(.said(choices[place],choice:place)) } label: {
                        Text(verbatim:choices[place]).frame(maxWidth:.infinity)
                    }.buttonStyle(.bordered)
                }
                TextField(choices.isEmpty ? "Your answer" : "Or write your answer",text:$text,axis:.vertical).lineLimit(1...5)
                    .padding(9).background(Color(.systemBackground),in:RoundedRectangle(cornerRadius:12))
                    .onChange(of:text) { _,next in if next.count > 2000 { text = String(next.prefix(2000)) } }
                answers {
                    Button(words:"Skip") { pause.answer(.no) }.buttonStyle(.bordered)
                    Button(words:"Answer") { pause.answer(.said(text.trimmingCharacters(in:.whitespacesAndNewlines),choice:nil)) }
                        .buttonStyle(.borderedProminent).disabled(text.trimmingCharacters(in:.whitespacesAndNewlines).isEmpty)
                }
            }
        }
        .padding(14).background(.regularMaterial,in:RoundedRectangle(cornerRadius:18))
        .frame(maxWidth:.infinity,alignment:.leading)
        .accessibilityElement(children:.contain)
    }

    private func note(_ text: String) -> some View {
        Text(text).font(.subheadline).foregroundStyle(.secondary).fixedSize(horizontal:false,vertical:true)
    }

    private func answers<Content: View>(@ViewBuilder _ buttons: () -> Content) -> some View {
        ViewThatFits(in:.horizontal) {
            HStack { Spacer(minLength:0); buttons() }
            VStack(alignment:.trailing) { buttons() }.frame(maxWidth:.infinity,alignment:.trailing)
        }.fixedSize(horizontal:false,vertical:true)
    }
}

/// The folders of a plan and who comes into them, all of it.
private struct PlanTree: View {
    let rows: [PlanRow]
    var body: some View {
        VStack(alignment:.leading,spacing:9) {
            ForEach(rows.indices,id:\.self) { place in
                let row = rows[place]
                VStack(alignment:.leading,spacing:2) {
                    HStack(alignment:.firstTextBaseline,spacing:7) {
                        Text(verbatim:row.name).font(.subheadline.weight(.semibold))
                        if row.new { Words("New").font(.footnote).foregroundStyle(.tint) }
                    }
                    if !row.chats.isEmpty { Text(verbatim:row.chats.joined(separator:", ")).font(.subheadline).foregroundStyle(.secondary) }
                }.padding(.leading,CGFloat(min(row.depth,6)) * 16)
            }
        }
    }
}
