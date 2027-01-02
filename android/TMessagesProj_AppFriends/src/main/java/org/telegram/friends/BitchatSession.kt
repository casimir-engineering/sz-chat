package org.telegram.friends

import android.annotation.SuppressLint
import android.app.Application
import android.bluetooth.BluetoothManager
import android.os.SystemClock
import app.shenzhen.friends.plugin.FriendsException
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.TimeoutCancellationException
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.util.Base64

internal data class BitchatLine(val id: String, val nickname: String, val text: String, val mine: Boolean)

internal data class BitchatState(
    val account: String = "",
    val joined: Boolean = false,
    val peers: Int = 0,
    val linkTooSmall: Boolean = false,
    val error: String? = null,
    val messages: List<BitchatLine> = emptyList(),
    val sendRevision: Long = 0,
    val joinRevision: Long = 0,
)

internal interface BitChatSendPermit {
    fun allowed(): Boolean
    fun submit(action: () -> Boolean?): Boolean?
}

internal interface BitChatPublicLink {
    val address: String
    val capacity: Int
    val readyForPublic: Boolean
    fun offerPublic(packets: List<ByteArray>, permit: BitChatSendPermit): Boolean
}

internal interface BitchatTraffic {
    fun canUseRadio(): Boolean
    fun linksChanged(links: List<BitChatPublicLink>)
    suspend fun receive(source: BitChatPublicLink, packet: ByteArray)
}

/** The explicit, foreground public session. MeshRelay owns the shared GATT adapter. */
internal object BitchatSession {
    private const val CAPABILITY = "bitchat.public.v1"
    private const val ANNOUNCE_REFRESH_MS = 5 * 60 * 1_000L
    private val scope = CoroutineScope(SupervisorJob() + MeshRelay.dispatcher)
    private val turn = Mutex()
    private val gate = Any()
    private val mutableState = MutableStateFlow(BitchatState())
    val state: StateFlow<BitchatState> = mutableState

    @Volatile private var active: Session? = null
    private var lastConnection = -1L
    private var nextVisibility = 0L

    fun useAccount(account: String) {
        synchronized(gate) {
            if (mutableState.value.account == account) return
            active?.let { finish(it, null) }
            val current = mutableState.value
            mutableState.value = BitchatState(account = account, sendRevision = current.sendRevision,
                joinRevision = current.joinRevision)
        }
    }

    fun join(app: Application, nickname: String, profile: FriendsHost.ListProfile): Boolean {
        synchronized(gate) {
            if (active != null || mutableState.value.account != profile.account ||
                FriendsHost.listProfile.value != profile) return false
            val value = nickname.trim()
            val error = when {
                !validPublicText(value, 32, false) -> "Enter a nickname of up to 32 bytes."
                !MeshRelay.publicForeground.value -> "Open the tab to join."
                !MeshRelay.granted(app) -> "Allow nearby Bluetooth access to join."
                else -> radioProblem(app) ?: if (FriendsHost.agreed(CAPABILITY)) null
                    else "Nearby chat is unavailable."
            }
            if (error != null) {
                val current = mutableState.value
                mutableState.value = current.copy(error = error, joinRevision = current.joinRevision + 1)
                return false
            }
            mutableState.value = mutableState.value.copy(error = null)
            val connection = profile.generation
            if (connection != lastConnection) {
                lastConnection = connection
                nextVisibility = 0
            }
            val session = Session(app, value, profile, (++nextVisibility).toString())
            active = session
            session.job = scope.launch { session.run() }
            return true
        }
    }

    fun cancelPending() {
        synchronized(gate) {
            if (!mutableState.value.joined) active?.let { finish(it, null) }
        }
    }

    fun leave() {
        synchronized(gate) { active?.let { finish(it, null) } }
    }

    fun send(text: String, profile: FriendsHost.ListProfile): Boolean {
        synchronized(gate) {
            val session = active ?: return false
            if (!mutableState.value.joined || session.profile != profile ||
                FriendsHost.listProfile.value != profile) return false
            if (!validPublicText(text, 96, true)) {
                update(session) { copy(error = "Enter a message of up to 96 bytes.", sendRevision = sendRevision + 1) }
                return false
            }
            if (session.sendJob?.isActive == true) return false
            session.sendJob = scope.launch {
                try {
                    session.send(text)
                } finally {
                    synchronized(gate) {
                        session.sendJob = null
                        update(session) { copy(sendRevision = sendRevision + 1) }
                    }
                }
            }
            return true
        }
    }

    private fun update(session: Session, change: BitchatState.() -> BitchatState) {
        synchronized(gate) {
            val current = mutableState.value
            if (active === session && session.profile == FriendsHost.listProfile.value) mutableState.value = change(current)
        }
    }

    private fun finish(session: Session, error: String?) {
        synchronized(gate) {
            if (active !== session) return
            active = null
            MeshRelay.clearPublic(session)
            val current = mutableState.value
            mutableState.value = current.copy(joined = false, peers = 0, linkTooSmall = false, error = error,
                joinRevision = current.joinRevision + if (current.joined) 0 else 1)
            session.sendJob?.cancel()
            session.job.cancel()
        }
    }

    fun radioUnavailable(app: Application) {
        synchronized(gate) {
            active?.let { finish(it, radioProblem(app) ?: "Bluetooth is unavailable.") }
        }
    }

    @SuppressLint("MissingPermission")
    private fun radioProblem(app: Application): String? {
        if (!MeshRelay.granted(app)) return "Allow nearby Bluetooth access to join."
        val unavailable = "Bluetooth is unavailable."
        return runCatching {
            val adapter = app.getSystemService(BluetoothManager::class.java)?.adapter
            when {
                adapter == null -> unavailable
                !adapter.isEnabled -> "Turn on Bluetooth to join."
                !adapter.isMultipleAdvertisementSupported || adapter.bluetoothLeScanner == null ||
                    adapter.bluetoothLeAdvertiser == null -> unavailable
                else -> null
            }
        }.getOrDefault(unavailable)
    }

    private class Session(private val app: Application, private val nickname: String,
                          val profile: FriendsHost.ListProfile, private val visibility: String) : BitchatTraffic {
        private val helperGeneration = profile.generation
        lateinit var job: Job
        var sendJob: Job? = null
        private val helperLock = Mutex()
        private data class Announcement(val bytes: ByteArray, val createdAt: Long)

        private var announcement: Announcement? = null
        private var announceJob: Job? = null
        private var nearby = emptyMap<String, List<BitChatPublicLink>>()
        private val sendPermit = object : BitChatSendPermit {
            override fun allowed() = canUseRadio()
            override fun submit(action: () -> Boolean?): Boolean? = synchronized(gate) {
                if (canUseRadio()) action() else null
            }
        }
        private val announced = mutableMapOf<String, BitChatPublicLink>()

        fun cancelAnnounce() { announceJob?.cancel() }

        override fun canUseRadio(): Boolean {
            if (active !== this || FriendsHost.listProfile.value != profile ||
                !MeshRelay.publicForeground.value || !FriendsHost.ready.value ||
                FriendsHost.connectionGeneration.value != helperGeneration) return false
            if (MeshRelay.granted(app)) return true
            finish(this, "Allow nearby Bluetooth access to join.")
            return false
        }

        suspend fun run(): Unit = turn.withLock {
            var requested = false
            try {
                if (!canUseRadio()) return@withLock
                requested = true
                helper("bitchat_foreground", JSONObject().put("active", true))
                if (!canUseRadio()) return@withLock
                val hello = fetchAnnouncement()
                if (hello == null) {
                    finish(this, "Nearby chat is unavailable.")
                    return@withLock
                }
                synchronized(gate) {
                    if (!canUseRadio()) return@withLock
                    announcement = hello
                    MeshRelay.setPublic(this)
                    update(this) { copy(joined = true, error = null, joinRevision = joinRevision + 1) }
                }
                coroutineScope {
                    launch {
                        FriendsHost.connectionGeneration.first { it != helperGeneration }
                        finish(this@Session, "Nearby chat is unavailable.")
                    }
                    awaitCancellation()
                }
            } catch (error: TimeoutCancellationException) {
                finish(this, message(error))
            } catch (cancel: CancellationException) {
                throw cancel
            } catch (error: Exception) {
                finish(this, message(error))
            } finally {
                MeshRelay.clearPublic(this)
                cancelAnnounce()
                announcement = null
                nearby = emptyMap()
                announced.clear()
                if (requested) withContext(NonCancellable) {
                    helperLock.withLock {
                        if (FriendsHost.ready.value && FriendsHost.connectionGeneration.value == helperGeneration) {
                            runCatching { helper("bitchat_foreground", JSONObject().put("active", false)) }
                        }
                    }
                }
                finish(this, null)
            }
        }

        private suspend fun helper(kind: String, fields: JSONObject = JSONObject()): JSONObject =
            FriendsHost.callOnConnection(helperGeneration, kind, fields.put("generation", visibility), 2_000)

        private fun sessionLost(error: Exception): Boolean {
            val code = (error as? FriendsException)?.code
            if (code !in setOf("not_joined", "not_active", "busy", "not_allowed", "not_ready", "connection_lost"))
                return false
            finish(this, message(error))
            return true
        }

        private suspend fun fetchAnnouncement(): Announcement? {
            val reply = helper("bitchat_join", JSONObject().put("nickname", nickname))
            val packet = parsePackets(reply, 1)?.singleOrNull() ?: return null
            return Announcement(packet, SystemClock.elapsedRealtime())
        }

        private suspend fun freshAnnouncement(): Announcement? {
            val cached = announcement
            if (cached != null && SystemClock.elapsedRealtime() - cached.createdAt < ANNOUNCE_REFRESH_MS) return cached
            return fetchAnnouncement()?.also { if (canUseRadio()) announcement = it }
        }

        private fun offer(links: List<BitChatPublicLink>, frames: List<ByteArray>, required: Int): Boolean {
            val chosen = links.firstOrNull { it.capacity >= required && it.offerPublic(frames, sendPermit) } ?: return false
            announced[chosen.address] = chosen
            return true
        }

        override fun linksChanged(links: List<BitChatPublicLink>) {
            val hello = announcement?.takeIf { canUseRadio() } ?: return
            nearby = links.groupBy { it.address }.mapValues { (_, paths) -> paths.sortedByDescending { it.capacity } }
            val eligible = nearby.filterValues { it.first().capacity >= hello.bytes.size }
            announced.entries.removeAll { (address, link) -> eligible[address]?.firstOrNull() !== link }
            update(this) { copy(peers = eligible.size, linkTooSmall = links.isNotEmpty() && eligible.isEmpty()) }
            if (eligible.keys.all { it in announced } || announceJob?.isActive == true) return
            announceJob = scope.launch {
                helperLock.withLock {
                    if (!canUseRadio()) return@withLock
                    try {
                        val fresh = freshAnnouncement() ?: return@withLock
                        if (canUseRadio()) nearby.forEach { (address, paths) ->
                            if (address !in announced) offer(paths, listOf(fresh.bytes), fresh.bytes.size)
                        }
                    } catch (_: TimeoutCancellationException) {
                        // A subsequent link change or explicit send can retry the local helper.
                    } catch (cancel: CancellationException) {
                        throw cancel
                    } catch (error: Exception) {
                        sessionLost(error)
                    }
                }
            }
        }

        override suspend fun receive(source: BitChatPublicLink, packet: ByteArray) {
            if (!canUseRadio()) return
            helperLock.withLock {
                if (!canUseRadio() || !source.readyForPublic) return@withLock
                try {
                    val reply = helper("bitchat_receive", JSONObject().put("packet", Base64.getEncoder().encodeToString(packet)))
                    if (!canUseRadio() || !source.readyForPublic) return@withLock
                    parsePackets(reply, 4)?.takeIf { it.isNotEmpty() }?.let { source.offerPublic(it, sendPermit) }
                    parseLine(reply, false)?.let(::append)
                } catch (_: TimeoutCancellationException) {
                    // Radio ingress never interrupts composing a message with an error from a peer.
                } catch (cancel: CancellationException) {
                    throw cancel
                } catch (error: Exception) {
                    // Malformed or unsupported frames leave the local session intact.
                    sessionLost(error)
                }
            }
        }

        suspend fun send(text: String) {
            helperLock.withLock {
                if (!canUseRadio()) return@withLock
                if (nearby.isEmpty()) {
                    update(this) { copy(error = "No nearby peers are ready.") }
                    return@withLock
                }
                try {
                    val reply = helper("bitchat_send", JSONObject().put("text", text))
                    if (!canUseRadio()) return@withLock
                    val line = parseLine(reply, true)
                    val packet = parsePackets(reply, 1)?.singleOrNull()
                    if (line == null || packet == null) {
                        update(this) { copy(error = "Couldn’t prepare the message.") }
                        return@withLock
                    }
                    val hello = freshAnnouncement()
                    if (hello == null || !canUseRadio()) {
                        update(this) { copy(error = "Couldn’t prepare the message.") }
                        return@withLock
                    }
                    // A peer can join public atop a transit connection after we first announced.
                    // Queue the announcement before every explicit message as one bounded batch.
                    val frames = listOf(hello.bytes, packet)
                    val required = maxOf(hello.bytes.size, packet.size)
                    val eligible = nearby.values.filter { it.first().capacity >= required }
                    val accepted = eligible.count { offer(it, frames, required) }
                    if (accepted > 0) append(line)
                    else update(this) {
                        copy(error = if (nearby.isNotEmpty() && eligible.isEmpty())
                            "Nearby Bluetooth links are too small for this message."
                        else "No nearby peer could take the message.")
                    }
                } catch (error: TimeoutCancellationException) {
                    update(this) { copy(error = message(error)) }
                } catch (cancel: CancellationException) {
                    throw cancel
                } catch (error: Exception) {
                    if (!sessionLost(error)) update(this) { copy(error = message(error)) }
                }
            }
        }

        private fun append(line: BitchatLine) = update(this) {
            if (messages.any { it.id == line.id }) this
            else copy(messages = (messages + line).takeLast(100), error = if (line.mine) null else error)
        }
    }

    private fun parsePackets(reply: JSONObject, limit: Int): List<ByteArray>? {
        val packets = reply.optJSONArray("packets") ?: return null
        if (packets.length() > limit) return null
        return (0 until packets.length()).map { index ->
            val value = packets.opt(index) as? String ?: return null
            if (value.length !in 4..684) return null
            runCatching { Base64.getDecoder().decode(value) }.getOrNull()
                ?.takeIf { it.size in 22..512 } ?: return null
        }
    }

    private fun parseLine(reply: JSONObject, mine: Boolean): BitchatLine? {
        val line = reply.optJSONObject("line") ?: return null
        val id = line.opt("id") as? String ?: return null
        val nickname = line.opt("nickname") as? String ?: return null
        val text = line.opt("text") as? String ?: return null
        val nicknameLimit = if (mine) 32 else 255
        val textLimit = if (mine) 96 else 426
        if (id.length !in 1..128 || line.opt("mine") != mine ||
            !validPublicText(nickname, nicknameLimit, false) || !validPublicText(text, textLimit, true)) return null
        return BitchatLine(id, nickname, text, mine)
    }

    private fun message(error: Exception): String = when ((error as? FriendsException)?.code) {
        "invalid_nickname" -> "Enter a nickname of up to 32 bytes."
        "invalid_text" -> "Enter a message of up to 96 bytes."
        "busy" -> "Nearby chat is busy. Try again."
        else -> "Nearby chat is unavailable."
    }
}

internal fun validPublicText(value: String, maxBytes: Int, allowNewline: Boolean): Boolean =
    value.isNotBlank() && value.toByteArray(Charsets.UTF_8).size <= maxBytes &&
        value.codePoints().allMatch { code -> !Character.isISOControl(code) || allowNewline && code == 10 }
