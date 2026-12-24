package org.telegram.friends

import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId
import java.time.ZonedDateTime
import java.time.format.TextStyle
import java.time.temporal.ChronoUnit
import java.util.Locale

// The library labels ordinary chats itself. These are its rules for the rows and messages it leaves to us.
private fun moment(ms: Long): ZonedDateTime? =
    if (ms <= 0) null else runCatching { Instant.ofEpochMilli(ms).atZone(ZoneId.systemDefault()) }.getOrNull()

internal fun chatDay(ms: Long): LocalDate? = moment(ms)?.toLocalDate()

/** "14:32". */
internal fun clockLabel(ms: Long): String =
    moment(ms)?.let { String.format(Locale.ROOT, "%02d:%02d", it.hour, it.minute) }.orEmpty()

/** "Today", "Yesterday", a weekday within six days, "3 Oct" this year, "3 Oct 2025" otherwise. */
internal fun dayLabel(day: LocalDate): String {
    val today = LocalDate.now()
    val date = "${day.dayOfMonth} ${day.month.getDisplayName(TextStyle.SHORT, Locale.ENGLISH)}"
    return when (ChronoUnit.DAYS.between(day, today)) {
        0L -> "Today"
        1L -> "Yesterday"
        in 2L..6L -> day.dayOfWeek.getDisplayName(TextStyle.FULL, Locale.ENGLISH)
        else -> if (day.year == today.year) date else "$date ${day.year}"
    }
}

/** For a chat list: the time today, otherwise the day. */
internal fun chatTime(ms: Long): String {
    val day = chatDay(ms) ?: return ""
    return if (day == LocalDate.now()) clockLabel(ms) else dayLabel(day)
}
