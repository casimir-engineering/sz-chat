package org.telegram.friends

import android.content.Context
import android.content.Intent
import android.graphics.SurfaceTexture
import android.os.Handler
import android.os.HandlerThread
import android.os.Looper
import android.os.SystemClock
import android.util.Log
import android.view.Surface
import androidx.compose.runtime.*
import androidx.core.content.edit
import org.json.JSONObject
import java.util.concurrent.atomic.AtomicBoolean

// Exists only during one accepted call. Dropping this object revokes all
// outstanding consent requests, codec callbacks and references to frames.
internal class CallVideo(
    private val context: Context,
    private val fail: (String) -> Unit,
    private val stopped: () -> Unit,
    private val allowSend: Boolean = true,
    val conferenceMedia: Boolean = false,
    probe: () -> CodecHardware = ::discoverHardware,
) {
    private var hardware = CodecHardware(emptyMap(), emptyMap())
    private var support = hardware.capabilities
    private var transmit by mutableStateOf<Coding?>(null)
    @Volatile private var receive: Coding? = null
    val ready get() = transmit != null
    var canReceive by mutableStateOf(false)
        private set
    var source by mutableStateOf(Source.Off)
        private set
    var interrupted by mutableStateOf(Source.Off)
        private set
    var offer by mutableStateOf(RemoteOffer(), referentialEqualityPolicy())
        private set
    var sources by mutableStateOf(VideoSources())
        private set
    private var lastRendered = 0L
    private var reconnecting = false
    private var resumeUntil = 0L
    val remote get() = offer.source
    var galleryAvailable by mutableStateOf(false)
        private set
    var gallery by mutableStateOf<GallerySession?>(null)
        private set
    val viewing get() = offer.viewing || gallery != null
    var controlsHidden by mutableStateOf(false)
        private set
    fun toggleControls() {
        controlsHidden = viewing && !controlsHidden
    }
    private var screensHidden = false
    var front by mutableStateOf(true)
        private set
    var awaiting by mutableStateOf(Source.Off)
        private set
    var localShape by mutableStateOf<VideoShape?>(null)
        private set
    var remoteShape by mutableStateOf<VideoShape?>(null)
        private set
    var sharing by mutableStateOf(false)
        private set
    private val preferences = context.getSharedPreferences("call_settings", Context.MODE_PRIVATE)
    var textPriority by mutableStateOf(preferences.getBoolean("text_priority", true))
        private set

    fun prioritizeText(enabled: Boolean) {
        if (disposed || enabled == textPriority) return
        textPriority = enabled
        preferences.edit { putBoolean("text_priority", enabled) }
        if (source != Source.Screen) return
        val active = publisher ?: return
        sender.post { active.textPriority = enabled }
    }
    val prompt get() = awaiting != Source.Off
    private var disposed = false
    private val main = Handler(Looper.getMainLooper())
    private val thread = HandlerThread("Private video").also { it.start() }
    private val handler = Handler(thread.looper)
    // Camera2 reconfiguration and encoder teardown can block for hundreds
    // of milliseconds. Keep the remote decoders and gallery off that queue.
    private val publishing = lazy(LazyThreadSafetyMode.NONE) {
        Handler(HandlerThread("Private publisher").also { it.start() }.looper)
    }
    private val sender by publishing
    private var txStart = 0L
    private var txFrames = 0
    private var publisher: VideoPublisher? = null
    private var plan = VideoPlan()
    var sendingPaused by mutableStateOf(false)
        private set
    private var latest = OutgoingFrames(plan)
    private val requestKey = AtomicBoolean(false)
    private var lastRequest = -1000L
    private var grant: ProjectionService.Grant? = null
    private var announceOff = false
    private var lastFeedback = 0L
    private val decoding = AtomicBoolean()
    private val skipped = AtomicBoolean()
    @Volatile private var decoder: CallDecoder? = null

    init {
        handler.post {
            val detected = runCatching(probe).getOrNull() ?: return@post
            main.post {
                if (!disposed) {
                    hardware = if (allowSend) detected else detected.copy(encoders = emptyMap())
                    support = hardware.capabilities
                }
            }
        }
    }

    private fun removeCodec(type: Coding, encoder: Boolean) {
        if (disposed) return
        support = support.failed(type, encoder)
        if (encoder && transmit == type) {
            latest.block()
            if (support.send.isEmpty()) {
                transmit = null
                stop()
                fail("No compatible video encoder is available. The voice call can continue.")
                stopped()
            }
        } else if (!encoder && receive == type) {
            remoteShape = null
            if (support.receive.isEmpty()) {
                receive = null
                offered(Source.Off)
                fail("This device couldn’t display the video. The voice call can continue.")
            }
        }
    }

    fun viewGroup(expected: VideoSources) {
        if (disposed || reconnecting || !galleryAvailable || expected !== sources ||
            sources.available.isEmpty() || viewing || support.receive.isEmpty()) return
        // A prior individual selection or gesture must not become the
        // selected publisher when the group session closes.
        sources = sources.choose(null)
        screensHidden = false
        offer = RemoteOffer()
        gallery = GallerySession(main, handler, hardware.decoders, { requestKey.set(true) },
            { removeCodec(it, false) })
        lastRequest = -1000L
        requestKey.set(true)
    }

    fun view(expected: RemoteOffer) {
        if (disposed || receive == null || viewing) return
        val selected = offer.allow(expected, source)
        if (!selected.viewing) return
        if (selected.source == Source.Screen) screensHidden = false
        lateinit var active: CallDecoder
        active = CallDecoder(handler, hardware.decoders, { shape ->
            main.post {
                if (decoder === active) {
                    lastRendered = SystemClock.elapsedRealtime()
                    remoteShape = shape
                }
            }
        }, { if (decoder === active) requestKey.set(true) }, { decoder === active && receive == it },
            { type -> main.post { if (decoder === active) removeCodec(type, false) } })
        decoder = active
        offer = selected
        lastRendered = SystemClock.elapsedRealtime()
        main.postDelayed(checkPicture, STALE_VIDEO_MS)
        lastRequest = -1000L
        requestKey.set(true)
    }

    private val checkPicture = object : Runnable {
        override fun run() {
            if (disposed || decoder == null) return
            val wait = STALE_VIDEO_MS - (SystemClock.elapsedRealtime() - lastRendered)
            if (wait <= 0) {
                remoteShape = null
                requestKey.set(true)
            }
            main.postDelayed(this, if (wait > 0) wait else STALE_VIDEO_MS)
        }
    }

    fun showScreen(expected: RemoteOffer, group: Boolean, visible: Boolean) {
        if (disposed || prompt || reconnecting || viewing || expected !== offer) return
        if (expected.autoScreen(sources, group, visible, screensHidden, source)) view(expected)
    }

    // Explicit Hide survives activity recreation and interruptions in the
    // stream. Closing a decoder during onPause is a separate operation.
    fun dismissVideo() {
        if (remote == Source.Screen || gallery != null) screensHidden = true
        hide()
    }

    fun hide() {
        controlsHidden = false
        main.removeCallbacks(checkPicture)
        gallery?.close()
        gallery = null
        val old = decoder
        decoder = null
        offer = offer.hide()
        remoteShape = null
        requestKey.set(false)
        if (old != null) handler.post { old.close() }
    }

    private fun offered(next: Source, publisher: String = "") {
        val updated = offer.update(next, publisher)
        if (updated === offer) return
        hide()
        offer = updated
    }

    fun choose(target: Publisher?) {
        if (disposed || !conferenceMedia || reconnecting || gallery != null) return
        val next = sources.choose(target)
        if (next === sources) return
        offered(Source.Off)
        sources = next
    }

    private fun resetViewing() {
        galleryAvailable = false
        hide()
        offered(Source.Off)
        sources = VideoSources()
    }

    // Keep the call and explicit publishing choice, but send no cached
    // frames or microphone samples to a newly connected mixer.
    fun suspendMedia() {
        if (reconnecting) return
        reconnecting = true
        resumeUntil = 0L
        resetViewing()
        latest.block()
        val paused = plan.copy(paused = true, probing = false)
        plan = paused
        sendingPaused = true
        val codec = transmit ?: return
        val active = publisher ?: return
        sender.post { active.feedback(codec, paused, false) }
    }

    private val clearInterruption = Runnable { interrupted = Source.Off }
    private val abandonPrompt = Runnable {
        if (awaiting != Source.Off) { awaiting = Source.Off; stopped() }
    }
    fun ask(mode: Source): Boolean {
        if (disposed || reconnecting || !ready || prompt || mode == Source.Off || source != Source.Off) return false
        awaiting = mode
        main.postDelayed(abandonPrompt, 60000)
        return true
    }

    fun result(mode: Source, granted: Boolean, data: Intent? = null) {
        if (disposed || awaiting != mode || mode == Source.Off) return
        main.removeCallbacks(abandonPrompt)
        awaiting = Source.Off
        if (!ready || reconnecting) return
        if (!granted) {
            if (mode == Source.Camera) fail("Camera access is required to start video.")
            return
        }
        interrupted = Source.Off
        if (mode == Source.Screen) hide()
        source = mode
        if (mode == Source.Camera) {
            front = true
            return
        }
        try {
            lateinit var next: ProjectionService.Grant
            next = ProjectionService.Grant(requireNotNull(data), { projection ->
                check(!disposed && grant === next)
                sharing = true
                val active = publisher()
                sender.post { active.startScreen(projection) }
            }, {
                if (grant === next && !disposed) {
                    val started = sharing
                    stop()
                    if (!started) fail("Couldn’t start screen sharing.")
                    stopped()
                }
            })
            grant = next
            ProjectionService.start(context, next)
        } catch (_: Exception) {
            stop()
            fail("Couldn’t start screen sharing.")
        }
    }

    private fun publisher(): VideoPublisher {
        discardPublisher()
        val slot = latest
        lateinit var active: VideoPublisher
        active = VideoPublisher(context, sender, source, hardware.encoders, requireNotNull(transmit), plan, slot::put, { codec ->
            main.post { if (publisher === active) removeCodec(codec, true) }
        }, { shape ->
            main.post { if (publisher === active) localShape = shape }
        }, {
            main.post {
                if (publisher === active) {
                    stop()
                    fail("Couldn’t start video on this device. The voice call can continue.")
                    stopped()
                }
            }
        })
        active.textPriority = textPriority
        publisher = active
        return active
    }

    private fun discardPublisher() {
        val old = publisher
        publisher = null
        latest = OutgoingFrames(plan)
        localShape = null
        if (old != null) sender.post { old.close() }
    }

    fun cameraPreview(texture: SurfaceTexture?) {
        if (disposed || source != Source.Camera) return
        if (texture == null) { discardPublisher(); return }
        val lens = front
        val active = publisher()
        sender.post { active.startCamera(lens, texture) }
    }

    fun rotate() {
        val active = publisher ?: return
        sender.post { active.refreshOrientation() }
    }

    fun switchCamera() {
        if (!disposed && source == Source.Camera) {
            discardPublisher()
            front = !front
        }
    }

    fun receiver(expected: RemoteOffer, surface: Surface?) {
        val active = decoder
        if (active == null || expected !== offer) { surface?.release(); return }
        remoteShape = null
        handler.post { if (decoder === active) active.attach(surface) else surface?.release() }
    }

    fun stop() {
        if (source != Source.Off) announceOff = true
        source = Source.Off
        txFrames = 0
        txStart = 0
        sharing = false
        discardPublisher()
        val old = grant
        grant = null
        if (old != null) ProjectionService.cancel(old)
    }

    fun append(fields: JSONObject) {
        if (disposed) return
        support.advertise(fields)
        if (conferenceMedia) gallery?.layout?.append(fields) ?: sources.append(fields)
        if (reconnecting) return
        if (announceOff) {
            fields.put("video_kind", "off")
            announceOff = false
        } else if (source != Source.Off && !plan.paused) latest.take()?.takeIf {
            it.coding == transmit && it.coding in support.send && it.source == source
        }?.put(fields)
        val now = SystemClock.elapsedRealtime()
        if (source != Source.Off) {
            // Frames submitted for transport, before network adaptation.
            if (txStart == 0L) txStart = now
            if (fields.has("video")) txFrames++
            val elapsed = now - txStart
            if (elapsed >= 2000) {
                val fps = (txFrames * 1000L + elapsed / 2) / elapsed
                Log.i("SZChat.Calls", "video tx source=${source.tag} frames=$txFrames fps=$fps " +
                    "stream=${plan.stream} targetKbps=${plan.kbps} paused=${plan.paused} probing=${plan.probing}")
                txStart = now
                txFrames = 0
            }
        }
        val refresh = if (gallery == null) 400L else 800L
        if (viewing && now - lastRequest >= refresh && requestKey.compareAndSet(true, false)) {
            lastRequest = now
            fields.put("video_request_idr", true)
        }
    }

    fun receive(fields: JSONObject) {
        if (disposed) return
        if (fields.opt("reconnecting") == true) {
            suspendMedia()
            return
        }
        val send = if (support.stale(fields, transmit, true)) transmit else support.selected(fields, true)
        // The first active poll after a handover may still be negotiating
        // codecs. Do not revoke an existing projection on that transient reply.
        if (reconnecting && send == null && source != Source.Off) {
            val now = SystemClock.elapsedRealtime()
            if (resumeUntil == 0L) resumeUntil = now + 4000
            if (now < resumeUntil) return
        }
        reconnecting = false
        val receiving = if (support.stale(fields, receive, false)) receive else support.selected(fields, false)
        canReceive = receiving != null
        if (receive != receiving) {
            receive = receiving
            remoteShape = null
            decoder?.let { player ->
                handler.post { player.reset() }
                requestKey.set(true)
            }
        }
        if (receiving == null && gallery == null) offered(Source.Off)
        val changed = transmit != send
        if (changed) {
            transmit = send
            if (send == null && source != Source.Off) {
                val previous = source
                stop()
                interrupted = previous
                main.removeCallbacks(clearInterruption)
                main.postDelayed(clearInterruption, 8000)
                stopped()
                if (disposed) return
            }
        }
        val prior = plan
        plan = VideoPlan.read(fields)
        sendingPaused = plan.paused
        val active = publisher
        if (active != null && send != null) {
            val idr = fields.optBoolean("video_request_idr")
            val now = SystemClock.elapsedRealtime()
            val next = plan
            val slot = latest
            val restart = changed || prior.paused != next.paused || (!prior.probing && next.probing)
            val epoch = if (restart) slot.block() else null
            if (changed || prior != next || idr || now - lastFeedback > 1000) {
                lastFeedback = now
                sender.post {
                    active.feedback(send, next, idr || restart)
                    if (epoch != null && !next.paused) slot.resume(epoch)
                }
            }
        }
        if (conferenceMedia) {
            val previous = sources.selected
            sources = sources.update(fields)
            galleryAvailable = fields.opt("video_gallery") == true && support.receive.isNotEmpty()
            val activeGallery = gallery
            if (activeGallery != null) {
                if (galleryAvailable && activeGallery.receive(fields, sources, support.receive)) return
                hide()
            }
            val next = sources.selected
            if (previous != next) offered(Source.Off)
            if (next == null || receiving == null || receiving !in support.receive) {
                offered(Source.Off)
                return
            }
            offered(next.kind, next.id)
        } else {
            if (receiving == null || receiving !in support.receive) return
            if (fields.has("video_kind")) offered(videoSource(fields.string("video_kind")))
        }
        // A hidden stream never reaches the decoder.
        val player = decoder ?: return
        val packet = ReceivedFrame.from(fields, receiving) ?: return
        if (!decoding.compareAndSet(false, true)) { skipped.set(true); requestKey.set(true); return }
        handler.post {
            try {
                if (decoder === player && receive == packet.coding) {
                    if (skipped.getAndSet(false)) player.lost()
                    player.receive(packet)
                }
            }
            finally { decoding.set(false) }
        }
    }

    fun close() {
        disposed = true
        main.removeCallbacks(clearInterruption)
        main.removeCallbacks(abandonPrompt)
        awaiting = Source.Off
        stop()
        resetViewing()
        if (publishing.isInitialized()) sender.looper.quitSafely()
        handler.post { thread.quitSafely() }
    }
}
