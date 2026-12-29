package org.telegram.friends

import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.net.Uri
import java.math.BigDecimal
import org.json.JSONObject

/** An address or coordinates in a message. [text]: as it stands there. [query]: what a map is asked for. [point]: only of coordinates. */
internal data class MessagePlace(val text: String, val query: String, val point: String? = null)

/** What the library found in the words of [said], a message or its translation, in the order in which it stands there. Not what is in the quote above them. */
internal fun placesOf(said: JSONObject?): List<MessagePlace> = said?.entries("places").orEmpty().take(200).mapNotNull(::placeOf)

/** Where [place] stands in [text] from [from] on, or -1. "1 Main Street" doesn't stand in "21 Main Street". */
internal fun placeIn(text: String, place: String, from: Int): Int {
    fun joined(at: Int) = at in 1 until text.length && plain(text[at - 1]) && plain(text[at])
    var start = text.indexOf(place, from)
    while (start >= 0 && (joined(start) || joined(start + place.length))) start = text.indexOf(place, start + 1)
    return start
}

// Scripts that are written with blanks between the words. In Chinese or Japanese an address stands between other words.
private fun plain(sign: Char) = sign.isDigit() || sign.isLetter() && sign.code < 0x530

private fun placeOf(place: JSONObject): MessagePlace? {
    val text = place.string("text")
    val lat = place.optDouble("lat")
    val lon = place.optDouble("lon")
    val point = if (lat in -90.0..90.0 && lon in -180.0..180.0) "${degrees(lat)},${degrees(lon)}" else null
    return if (text.isBlank()) null else MessagePlace(text, place.string("query").ifBlank { text }, point)
}

// Never as 1.0E-5, which no map reads.
private fun degrees(value: Double) = BigDecimal.valueOf(value).toPlainString()

/** Shows [place] in the map app of the person, or lets them choose one. Without any, on a map in the browser. */
internal fun openPlace(context: Context, place: MessagePlace) {
    val point = place.point
    val map = if (point != null) "geo:$point?q=$point" else "geo:0,0?q=${Uri.encode(place.query)}"
    try {
        context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(map)))
    } catch (_: ActivityNotFoundException) {
        openLink(context, "https://www.bing.com/maps?q=" + Uri.encode(point ?: place.query))
    }
}

/** What was chosen from a message, for a map. Null for what can't be a place. */
internal fun chosenPlace(chosen: String): MessagePlace? = chosen.trim().replace(Regex("""\s+"""), " ")
    .takeIf { it.length in 2..150 && it.any(Char::isLetterOrDigit) }?.let { MessagePlace(it, it) }
