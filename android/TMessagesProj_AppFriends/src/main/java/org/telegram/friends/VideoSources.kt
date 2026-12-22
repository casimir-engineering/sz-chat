package org.telegram.friends

import org.json.JSONObject

internal data class Publisher(val id: String, val name: String, val kind: Source) {
    val label get() = if (kind == Source.Screen) "Screen" else "Camera"
}

// Selection requests a stream from the mixer. It never grants permission
// to view it. An older poll can still return the previously focused source.
internal data class VideoSources(
    val available: List<Publisher> = emptyList(),
    val focus: String = "",
    val selected: Publisher? = null,
) {
    fun choose(target: Publisher?): VideoSources {
        if (target != null && target !in available) return this
        val next = target?.id.orEmpty()
        return if (next == focus) this else copy(focus = next, selected = null)
    }

    fun append(fields: JSONObject) { fields.put("video_focus", focus) }

    fun update(fields: JSONObject): VideoSources {
        val rows = fields.optJSONArray("video_sources")
        if (rows == null || rows.length() == 0) return if (available.isEmpty()) this else VideoSources()
        val active = fields.string("video_source")
        val kind = videoSource(fields.string("video_kind"))
        // These catalogs arrive with audio polls. Reuse every unchanged row
        // and the list itself while the speaker order and media are stable.
        var changed: MutableList<Publisher>? = null
        var current: Publisher? = null
        var focused = false
        for (index in 0 until rows.length()) {
            val row = rows.optJSONObject(index) ?: return VideoSources()
            val id = row.string("id")
            val source = videoSource(row.string("kind"))
            if (id.isBlank() || source == Source.Off) return VideoSources()
            val name = row.string("name").ifBlank {
                if (active == id) fields.string("video_source_name") else ""
            }.trim().ifBlank { "Participant" }
            val prior = available.getOrNull(index)
            val option = if (prior != null && prior.id == id && prior.kind == source && prior.name == name) {
                prior
            } else {
                if (changed == null) changed = available.take(index).toMutableList()
                Publisher(id, name, source)
            }
            changed?.add(option)
            if (id == focus) focused = true
            if (id == active && source == kind) current = option
        }
        val sources = changed ?: if (available.size == rows.length()) available else available.take(rows.length())
        if (changed != null && sources.mapTo(hashSetOf()) { it.id }.size != sources.size) return VideoSources()
        val next = if (focused) focus else ""
        if (focused && next != active) current = null
        if (sources === available && next == focus && current === selected) return this
        return VideoSources(sources, next, current)
    }
}
