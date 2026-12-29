import SwiftUI
import PhotosUI
import UniformTypeIdentifiers

/// The writing field of a chat, with everything that is sent from it.
extension Chat {
    func composer(_ features: ChatFeatures) -> some View {
        VStack(spacing: 4) {
            if LinkedChat.isRef(id), let need = core.needs.first(where:{ LinkedChat.inApp(id,$0.app) }) { NeedLine(need:need,here:id) }
            CompareLine(waiting:core.visibleChat(id).object("compare_waiting"),open:compareWords)
            if features.mention, focused, let term = naming {
                let all = group == nil ? roster.people : members.people(core.chat,contacts:core.personRows)
                let people = MentionList.matching(all,term)
                if !people.isEmpty { MentionList(people:people,twice:MentionList.twice(all)) { mention($0,for:term) } }
                else if group == nil && roster.loaded && roster.people.allSatisfy({ $0.flag("self") }) {
                    Words("No members found").font(.footnote).foregroundStyle(.secondary)
                }
            }
            // What keeps a message waiting, or why nothing can be written.
            if let note = core.visibleChat(id).object("composer").text("note").nonempty {
                Text(verbatim:note).font(.footnote).foregroundStyle(.secondary).fixedSize(horizontal:false,vertical:true)
                    .frame(maxWidth:.infinity,alignment:.leading).padding(.horizontal,10).padding(.vertical,3)
            }
            if let editing {
                FieldBanner(text:QuotedText(sender:"Edit message",text:editing.text),cancel:"Cancel editing") { self.editing = nil }
            } else if !draft.quote.isEmpty {
                let words = TranslatedQuotes(core.chat.rows("items"),originals:originals).words(of:draft.quoteID,draft.quote)
                FieldBanner(text:QuotedText(text:words ?? draft.quote),cancel:"Cancel reply") { revise(quote: "") }
                // As it is now, or as it was when the answer was begun.
                if let sender = core.chat.rows("items").first(where:{ $0.text("item_id") == draft.quoteID }).map(FeedbackSender.init) ?? draft.feedback {
                    AnswerNote(sender:sender,answer:answer)
                }
            }
            if editing == nil, let own = draft.own { OwnWordsRow(writer:writer,own:own).disabled(sending) }
            if editing == nil && !pasted.isEmpty {
                ScrollView(.horizontal) {
                    HStack(spacing:6) {
                        ForEach(pasted) { picture in
                            FieldPicture(image:picture.small,video:picture.video) { attach.looking = PreviewStart(first:picture.id) } remove: { drop([picture]) }.disabled(sending)
                        }
                    }.padding(.horizontal,8)
                }.scrollIndicators(.hidden).fixedSize(horizontal:false,vertical:true)
            }
            entry(features)
            if offersStickers(features) && stickersOpen {
                StickerPanel(send:send) { withAnimation(slide) { stickersOpen = false } }
                    .disabled(!core.chat.object("composer").flag("enabled"))
                    .transition(reduced ? .opacity : .move(edge:.bottom).combined(with:.opacity))
            }
        }
        .padding(8).background(.bar)
        .modifier(LearnsKeyboard())
        .asksWriting(writer,own:draft.own,translate:core.visibleChat(id).object("translate"))
        .onChange(of:focused) { _,on in if on && stickersOpen { withAnimation(slide) { stickersOpen = false } } }
        .onChange(of:voice.recording) { _,on in if on { withAnimation(slide) { stickersOpen = false } } }
        .onChange(of:core.folderAccount,initial:true) { _,account in
            ChannelChat.keepOldDraft(id,account:account)
            pasted = []
            attach.reading = account
            Task {
                let kept = await Task.detached(priority:.userInitiated) { PastedPicture.all(id,account:account) }.value
                guard core.folderAccount == account else { return }
                pasted = kept + pasted.filter { one in !kept.contains { $0.id == one.id } }
                attach.reading = nil
            }
            voice.load(account)
        }
        // One field, one thing at a time.
        .onChange(of:editing != nil) { _,active in if active { voice.keep() } }
        // What was left in the field from before isn’t being written now.
        .onChange(of:draft.body) { _,text in writer.typed(text); if features.typing && focused && editing == nil { typing.wrote(text,to:id) } }
        .onChange(of:features.typing && voice.recording) { _,on in typing.records(on,for:id) }
        .onDisappear { typing.records(false,for:id) }
        .onChange(of:features.mention && naming != nil,initial:true) { _,naming in
            guard naming else { return }
            if group == nil { roster.load(id,core:core,all:true) } else { members.load(core.chat,core:core) }
        }
        .animation(reduced ? nil : .spring(response: 0.3, dampingFraction: 0.9), value: draft.quote.isEmpty)
    }

    private var slide: Animation { .easeInOut(duration:0.25) }

    private func offersStickers(_ features: ChatFeatures) -> Bool { core.supportsStickers && features.sticker && editing == nil }

    private func switchStickers() {
        let open = !stickersOpen
        focused = !open
        withAnimation(slide) { stickersOpen = open }
    }

    /// It goes at once and by itself: what is written, and what is being answered, stay.
    private func send(_ sticker: OwnSticker) {
        guard core.ready, core.chat.text("conversation_id") == id else { return }
        followingLatest = true
        latestRequest += 1
        core.call("send_sticker",["conversation_id":id,"sticker_id":sticker.id,"client_token":UUID().uuidString],showResultMessage:false,failure:{ error in
            core.notice = error.text("message").nonempty ?? "Couldn’t send the sticker. Try again."
        }) { _ in if followingLatest { latestRequest += 1 } }
    }

    private var field: String { editing?.text ?? draft.body }

    /// What was typed after an @, up to the cursor. A message of a linked chat is changed without mentions.
    private var naming: String? {
        editing != nil && group == nil ? nil : MentionList.term(cursor.before(field))
    }

    private func mention(_ person: JSON, for term: String) {
        let name = person.text("name")
        // Somebody chosen by mistake and deleted again doesn’t count for another person of that name.
        let before = cursor.before(field)
        let without = before.dropLast(term.count + 1) + field.dropFirst(before.count)
        let kept = Mentioned.still(editing?.mentions ?? draft.mentions ?? [],in:String(without))
        if !cursor.replace(last:term.count + 1,with:"@" + name + " ") {
            let text = field.dropLast(term.count + 1) + "@" + name + " "
            if editing == nil { revise(body:text) } else { editing?.text = text }
        }
        guard !person.text("id").isEmpty else { return }
        let people = kept + [Mentioned(id:person.text("id"),name:name)]
        guard editing == nil else { editing?.mentions = people; return }
        var value = draft
        value.mentions = people
        core.edit { $0.update(value, in: id) }
    }

    private func entry(_ features: ChatFeatures) -> some View {
        let speaking = editing == nil && (voice.recording || features.voice && voice.stage == .kept)
        // Writing can begin before the chat is loaded. Everything else needs it.
        let loaded = core.chat.object("composer").flag("enabled")
        return HStack(alignment: .bottom) {
            if editing == nil && !speaking {
                WriteTranslatedButton(writer:writer,draft:draft,translate:core.visibleChat(id).object("translate")).disabled(sending || !loaded)
            }
            Group { if features.attach && editing == nil {
                if importing {
                    Button { attach.round = nil; importing = false } label: {
                        ProgressView().controlSize(.large).overlay { Image(systemName:"xmark").shown().font(.caption.bold()) }.padding(6)
                    }.accessibilityLabel("Stop adding photos")
                }
                else {
                    Button { focused = false; attach.sheet = true } label: { Image(systemName:"paperclip").shown().font(.title2).padding(6) }
                    .accessibilityLabel("Attach media or files").opacity(speaking ? 0 : 1).disabled(sending)
                }
            } }.disabled(!loaded)
            ChatMessageField(text: Binding(get: { editing?.text ?? draft.body }, set: {
                if editing == nil { revise(body: $0) } else { editing?.text = $0 }
            }), focused: $focused, paste: features.photo && editing == nil ? paste : nil, cursor: cursor, end: offersStickers(features) ? 42 : 14, styles: features.styles)
                .disabled(!core.draftsRead || !core.visibleChat(id).object("composer").flag("enabled"))
                .overlay(alignment:.bottomTrailing) {
                    if offersStickers(features) { StickerButton(open:stickersOpen,action:switchStickers).disabled(speaking || !loaded) }
                }
                // It stays there with its keyboard while a voice message is recorded over it.
                .opacity(speaking ? 0 : 1).accessibilityHidden(speaking)
            Group { if editing != nil { editButton }
            else if speaking && !voice.recording {
                SendButton { followingLatest = true; latestRequest += 1; voice.send() }.frame(width:40,height:40)
            } else if voice.recording || features.voice && draft.body.isEmpty && draft.quote.isEmpty && pasted.isEmpty {
                VoiceMicButton(voice:voice)
            } else { sendButton } }.disabled(!loaded)
        }
        .overlay(alignment:.bottom) { if speaking { VoiceRow(voice:voice,chat:id).padding(.trailing,48).disabled(!loaded) } }
        .overlay(alignment:.bottomTrailing) {
            ZStack {
                if voice.recording {
                    VoiceKnob(voice:voice).transition(reduced ? .opacity : .scale(scale:0.2).combined(with:.opacity))
                } else if speaking {
                    Button { voice.goOn() } label: {
                        Image(systemName:"mic.fill").shown().font(.system(size:18)).frame(width:40,height:40)
                            .background(.regularMaterial,in:Circle()).overlay(Circle().stroke(.separator,lineWidth:0.5)).contentShape(Circle())
                    }.buttonStyle(.plain).foregroundStyle(.tint).accessibilityLabel("Continue recording").offset(y:-56)
                }
            }.frame(width:40,height:40).allowsHitTesting(speaking).disabled(!loaded)
        }
        .overlay(alignment:.topTrailing) {
            if voice.hint {
                Words("Hold to record audio").font(.subheadline).foregroundStyle(.white).fixedSize()
                    .padding(.horizontal,12).padding(.vertical,8).background(.black.opacity(0.75),in:Capsule())
                    .offset(y:-52).transition(.opacity).allowsHitTesting(false)
            }
        }
        .animation(reduced ? nil : voice.recording ? .spring(response:0.5,dampingFraction:0.55) : .easeOut(duration:0.18),value:voice.stage)
        .animation(.easeInOut(duration:0.2),value:voice.hint)
        .alert(Text(verbatim:ScreenCover.own("Microphone is off")),isPresented:$voice.off) {
            Button(words:"Open Settings") { if let settings = URL(string:UIApplication.openSettingsURLString) { openURL(settings) } }
            Button(words:"Not now",role:.cancel) {}
        } message: { Words("To record voice messages, allow the microphone for SZ Chat in Settings.") }
        .alert(Text(verbatim:ScreenCover.own("Trim to selected range?")),isPresented:$voice.asksToCut) {
            Button(words:"Record") { voice.cutAndGoOn() }
            Button(words:"Cancel",role:.cancel) {}
        } message: { Words("Audio outside that range will be discarded, and recording will start immediately.") }
        .onChange(of: core.notice) { _, value in if value != nil { sending = false } }
        .onChange(of: core.ready) { _, value in if !value { sending = false } }
    }

    private var editButton: some View {
        Button(action:save) { Image(systemName:"checkmark.circle.fill").shown().font(.largeTitle) }
        .disabled(sending || editing?.text.trimmingCharacters(in:.whitespacesAndNewlines).isEmpty != false)
        .accessibilityLabel("Save")
        .alert(Text(verbatim:resending?.text("title") ?? ""),isPresented:Binding(get:{ resending != nil },set:{ if !$0 { resending = nil } }),presenting:resending) { ask in
            Button(ask.text("confirm_label").nonempty ?? "Send",role:ask.flag("destructive") ? .destructive : nil,action:change)
            Button(ask.text("cancel_label").nonempty ?? "Cancel",role:.cancel) {}
        } message: { Text(verbatim:$0.text("body")) }
    }

    private func save() {
        guard let editing else { return }
        guard !MessageMenu.tooLate("edit_message",editing.id,in:core.visibleChat(id)) else { return changeTooLate() }
        let item = core.visibleChat(id).rows("items").first { $0.text("item_id") == editing.id }
        let ask = item.map(MessageMenu.edit) ?? editing.ask
        guard !ask.isEmpty else { return change() }
        let text = editing.text.trimmingCharacters(in:.whitespacesAndNewlines)
        // Nothing is taken back for the same words.
        guard text != item.map({ MessageContent($0).body.trimmingCharacters(in:.whitespacesAndNewlines) }) else { self.editing = nil; return }
        resending = ask
    }

    /// The text stays in the field until it is taken.
    private func change() {
        guard let editing, !sending else { return }
        guard !MessageMenu.tooLate("edit_message",editing.id,in:core.visibleChat(id)) else { return changeTooLate() }
        var fields: JSON = ["conversation_id":id,"item_id":editing.id,"text":editing.text.trimmingCharacters(in:.whitespacesAndNewlines)]
        let named = Mentioned.fields(editing.mentions,in:editing.text,of:id)
        if !named.isEmpty { fields["mentions"] = named }
        sending = true
        core.call("edit_message",fields,showResultMessage:false,failure:{ error in
            sending = false
            if error.text("code") == "stale" { changeTooLate() }
            else if error.text("code") == "invalid_field" && error.text("field") == "text" { core.notice = "This message is too long. Shorten it." }
            else { core.notice = error.text("message").nonempty ?? "That didn’t work. Try again." }
        }) { _ in
            sending = false
            // Another one may be in the field by now, or more of this one.
            if self.editing == editing { self.editing = nil }
        }
    }

    /// What was written goes to the field for new messages, if nothing is there.
    private func changeTooLate() {
        guard let editing else { return }
        guard draft.body.isEmpty else {
            core.notice = MessageMenu.tooLate("edit_message") + " You can still copy your text from the field."
            return
        }
        revise(body:editing.text)
        self.editing = nil
        core.notice = MessageMenu.tooLate("edit_message") + " Your text is still in the field, so you can send it as a new message."
    }

    private var room: Int { 20 - pasted.count }

    /// While photos are still on their way into the draft, a message would leave without them.
    private var filling: Bool { importing || attach.reading != nil }

    private func paste(_ media: PendingMedia?) {
        guard room > 0 else { core.notice = "One message can have up to 20 photos and videos. Send these first."; return }
        guard let picture = media.flatMap({ PastedPicture.keep($0,for:id,account:core.folderAccount) }) else {
            core.notice = "This photo couldn’t be opened. Try another one."
            return
        }
        pasted.append(picture)
    }

    private func drop(_ pictures: [PastedPicture]) {
        pictures.forEach { $0.remove() }
        pasted.removeAll { pictures.contains($0) }
    }

    private var sendButton: some View {
        SendButton(action:submit).disabled(sending || filling || (written.isEmpty && pasted.isEmpty))
    }

    private func submit() {
        guard core.ready, !filling, core.chat.text("conversation_id") == id else { return }
        let value = draft
        let empty = written.isEmpty
        guard !ChannelChat.isRef(id) || written.unicodeScalars.count <= ChannelChat.longest, value.outgoing.utf8.count <= (core.chat.object("composer")["max_text_bytes"] as? Int ?? 32768) else {
            core.notice = "This message is too long. Shorten the message or remove the quote."
            return
        }
        // A translation that comes now would stay in the field, after the message went out in the person's own words.
        writer.stop()
        guard !pasted.isEmpty else { send(value); return }
        let pictures = pasted
        sending = true
        latestRequest += 1
        core.copyOut(pictures.map(\.url)) { files in
            guard let files else {
                sending = false
                core.notice = "This attachment could not be saved."
                return
            }
            // A picture alone can be an answer too.
            guard empty && value.quote.isEmpty else { send(value,with:files,done:{ drop(pictures) }); return }
            core.sendFiles(files,to:id,token:UUID().uuidString,photos:original ? .original : .smaller) {
                drop(pictures)
                sending = false
                if followingLatest { latestRequest += 1 }
            }
        }
    }

    private var written: String { draft.body.trimmingCharacters(in:.whitespacesAndNewlines) }

    private func send(_ value: Draft, with files: [JSON] = [], done: @escaping () -> Void = {}) {
        sending = true
        latestRequest += 1
        ChannelChat.fitting(files,for:id,photos:original ? .original : .smaller) { files in
            guard let files else { sending = false; core.notice = ChannelChat.unreadable; return }
            deliver(value,with:files,done:done)
        }
    }

    private func deliver(_ value: Draft, with files: [JSON], done: @escaping () -> Void) {
        // A group has a call of its own for text alone.
        let group = files.isEmpty ? group : nil
        var fields: JSON = [group == nil ? "conversation_id" : "group_id":group ?? id,
                            "text":value.outgoing, "client_token":value.token]
        if group == nil, !value.quote.isEmpty, let quoted = value.quoteID {
            fields["quote_item_id"] = quoted
            // The quote goes on its own there.
            if ChannelChat.isRef(id) { fields["text"] = value.body.trimmingCharacters(in:.whitespacesAndNewlines) }
        }
        if !files.isEmpty { fields["attachments"] = files }
        if LinkedChat.isRef(id) || GroupChat.rawID(id) != nil {
            let named = Mentioned.fields(value.mentions ?? [],in:value.body,of:id)
            if !named.isEmpty { fields["mentions"] = named }
        }
        func tidy() { ChannelChat.tidy(files,for:id) }
        core.call(group == nil ? "send_message" : "send_group_message", fields, failure: { reply in
            tidy()
            sending = false
            let message = reply.text("message")
            core.notice = ChannelChat.reason(reply.text("code"),in:id) ?? GroupChat.reason(reply.text("code"))
                ?? (message.isEmpty ? "Couldn’t send the message. Try again." : message)
        }) { _ in
            tidy()
            done()
            core.edit { $0.acknowledge(value, in: id) }
            sending = false
            if followingLatest { latestRequest += 1 }
        }
    }

    /// The pages that are opened to choose something to send.
    func attaching(_ content: some View, _ features: ChatFeatures) -> some View {
        content
        .fileImporter(isPresented: $choosingFiles, allowedContentTypes: [.item], allowsMultipleSelection: true) { result in
            switch result {
            case .success(let urls): core.attach(urls, to: id)
            case .failure: core.notice = "Could not import the selected file."
            }
        }
        .coveredSheet(isPresented:$attach.sheet,onDismiss:go) {
            AttachSheet(features:features,note:core.chat.text("files_note"),room:room) { attach.way = $0; attach.sheet = false }
        }
        .photosPicker(isPresented:$photos, selection:$picked, maxSelectionCount:max(1,room), selectionBehavior:.ordered,
                      matching:features.file ? .any(of:[.images,.videos]) : .images, preferredItemEncoding:.current)
        .onChange(of:picked) { _,picked in
            guard !picked.isEmpty else { return }
            attach.given = Attaching.Given(source:.picked(picked))
            self.picked = []
        }
        .coveredFull(isPresented:$attach.camera) {
            CameraPage(videos:features.file) { shot in
                attach.camera = false
                if let shot { attach.given = Attaching.Given(source:.shot(shot)) }
            }.ignoresSafeArea().screenMark("Camera")
        }
        .onChange(of:attach.given?.id) { _,_ in
            guard let given = attach.given else { return }
            attach.given = nil
            Task { await take(given.source) }
        }
        // Asked anew for the next ones.
        .onChange(of:pasted.isEmpty) { _,empty in if empty { original = false } }
        .fullScreenCover(item:$attach.looking) { start in
            SendPreview(start:start,pictures:$pasted,words:Binding(get:{ draft.body },set:{ revise(body:$0) }),
                        title:core.chat.object("header").text("title"),ready:!sending && !filling && !pasted.isEmpty,styles:features.styles,original:LinkedChat.isRef(id) ? $original : nil) {
                guard attach.looking != nil else { return }
                attach.looking = nil
                Task { await ScreenCover.settled(); submit() }
            }.modifier(FeedbackCover())
        }
    }

    /// Opens what was chosen on the sheet, which is closed by now.
    private func go() {
        guard let way = attach.way else { return }
        attach.way = nil
        switch way {
        case .gallery: photos = true
        case .camera: attach.camera = true
        case .files: choosingFiles = true
        case .latest(let shots): attach.given = Attaching.Given(source:.latest(shots))
        }
    }

    /// Puts copies of what was chosen into the draft, one at a time, and shows them.
    private func take(_ source: Attaching.Source) async {
        let round = UUID()
        attach.round = round
        importing = true
        defer { if attach.round == round { attach.round = nil; importing = false } }
        let account = core.folderAccount
        var first: String?
        var missing = 0
        var over = false
        func keep(_ media: PendingMedia?) async {
            guard attach.round == round else { return }
            // More may have been pasted since.
            guard room > 0 else { over = true; return }
            let kept = await Task.detached(priority:.userInitiated) { media.flatMap { PastedPicture.keep($0,for:id,account:account) } }.value
            guard attach.round == round else { kept?.remove(); return }
            guard let kept else { missing += 1; return }
            guard core.folderAccount == account else { return }
            pasted.append(kept)
            first = first ?? kept.id
        }
        switch source {
        case .picked(let all):
            for one in all where attach.round == round { await keep(try? await one.loadTransferable(type:ImportedMedia.self)?.pending) }
        case .latest(let all):
            for one in all where attach.round == round { await keep(await LatestPhotos.copy(one)) }
        case .shot(let media): await keep(media)
        }
        // What was added before the person stopped it stays in the draft.
        guard attach.round == round else { return }
        if over { core.notice = "One message can have up to 20 photos and videos. Send these first." }
        guard let first else {
            if over { return }
            core.notice = missing == 1 ? "This couldn’t be opened. Try another one." : "These couldn’t be opened. Try other ones."
            return
        }
        // A page asked for while another one is still closing never appears.
        await ScreenCover.settled()
        guard attach.round == round, core.chat.text("conversation_id") == id else { return }
        attach.looking = PreviewStart(first:first,missing:missing)
    }
}

/// What is being answered or changed, above the message field.
struct FieldBanner: View {
    let text: QuotedText
    let cancel: String
    let action: () -> Void

    var body: some View {
        HStack {
            text
            Spacer()
            Button(action:action) { Image(systemName: "xmark.circle.fill").shown() }.accessibilityLabel(cancel)
        }
        .padding(.horizontal, 8)
        .transition(.opacity.combined(with: .move(edge: .bottom)))
    }
}

struct SendButton: View {
    let action: () -> Void
    var body: some View {
        Button(action:action) { Image(systemName: "arrow.up.circle.fill").shown().font(.largeTitle) }.accessibilityLabel("Send")
    }
}

struct ChatMessageField: View {
    @Binding var text: String
    let focused: FocusState<Bool>.Binding
    /// Set where a pasted picture can be sent too.
    var paste: ((PendingMedia?) -> Void)?
    var cursor: FieldCursor?
    /// Room for what stands at the end of the field.
    var end: CGFloat = 14
    /// Whether marked words can be made bold and so on.
    var styles = true

    var body: some View {
        TextField("Message", text:$text, axis:.vertical)
            .background(PicturePaste(use:paste,cursor:cursor,styles:styles))
            .focused(focused)
            .autocorrectionDisabled().lineLimit(1...5).padding(.leading,14).padding(.trailing,end).padding(.vertical,9)
            .background(.background, in:RoundedRectangle(cornerRadius:20))
    }
}
