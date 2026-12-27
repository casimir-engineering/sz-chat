package org.telegram.friends

import kotlinx.coroutines.*

/** Works on what the person asks for until it is done. It goes on while they look at something else in the app. */
internal fun AssistantSession.ask(prompt: String, words: String = prompt, files: List<java.io.File> = emptyList(), pictures: List<ByteArray> = emptyList(), attachments: List<Attachment> = emptyList()) {
    val context = app?.context ?: return
    val agent = active ?: return
    use(agent)
    val account = account
    val rights = Allowed(context, account, agent.id)
    // Without reading, nothing goes along with the message.
    if (Ability.READ in rights.off) clearContext()
    val attached = once.scope(app?.folders?.state ?: Folders(0, emptyList(), false), chats(app?.chats.orEmpty()))
    val given = once
    thinking = true
    notice = null
    draft.value = if (files.isEmpty()) Draft() else draft.value.after(words, files)
    val asked = Turn(true, prompt, pictures = pictures, files = attachments, told = if (attached.isEmpty()) prompt else if (given.all) prompt + "\n\n(For this request only, the person lets you read all chats.)" else prompt + "\n\n(Attached chats: ${attached.take(200).joinToString { refs.chat(it) }})")
    turns += asked
    clearContext()
    using = given
    apart = false
    keep()
    generation = scope.launch {
        val before = lines.size
        fun same() = active?.id == agent.id && app?.folders?.account == account
        try {
            ShutApps.look()
            leaveShut()
            val leftBefore = left
            loadOlder()
            val box = ToolBox.of(context)
            // A folder counts with the chats that are in it now. What the assistant puts into it later doesn't become readable.
            val fixed = if (given.all) given else given.copy(folders = emptySet(),
                chats = given.scope(app?.folders?.state ?: Folders(0, emptyList(), false), chats(app?.chats.orEmpty())))
            val hands = AgentHands(this@ask, box, rights, refs, prompt, fixed)
            val task = AgentTask(box, hands, refs, prompt, rights, { pause = it }) { tool, done -> lines += DoneLine(done.line.orEmpty(), turns.size, tool, done.picture, done.undo) }
            // What stands in a picture or a file can be private, and it was written by anyone.
            if (turns.any { it.pictures.isNotEmpty() || it.files.isNotEmpty() }) { refs.private = true; task.foreign() }
            // While it may not read, the answers from before stay here if they can hold what it read.
            val takes = if (turns.any { it.files.isNotEmpty() || it.pictures.isNotEmpty() }) Models.takes(agent.model) else null
            val all = turns.withIndex().mapNotNull { (index, turn) -> if (!hands.blind) index to turn else if (turn.user) index to turn.copy(told = turn.text) else (index to turn).takeIf { turn.blind || !refs.private } }.filterNot { it.second.stays }
            val every = all.map { it.second }
            val going = takes?.let(every::going)
            val history = going?.turns ?: every.newest(room(agent.model, TOOLS, every.sumOf(Turn::size))).ifEmpty { every.takeLast(1) }
            // The model may have been changed since the pictures were sent.
            val look = takes?.pictures != false
            val messages = history.encoded(look, takes)
            val pdfs = messages.any { message -> message.optJSONArray("content")?.let { all -> (0 until all.length()).any { all.getJSONObject(it).string("type") == "file" } } == true }
            val answer = task.run(agent.model, messages) { body ->
                if (!same()) throw CancellationException()
                // This can go on without any page of the app. What was read in a chat goes no further once its app wants that.
                ShutApps.look()
                leaveShut()
                if (left != leftBefore) throw ModelFailure("Couldn’t get an answer. Try again.")
                // Only a model that reads PDFs itself gets one. OpenRouter would otherwise give it to other companies, one of which costs extra.
                if (pdfs) body.put("plugins", org.json.JSONArray().put(org.json.JSONObject().put("id", "file-parser")
                    .put("pdf", org.json.JSONObject().put("engine", "native"))))
                val key = Translation.secret
                // A large file takes a moment.
                if (withContext(Dispatchers.Default) { body.toString().let { "sk-or-v1-" in it || key.isNotEmpty() && key in it } })
                    throw ModelFailure("A chat, folder, file or page that would go along contains an OpenRouter key. Remove the key there, or clear the assistant chat.")
                try { openRouterAnswer(key, body) }
                catch (failure: ModelFailure) {
                    if (!pdfs || failure.code !in setOf(400, 413)) throw failure
                    // The next try goes without them, unless the person chooses another model.
                    if (takes != null) history.forEach { turn -> turn.files.zip(shares(turn.files, takes)).forEach { (file, share) -> if (share.pdf) file.refused = agent.model } }
                    throw ModelFailure("OpenRouter refused the message with your PDF. If you send it again, only the name of the PDF goes along. Another model may take it.")
                }
            }
            if (!same()) return@launch
            // What there was no room for won't fit later either, so it goes, and that stands at it. Not if the model isn't known: then there may be more room next time.
            if (going != null && takes.context > 0) all.forEachIndexed { place, (index, turn) ->
                val sent = if (place < going.from) turn.left() else going.turns[place - going.from]
                if (sent.away != turn.away || sent.files.any { it.inside is Inside.Gone }) turns[index] = turns[index].copy(away = sent.away, files = sent.files)
            }
            turns += Turn(false, refs.shown(answer, hands::title), answer, blind = hands.blind, stays = left != leftBefore)
            refs.lasting = hands.told
            keep()
            task.finish()
        } catch (_: TimeoutCancellationException) {
            stopped(asked, files, given, before, "No answer came in time. Try again.")
        } catch (cancel: CancellationException) {
            throw cancel
        } catch (_: OutOfMemoryError) {
            stopped(asked, files, given, before, "The files in this chat are too large for this phone. Remove one, or clear the assistant chat.")
        } catch (failure: Exception) {
            stopped(asked, files, given, before, (failure as? ModelFailure)?.reason ?: "Couldn’t get an answer. Try again.")
        } finally {
            forget(files - draft.value.files.toSet())
            if (active?.id == agent.id) { thinking = false; pause = null; using = Access() }
        }
    }
}

private fun AssistantSession.stopped(asked: Turn, files: List<java.io.File>, given: Access, before: Int, reason: String) {
    notice = reason
    // The question goes back into the field, not twice into the conversation. Not if a part of it was done.
    if (lines.size == before && draft.value.empty && turns.lastOrNull()?.user == true) {
        turns.removeAt(turns.lastIndex)
        draft.value = Draft(asked.text).withFiles(files)
        // Nothing was answered, so what it may read for this message counts for the next try.
        if (!once.granted) once = given
    }
    keep()
}

/** About as much as the tools and instructions take. */
internal const val TOOLS = 40_000
