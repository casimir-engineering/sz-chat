package org.telegram.friends

import kotlinx.coroutines.*

/** Works on what the person asks for until it is done. It goes on while they look at something else in the app. */
internal fun AssistantSession.ask(prompt: String) {
    val context = app?.context ?: return
    val agent = active ?: return
    val account = account
    val attached = once.scope(app?.folders?.state ?: Folders(0, emptyList(), false), chats(app?.chats.orEmpty()).keys)
    val given = once
    thinking = true
    notice = null
    draft.value = Draft()
    val asked = Turn(true, prompt, if (attached.isEmpty()) prompt else prompt + "\n\n(Attached chats: ${attached.take(200).joinToString { refs.chat(it) }})")
    turns += asked
    clearContext()
    keep()
    generation = scope.launch {
        val before = lines.size
        fun same() = active?.id == agent.id && app?.folders?.account == account
        try {
            loadOlder()
            val box = ToolBox.of(context)
            val rights = Allowed(context, account, agent.id)
            val hands = AgentHands(this@ask, box, rights, refs, prompt, given)
            val task = AgentTask(box, hands, refs, prompt, rights, { pause = it }) { tool, done -> lines += DoneLine(done.line.orEmpty(), turns.size, tool, done.picture, done.undo) }
            val history = turns.toList().let { all -> all.newest(room(agent.model, TOOLS, all.sumOf(Turn::size))).ifEmpty { listOf(asked) } }
            val answer = task.run(agent.model, history.map(Turn::encode)) { body ->
                if (!same()) throw CancellationException()
                val key = Translation.secret
                val text = body.toString()
                if ("sk-or-v1-" in text || key.isNotEmpty() && key in text)
                    throw ModelFailure("A chat, folder or page that would go along contains an OpenRouter key. Remove the key there, or clear the assistant chat.")
                openRouterAnswer(key, body)
            }
            if (!same()) return@launch
            turns += Turn(false, refs.shown(answer, hands::title), answer)
            keep()
            task.finish()
        } catch (_: TimeoutCancellationException) {
            stopped(asked, before, "No answer came in time. Try again.")
        } catch (cancel: CancellationException) {
            throw cancel
        } catch (failure: Exception) {
            stopped(asked, before, (failure as? ModelFailure)?.reason ?: "Couldn’t get an answer. Try again.")
        } finally { if (active?.id == agent.id) { thinking = false; pause = null } }
    }
}

private fun AssistantSession.stopped(asked: Turn, before: Int, reason: String) {
    notice = reason
    // The question goes back into the field, not twice into the conversation. Not if a part of it was done.
    if (lines.size == before && draft.value.empty && turns.lastOrNull() === asked) {
        turns.removeAt(turns.lastIndex)
        draft.value = Draft(asked.text)
    }
    keep()
}

/** About as much as the tools and instructions take. */
private const val TOOLS = 40_000
