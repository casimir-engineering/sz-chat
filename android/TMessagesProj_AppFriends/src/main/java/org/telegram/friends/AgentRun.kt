package org.telegram.friends

import kotlinx.coroutines.*

/** Works on what the person asks for until it is done. It goes on while they look at something else in the app. */
internal fun AssistantSession.ask(prompt: String, words: String = prompt, files: List<java.io.File> = emptyList(), pictures: List<ByteArray> = emptyList()) {
    val context = app?.context ?: return
    val agent = active ?: return
    val account = account
    val rights = Allowed(context, account, agent.id)
    // Without reading, nothing goes along with the message.
    if (Ability.READ in rights.off) clearContext()
    val attached = once.scope(app?.folders?.state ?: Folders(0, emptyList(), false), chats(app?.chats.orEmpty()).keys)
    val given = once
    thinking = true
    notice = null
    draft.value = if (files.isEmpty()) Draft() else draft.value.after(words, files)
    val asked = Turn(true, prompt, pictures = pictures, told = if (attached.isEmpty()) prompt else if (given.all) prompt + "\n\n(For this request only, the person lets you read all chats.)" else prompt + "\n\n(Attached chats: ${attached.take(200).joinToString { refs.chat(it) }})")
    turns += asked
    clearContext()
    using = given
    apart = false
    keep()
    generation = scope.launch {
        val before = lines.size
        fun same() = active?.id == agent.id && app?.folders?.account == account
        try {
            loadOlder()
            val box = ToolBox.of(context)
            // A folder counts with the chats that are in it now. What the assistant puts into it later doesn't become readable.
            val fixed = if (given.all) given else given.copy(folders = emptySet(),
                chats = given.scope(app?.folders?.state ?: Folders(0, emptyList(), false), chats(app?.chats.orEmpty()).keys))
            val hands = AgentHands(this@ask, box, rights, refs, prompt, fixed)
            val task = AgentTask(box, hands, refs, prompt, rights, { pause = it }) { tool, done -> lines += DoneLine(done.line.orEmpty(), turns.size, tool, done.picture, done.undo) }
            // What stands in a picture can be private, and it was written by anyone.
            if (turns.any { it.pictures.isNotEmpty() }) { refs.private = true; task.foreign() }
            // While it may not read, the answers from before stay here if they can hold what it read.
            val history = (if (hands.blind) turns.mapNotNull { if (it.user) it.copy(told = it.text) else it.takeIf { it.blind || !refs.private } } else turns.toList()).let { all -> all.newest(room(agent.model, TOOLS, all.sumOf(Turn::size))).ifEmpty { listOf(asked) } }
            // The model may have been changed since the pictures were sent.
            val look = history.none { it.pictures.isNotEmpty() } || Models.sees(agent.model) != false
            val answer = task.run(agent.model, history.encoded(look)) { body ->
                if (!same()) throw CancellationException()
                val key = Translation.secret
                val text = body.toString()
                if ("sk-or-v1-" in text || key.isNotEmpty() && key in text)
                    throw ModelFailure("A chat, folder or page that would go along contains an OpenRouter key. Remove the key there, or clear the assistant chat.")
                openRouterAnswer(key, body)
            }
            if (!same()) return@launch
            turns += Turn(false, refs.shown(answer, hands::title), answer, blind = hands.blind)
            keep()
            task.finish()
        } catch (_: TimeoutCancellationException) {
            stopped(asked, files, given, before, "No answer came in time. Try again.")
        } catch (cancel: CancellationException) {
            throw cancel
        } catch (failure: Exception) {
            stopped(asked, files, given, before, (failure as? ModelFailure)?.reason ?: "Couldn’t get an answer. Try again.")
        } finally {
            discard(files - draft.value.files.toSet())
            if (active?.id == agent.id) { thinking = false; pause = null; using = Access() }
        }
    }
}

private fun AssistantSession.stopped(asked: Turn, files: List<java.io.File>, given: Access, before: Int, reason: String) {
    notice = reason
    // The question goes back into the field, not twice into the conversation. Not if a part of it was done.
    if (lines.size == before && draft.value.empty && turns.lastOrNull() === asked) {
        turns.removeAt(turns.lastIndex)
        draft.value = Draft(asked.text).withFiles(files)
        // Nothing was answered, so what it may read for this message counts for the next try.
        if (!once.granted) once = given
    }
    keep()
}

/** About as much as the tools and instructions take. */
private const val TOOLS = 40_000
