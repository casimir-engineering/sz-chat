package org.telegram.friends

import org.json.JSONObject

internal const val GALLERY_LIMIT = 4
internal const val GALLERY_EXPIRY_MS = 4500L

// This is a local display choice, never a grant to publish. A pin must
// describe the same source through the entire lifetime of the catalog row.
internal data class GalleryLayout(val pin: Publisher? = null, val grid: Boolean = false) {
    fun updated(directory: VideoSources) = if (pin != null && pin !in directory.available) GalleryLayout() else this
    fun featured(directory: VideoSources): Publisher? = pin ?: if (grid) null
        else directory.available.singleOrNull { it.kind == Source.Screen }

    // A catalog can be larger than the gallery. Retire replaced tiles even
    // if the participant still appears in the chooser.
    fun visible(directory: VideoSources, primaryId: String): List<Publisher> {
        featured(directory)?.let { return listOf(it) }
        val primary = directory.available.firstOrNull { it.id == primaryId } ?: return emptyList()
        if (directory.available.size <= GALLERY_LIMIT) return directory.available
        return buildList {
            add(primary)
            for (source in directory.available) {
                if (source != primary) add(source)
                if (size == GALLERY_LIMIT) break
            }
        }
    }

    fun append(fields: JSONObject) {
        fields.put("video_gallery", true)
        fields.put("video_focus", pin?.id.orEmpty())
        if (grid && pin == null) fields.put("video_grid", true)
    }

    // An old poll may return the previous primary or an extra tile just after
    // a pin. Reject stale identities before reading any encoded payload.
    fun publisher(row: JSONObject, directory: VideoSources): Publisher? {
        val id = row.opt("video_source") as? String ?: return null
        val target = featured(directory)
        if (target != null && target.id != id) return null
        val entry = directory.available.firstOrNull { it.id == id } ?: return null
        return entry.takeIf { it.kind.tag == row.opt("video_kind") &&
            (row.opt("video_source_name") as? String)?.trim() == it.name }
    }
}

internal fun galleryPacket(row: JSONObject, codecs: Set<Coding>): ReceivedFrame? {
    val codec = Coding.parse(row.string("video_codec"))?.takeIf { it in codecs } ?: return null
    if (row.opt("video_rotation") !is Number) return null
    return ReceivedFrame.from(row, codec)?.takeIf { it.key != null && it.size != null && validRotation(it.degrees) }
}
