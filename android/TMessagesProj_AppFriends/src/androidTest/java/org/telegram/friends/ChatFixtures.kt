package org.telegram.friends

import androidx.compose.runtime.*
import org.json.JSONArray
import org.json.JSONObject

// Purely local test data. No host commands, invitations, audio devices or transport.
internal class CallFixture : CallControls {
    val peer = JSONObject().put("title", "Alex Chen").put("avatar", JSONObject().put("initials", "AC"))
    private val caller = DirectCall(CallKey("test-call", "test-peer"), "Alex Chen", Phase.Incoming, "lan")
    override var call by mutableStateOf<DirectCall?>(caller)
    override var muted by mutableStateOf(false)
    override var speaker by mutableStateOf(false)
    override val busy = false
    override fun mute() { muted = !muted }
    override fun route() { speaker = !speaker }
    override fun end(reason: String?) { call = null }
    fun accept(target: DialRequest) {
        val ringing = checkNotNull(call)
        check(target.incoming == ringing.key && target.peer == ringing.key.peer)
        call = ringing.copy(phase = Phase.Active)
    }
    fun dial() { call = caller.copy(phase = Phase.Outgoing, route = "", connecting = true) }
    fun conference(host: Boolean, full: Boolean = false) {
        call = DirectCall(CallKey("test-room", "ac".repeat(16), true, host), "Saturday hike",
            if (host) Phase.Active else Phase.Incoming, if (host) "mixed" else "bluetooth",
            participants = 4, hostName = if (host) "You" else "Alex Chen", conferenceMedia = full)
    }
    var source by mutableStateOf(Source.Off)
    var flipped = false
    val buttons get() = VideoActions(source, { source = Source.Camera }, { source = Source.Screen },
        { flipped = !flipped }, { source = Source.Off })
}

internal class GroupFixture(private val ownerDistributed: Boolean = false) : GroupSession {
    val id = "ac".repeat(16)
    val draft = mutableStateOf(Draft("See you at the north gate!"))
    override val failure = false
    override var revision = 0
    override var data by mutableStateOf(JSONObject().put("group_id", id).put("title", "Saturday hike")
        .put("state", "invited").put("member_count", 3).put("members", JSONArray().apply {
            for ((i, name) in listOf("Alex Chen", "Lan Xu", "You").withIndex()) {
                put(JSONObject().put("name", name).put("self", i == 2).put("creator", i == 0)
                    .put("joined", i < 2).put("conversation_id", if (i == 2) "you" else "peer-$i"))
            }
        }).apply {
            if (ownerDistributed) {
                put("distribution", "owner").put("creator_name", "Alex Chen").put("is_creator", false)
                put("member_count", 1200)
                getJSONArray("members").remove(1)
            }
        })

    private fun message(id: Int, sender: String, text: String, mine: Boolean = false): JSONObject =
        JSONObject().put("message_id", "local-$id").put("outgoing", mine).put("sender", sender)
            .put("sender_conversation_id", if (mine) "you" else if (ownerDistributed && sender.startsWith("Lan")) "member-abcd1234" else sender)
            .put("sent_at", System.currentTimeMillis() / 1000 - (4 - id) * 60)
            .put("state", if (!mine) "received" else if (ownerDistributed) "accepted_by_owner" else "delivered").put("text", text)

    override suspend fun answer(join: Boolean) {
        check(join)
        val accepted = JSONObject(data.toString()).put("state", "active").put("can_send", true)
        accepted.getJSONArray("members").getJSONObject(if (ownerDistributed) 1 else 2).put("joined", true)
        data = accepted.put("messages", JSONArray()
            .put(message(1, "Alex Chen", "Shall we meet at nine by the lake?"))
            .put(message(2, "You", "Nine works for me.", true))
            .put(message(3, if (ownerDistributed) "Lan Xu · abcd1234" else "Lan Xu", "> Nine works for me.\n\nI’ll bring coffee.")))
    }
    override suspend fun send(draft: Draft) {
        val fields = groupMessage(id, draft)
        check(fields.getString("client_token") == this.draft.value.pending.first().token)
        val updated = JSONObject(data.toString())
        updated.getJSONArray("messages").put(message(4, "You", fields.getString("text"), true))
        data = updated
    }
    override suspend fun earlier() = Unit
    override suspend fun members(offset: Int): JSONObject = error("Unexpected membership request")
}


// One generated 320×240 SMPTE bars frame, no personal content. Exercises
// the production Surface decoder without ever opening a camera or projection.
internal const val COLOR_BARS = "AAAAAWdCwAzZAUH7AWoEBAqAAAADAIAAAA9HihUkAAAAAWjLg8sgAAABZYiEBK8mKAAK00n/w/4LARQaF0HEAAMAWIrA4AEChFyHAAgUIuQbO5KzuEgjLAANyf/D/gsBNFAAL8QAAQFwAGiAACAcAD4OAAQAAViDgAEAAFYg4ACADMQcABABmCQTigAG5P/D/wWAkBoXQfEAAECYAAQC4gAmwOAEGGXIcAIMMuQau5KruCIJaOBk4iCgHAAEAYAfiAACCGAAIE0QAAQWwABA+iIKRQADccBpP4f/wVgkg0LoOIAAIEwAAgdxABDQOAEHGXMOAEHGXMG3cyt3MkEsn8P/4KwTRQAC/EAAEBcAAQaogAAgHAACCrBwACAACsYOAAQAAViDgAIAMxg4ACADMREE9HAZOuumCJ1BHXT1109PXTBQXpgprp666enrrrpgidQR109ddPT109PXT1109PXXXTBE6gjrp666enrp6eunrrp6euuumCJ1BHXT1109PXT09dPXXT09eAAAAWUDKIhASvJigACtNJ/8P+CwEUGhdBxAADAFiKwOABAoRchwAIFCLkGzuSs7hIIywADcn/w/4LATRQAC/EAAEBcABogAAgHAA+DgAEAAFYg4ABAABWIOAAgAzEHAAQAZgkE4oABuT/w/8FgJAaF0HxAABAmAAEAuIAJsDgBBhlyHACDDLkGruSq7giCWjgZOIgoBwABAGAH4gAAghgACBNEAAEFsAAQPoiCkUAA3HAaT+H/8FYJINC6DiAACBMAAIHcQAQ0DgBBxlzDgBBxlzBt3MrdzJBLJ/D/+CsE0UAAvxAABAXAAEGqIAAIBwAAgqwcAAgAArGDgAEAAFYg4ACADMYOAAgAzERBPRwGTrrpgidQR109ddPT10wUF6YKa6euunp6666YInUEddPXXT09dPT109ddPT1110wROoI66euunp66enrp666enrrrpgidQR109ddPT109PXT1109PXgAAAAWUBkiIQErxGKAANGscAAV1o4AAhryf/D/gsBFBoXQcQAAwBYisDgAQKEXIcACBQi5Bs7krO4SCMsAA1J/8P+CwE0UAAQEuIAAbA0QAAQAQCYOECsQcIFYg4BAKxBwCAVgRBPRwMn/h/4LATAcEGEoPiAACAQAFiAACAkAB8DhEIuQ4RCLkDgEIZchwCEMuCIJ44DHAZOIgqBwABBpAAEEziAAFQSIAAIEQAAgDxEFdHAyfw//grBVA4AgECUHEAAgeIAAICIAAgLQPMrmHmVzA4CMXcw4CMXcxEFYoABuOA0n8P/4eBVFAAEELkgrFAAEBeT+P/8FYIsUAApiAACAAAAwCBWhAIDoHAEAhkHAEAhng6EZB0Iz2vj4f6BVCJkZFAKwlx2OMt3q9+Y82/AMA8PBYKwOABABwIQYOUwMLy4ZkCb6z1iVwdCMgQqnnpCZ3G/j4f6BVCSMghIygQkZC9q/AF00DMftXxa+9CYX/4hh/4K/FAAKwOAA4gSDEeAXYgT9qfmS4GxgOMAL0hxAIycLH/AP+CsTvAsAAiMEJjcSTIBPMhZiDo9Xvg4IGMgJywkIYziefFos6ehML/8fH4aBZ4HQKoAlAjg5MgBLzFnKxPV6QBHKuQCUzcuvSJiufCAf6BWI7hCRiCAAIBSC/B0Iz/BwCAcz2rtfEMAh/G+X774S9hBIQgR2hbXv+AStCZSHAq/V7/8BwD/YeH8GDoOHAP+HvBgyDgGAf8PBDl73fUFdddPT0tdMFgrMwW0YGuZgguxAIB/7IoIa///0Hg1HEHXX/D/4SzqN+obrrrrp6euunp65mCC9MENddddcdDGtfrX1DNddddPT1109PXMwQWpghrrrrrrrrw"
