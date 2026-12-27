package org.telegram.friends

import android.os.Handler
import android.os.SystemClock
import android.view.Surface
import androidx.compose.runtime.*
import org.json.JSONObject
import java.util.concurrent.atomic.AtomicBoolean

// One accepted group viewing session. The set of participants can change,
// but the session never survives Hide, a handover or a period without video.
internal class GallerySession(
    private val main: Handler,
    private val handler: Handler,
    private val devices: Map<Coding, CodecRef>,
    private val requestKey: () -> Unit,
    private val failed: (Coding) -> Unit,
) {
    var layout by mutableStateOf(GalleryLayout())
        private set
    val tiles = mutableStateListOf<GalleryTile>()
    var capacity by mutableIntStateOf(GALLERY_LIMIT)
        private set
    private var lastPicture = SystemClock.elapsedRealtime()
    private var closed = false

    // Texture updates run on the UI thread. Count only current tiles that
    // consumed a fresh frame within one second, without logging identities.
    fun presented(tile: GalleryTile): Int {
        val now = SystemClock.elapsedRealtime()
        tile.lastPresented = now
        return tiles.count { now - it.lastPresented < 1000 }
    }

    fun select(next: GalleryLayout, directory: VideoSources) {
        if (closed || next == layout || next.updated(directory) != next) return
        layout = next
        val pin = next.featured(directory)
        if (pin != null) remove { it.publisher != pin }
        requestKey()
    }

    private inline fun remove(predicate: (GalleryTile) -> Boolean) {
        for (index in tiles.lastIndex downTo 0) {
            if (predicate(tiles[index])) tiles.removeAt(index).close()
        }
    }

    private fun failure(tile: GalleryTile, codec: Coding) {
        if (closed || tile !in tiles) return
        // Some devices can open just one or two hardware decoders. Keep the
        // working ones and let the user pin any other publisher individually.
        if (tiles.size > 1) capacity = minOf(capacity, tiles.size - 1)
        else failed(codec)
        remove { it === tile }
    }

    private fun add(publisher: Publisher, now: Long): GalleryTile {
        val next = GalleryTile(publisher, handler, main, devices, now, requestKey, { lastPicture = it }, ::failure)
        tiles.add(next)
        return next
    }

    fun receive(fields: JSONObject, directory: VideoSources, codecs: Set<Coding>): Boolean {
        if (closed || directory.available.isEmpty() || codecs.isEmpty()) return false
        val now = SystemClock.elapsedRealtime()
        if (now - lastPicture >= GALLERY_EXPIRY_MS) return false
        layout = layout.updated(directory)
        val visible = layout.visible(directory, fields.string("video_source"))
        remove {
            it.publisher !in visible ||
                now - it.lastPicture >= GALLERY_EXPIRY_MS || (it.codec != null && it.codec !in codecs)
        }
        for (tile in tiles) {
            if (tile.clearStalePicture(now)) requestKey()
        }
        // Secondary streams are sparse. A poll without a frame is normal,
        // and must not destroy the decoder's reference frames.
        val extras = fields.optJSONArray("video_tiles")
        val count = if (visible.size <= 1) 0 else minOf(GALLERY_LIMIT - 1, extras?.length() ?: 0)
        var seen = 0
        for (index in 0..count) {
            val row = if (index == 0) fields else extras?.optJSONObject(index - 1) ?: continue
            val publisher = layout.publisher(row, directory) ?: continue
            if (publisher !in visible) continue
            val i = tiles.indexOfFirst { it.publisher == publisher }
            if (i >= 0 && seen and (1 shl i) != 0) continue
            val packet = galleryPacket(row, codecs) ?: continue
            val tile = if (i >= 0) tiles[i] else {
                if (tiles.size >= capacity) continue
                add(publisher, now)
            }
            seen = seen or (1 shl if (i >= 0) i else tiles.lastIndex)
            tile.receive(packet)
        }
        return true
    }

    fun close() {
        closed = true
        remove { true }
    }
}

// One texture and codec per publisher, with at most one frame in flight.
// All decoder work stays off the audio poll and is invalidated synchronously.
internal class GalleryTile(
    val publisher: Publisher,
    private val handler: Handler,
    main: Handler,
    devices: Map<Coding, CodecRef>,
    now: Long,
    requestKey: () -> Unit,
    rendered: (Long) -> Unit,
    failed: (GalleryTile, Coding) -> Unit,
) {
    var shape by mutableStateOf<VideoShape?>(null)
        private set
    var lastPicture = now
        private set
    var lastPresented = -1000L
    fun clearStalePicture(now: Long): Boolean {
        if (shape == null || now - lastPicture < STALE_VIDEO_MS) return false
        shape = null
        return true
    }
    @Volatile var codec: Coding? = null
        private set
    @Volatile private var closed = false
    private val arriving = PictureQueue()
    private var missed = false
    // The tile is created by its first frame. Preserve that key until
    // Compose supplies a texture to avoid a second four-stream IDR burst.
    private var attached = false
    private var firstKey: ReceivedFrame? = null
    private val player = CallDecoder(handler, devices, { displayed ->
        main.post {
            if (!closed) {
                shape = displayed
                lastPicture = SystemClock.elapsedRealtime()
                rendered(lastPicture)
            }
        }
    }, { if (!closed) requestKey() }, { !closed && codec == it }, { type ->
        main.post { if (!closed && codec == type) failed(this, type) }
    })

    fun attach(surface: Surface?) {
        shape = null
        handler.post {
            if (!closed) {
                attached = surface != null
                player.attach(surface, firstKey)
                firstKey = null
            } else surface?.release()
        }
    }

    fun receive(packet: ReceivedFrame) {
        if (closed) return
        val entry = arriving.take(packet.key == true)
        if (entry == PictureQueue.Entry.Full) return
        codec = packet.coding
        handler.post {
            try {
                if (!closed) {
                    if (!attached) {
                        if (packet.key == true) {
                            firstKey = packet
                            missed = false
                        } else missed = true
                    } else {
                        if ((missed || entry == PictureQueue.Entry.AfterLoss) && packet.key != true) player.lost()
                        missed = false
                        player.receive(packet)
                    }
                }
            } finally { arriving.done() }
        }
    }

    fun close() {
        closed = true
        handler.post { player.close() }
    }
}
