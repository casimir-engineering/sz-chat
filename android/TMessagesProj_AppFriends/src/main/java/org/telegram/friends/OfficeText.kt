package org.telegram.friends

import android.util.Xml
import org.xmlpull.v1.XmlPullParser
import java.io.FilterInputStream
import java.io.InputStream
import java.time.LocalDateTime
import java.util.zip.ZipFile

/** The text of a Word, Excel or PowerPoint file, or null if [zip] is something else. */
internal fun officeText(zip: ZipFile): Inside? {
    val out = Collected()
    var stopped = false
    val pack = Pack(zip)
    val names = zip.entries().asSequence().map { it.name }.toList()
    try { when {
        zip.getEntry("word/document.xml") != null -> {
            pack.read("word/document.xml", out)
            for ((part, title) in listOf("header" to "Header", "footer" to "Footer", "footnotes" to "Footnotes", "endnotes" to "Endnotes", "comments" to "Comments"))
                for (name in names.filter { it.matches(Regex("word/$part\\d*\\.xml")) }.sorted()) out.titled(title) { pack.read(name, out) }
        }
        zip.getEntry("ppt/presentation.xml") != null -> {
            val places = pack.links("ppt/presentation.xml")
            pack.ids("ppt/presentation.xml", "sldId").mapNotNull(places::get).distinct().forEachIndexed { index, slide ->
                out.titled("Slide ${index + 1}", always = true) { pack.read(slide, out) }
                pack.links(slide).values.firstOrNull { "/notesSlides/" in it }?.let { notes -> out.titled("Notes for slide ${index + 1}") { pack.read(notes, out) } }
            }
        }
        zip.getEntry("xl/workbook.xml") != null -> pack.sheets(out)
        else -> return null
    } } catch (_: Enough) { stopped = true }
    val text = out.text.toString().trim()
    if (text.isEmpty()) return Inside.Closed(if (stopped) "Too large to be read on this phone." else "There is no text in this file.")
    val more = names.any { name -> listOf("/media/", "/charts/", "/diagrams/").any { it in name } }
    return Inside.Words(text, if (more) "Pictures and charts in it don’t go along." else "", stopped)
}

/** There is more in the file than anyone could send. */
private class Enough : Exception()

private class Collected {
    val text = StringBuilder()
    fun add(more: String) { if (text.length + more.length > 5_000_000) throw Enough() else text.append(more) }
    fun titled(title: String, always: Boolean = false, fill: () -> Unit) {
        val before = text.length
        add("\n\n[$title]\n")
        val start = text.length
        fill()
        if (!always && text.substring(start).isBlank()) text.setLength(before)
    }
    /** The end of a cell: what is in it stays in one line. */
    fun cell(from: Int) {
        val inside = text.substring(from.coerceAtMost(text.length)).trim().replace('\n', ' ')
        text.setLength(from.coerceAtMost(text.length))
        add(inside + "\t")
    }
}

/** The parts of [zip]. A small file can unpack to an endless one, so all of them together only give so much. */
private class Pack(private val zip: ZipFile) {
    private var left = 100L * 1024 * 1024
    fun open(name: String): InputStream? = zip.getEntry(name)?.let { entry ->
        object : FilterInputStream(zip.getInputStream(entry)) {
            private fun count(read: Int) = read.also { left -= it.coerceAtLeast(0); if (left < 0) throw Enough() }
            override fun read() = super.read().also { if (it >= 0) count(1) }
            override fun read(b: ByteArray, off: Int, len: Int) = count(super.read(b, off, len))
        }
    }
}

private fun <T> Pack.parse(name: String, use: (XmlPullParser) -> T): T? = open(name)?.let { part ->
    part.use { input -> use(Xml.newPullParser().apply { setFeature(XmlPullParser.FEATURE_PROCESS_NAMESPACES, false); setInput(input, null) }) }
}

private val XmlPullParser.local get() = name.substringAfterLast(':')
private inline fun XmlPullParser.each(act: (Int) -> Unit) { while (true) { val event = next(); if (event == XmlPullParser.END_DOCUMENT) return; act(event) } }

/** Text in paragraphs and tables, as Word and PowerPoint write it. */
private fun Pack.read(name: String, out: Collected) = parse(name) { xml ->
    var run = 0
    var words = false
    // Older programs get a second version of some parts, with the same text.
    var twice = 0
    val cells = ArrayDeque<Int>()
    xml.each { event ->
        when (event) {
            XmlPullParser.START_TAG -> when (xml.local) {
                "Fallback" -> twice++
                "r", "fld" -> run++
                "t" -> words = run > 0
                "tab" -> if (run > 0 && twice == 0) out.add("\t")
                "br", "cr" -> if (twice == 0) out.add("\n")
                "tc" -> cells.addLast(out.text.length)
            }
            XmlPullParser.TEXT -> if (words && twice == 0) out.add(xml.text)
            XmlPullParser.END_TAG -> when (xml.local) {
                "Fallback" -> twice--
                "r", "fld" -> run--
                "t" -> words = false
                "p" -> if (twice == 0) out.add("\n")
                "tc" -> cells.removeLastOrNull()?.let(out::cell)
                "tr" -> out.add("\n")
            }
        }
    }
}

/** The parts of the file that [name] points to, by the ids it uses for them. */
private fun Pack.links(name: String): Map<String, String> {
    val folder = name.substringBeforeLast('/')
    val found = mutableMapOf<String, String>()
    parse("$folder/_rels/${name.substringAfterLast('/')}.rels") { xml ->
        xml.each { event ->
            if (event == XmlPullParser.START_TAG && xml.local == "Relationship" && xml.getAttributeValue(null, "TargetMode") != "External") {
                val target = xml.getAttributeValue(null, "Target").orEmpty()
                val path = mutableListOf<String>()
                for (step in (if (target.startsWith("/")) target else "$folder/$target").split('/')) when (step) { "", "." -> Unit; ".." -> path.removeLastOrNull(); else -> path += step }
                found[xml.getAttributeValue(null, "Id").orEmpty()] = path.joinToString("/")
            }
        }
    }
    return found
}

private fun XmlPullParser.linked() = (0 until attributeCount).firstOrNull { getAttributeName(it).endsWith(":id") }?.let(::getAttributeValue)

private fun Pack.ids(name: String, tag: String): List<String> = buildList {
    parse(name) { xml -> xml.each { if (it == XmlPullParser.START_TAG && xml.local == tag) xml.linked()?.let(::add) } }
}

/** The sheets of an Excel file: a line for each row, with its number, and a tab between the cells. */
private fun Pack.sheets(out: Collected) {
    val shared = ArrayList<String>()
    var kept = 0L
    parse("xl/sharedStrings.xml") { xml ->
        val text = StringBuilder()
        var words = false
        var sound = 0
        xml.each { event ->
            when (event) {
                XmlPullParser.START_TAG -> when (xml.local) { "si" -> text.setLength(0); "rPh" -> sound++; "t" -> words = sound == 0 }
                XmlPullParser.TEXT -> if (words) text.append(xml.text)
                XmlPullParser.END_TAG -> when (xml.local) { "rPh" -> sound--; "t" -> words = false
                    "si" -> { kept += text.length; if (kept > 10_000_000) throw Enough(); shared += text.toString() } }
            }
        }
    }
    // Which looks show a number as a day or a time.
    val days = mutableListOf<Boolean>()
    parse("xl/styles.xml") { xml ->
        val own = mutableMapOf<Int, Boolean>()
        var cells = false
        xml.each { event ->
            if (event == XmlPullParser.START_TAG) when (xml.local) {
                "numFmt" -> own[xml.getAttributeValue(null, "numFmtId")?.toIntOrNull() ?: -1] = xml.getAttributeValue(null, "formatCode").orEmpty()
                    .replace(Regex("\"[^\"]*\"|\\\\.|\\[(?![hms]+])[^]]*]"), "").substringBefore(';').any { it in "ymdhsYMDHS" }
                "cellXfs" -> cells = true
                "xf" -> if (cells) (xml.getAttributeValue(null, "numFmtId")?.toIntOrNull() ?: 0).let { days += own[it] ?: (it in 14..22 || it in 27..36 || it in 45..47 || it in 50..58) }
            } else if (event == XmlPullParser.END_TAG && xml.local == "cellXfs") cells = false
        }
    }
    val places = links("xl/workbook.xml")
    var since1904 = false
    val sheets = mutableListOf<Pair<String, String>>()
    parse("xl/workbook.xml") { xml ->
        xml.each { event ->
            if (event == XmlPullParser.START_TAG) when (xml.local) {
                "workbookPr" -> since1904 = xml.getAttributeValue(null, "date1904") in setOf("1", "true")
                "sheet" -> places[xml.linked()]?.let { sheets += (xml.getAttributeValue(null, "name").orEmpty() + if (xml.getAttributeValue(null, "state").orEmpty().endsWith("idden")) " (hidden)" else "") to it }
            }
        }
    }
    fun day(value: String): String {
        val number = value.toDoubleOrNull()?.takeIf { it >= 0 && it < 2_958_466 } ?: return value
        val seconds = Math.round(number * 86_400)
        if (number < 1) return "%d:%02d:%02d".format(seconds / 3600, seconds / 60 % 60, seconds % 60)
        // Excel counts a 29 February 1900 that never was.
        val moment = (if (since1904) LocalDateTime.of(1904, 1, 1, 0, 0) else LocalDateTime.of(1899, 12, if (number < 60) 31 else 30, 0, 0)).plusSeconds(seconds)
        return if (seconds % 86_400 == 0L) moment.toLocalDate().toString() else moment.toString().replace('T', ' ')
    }
    for ((title, place) in sheets) out.titled("Sheet $title. Each line starts with the number of its row.", always = true) {
        parse(place) { xml ->
            var kind = ""
            var style = 0
            var column = 0
            var next = 0
            var last = -1
            var row = 0
            val value = StringBuilder()
            var words = false
            var filled = false
            xml.each { event ->
                when (event) {
                    XmlPullParser.START_TAG -> when (xml.local) {
                        "row" -> { row = xml.getAttributeValue(null, "r")?.toIntOrNull() ?: (row + 1); next = 0; last = -1; filled = false }
                        "c" -> {
                            kind = xml.getAttributeValue(null, "t").orEmpty()
                            style = xml.getAttributeValue(null, "s")?.toIntOrNull() ?: 0
                            column = xml.getAttributeValue(null, "r")?.takeWhile { it in 'A'..'Z' }?.fold(0) { sum, letter -> sum * 26 + (letter - 'A' + 1) }?.minus(1)?.takeIf { it in 0..16_383 } ?: (last + 1)
                            last = column
                            value.setLength(0)
                        }
                        "v", "t" -> words = true
                    }
                    XmlPullParser.TEXT -> if (words) value.append(xml.text)
                    XmlPullParser.END_TAG -> when (xml.local) {
                        "v", "t" -> words = false
                        "c" -> if (value.isNotEmpty()) {
                            if (!filled) { out.add("$row\t"); filled = true }
                            if (column > next) out.add("\t".repeat(column - next))
                            val text = value.toString()
                            out.add(when (kind) {
                                "s" -> text.trim().toIntOrNull()?.let(shared::getOrNull) ?: text
                                "b" -> if (text == "1") "TRUE" else "FALSE"
                                "", "n" -> if (days.getOrNull(style) == true) day(text) else text
                                else -> text
                            }.replace('\n', ' ').replace('\t', ' '))
                            next = column
                        }
                        "row" -> if (filled) out.add("\n")
                    }
                }
            }
        }
    }
}
