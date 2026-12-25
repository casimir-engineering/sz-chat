package org.telegram.friends

import android.content.Context
import org.json.JSONArray
import org.json.JSONObject

/** What a tool call does: look, change something that can be undone, ask first, or show a page afterwards. */
internal enum class ToolKind { LOOK, UNDO, ASK, OPEN }

/** Told to the model, so that it can correct its call. Never shown to the person. */
internal class ToolFailure(message: String) : Exception(message)

internal class ToolField(val name: String, val optional: Boolean, spec: String) {
    val about = spec.substringAfter('|', "")
    val type = spec.substringBefore('|').substringBefore(':')
    private val detail = spec.substringBefore('|').substringAfter(':', "")
    val choices = if (type == "one") detail.split(',') else emptyList()
    val range = if (type == "int") detail.split('-').let { it[0].toInt()..it[1].toInt() } else null

    fun schema(): JSONObject = JSONObject().apply {
        put("type", when (type) { "chats", "lines", "plan" -> "array"; "int" -> "integer"; "on" -> "boolean"; else -> "string" })
        if (type == "chats" || type == "lines") put("items", JSONObject().put("type", "string"))
        if (type == "plan") put("items", JSONObject().put("type", "object").put("properties", JSONObject()
            .put("name", JSONObject().put("type", "string").put("description", "Name of the folder"))
            .put("in", JSONObject().put("type", "string").put("description", "Name of the folder it goes into, from this plan or already there. Leave out for the top level"))
            .put("chats", JSONObject().put("type", "array").put("items", JSONObject().put("type", "string")).put("description", "Chats that go into it (references such as c3)")))
            .put("required", JSONArray().put("name")).put("additionalProperties", false))
        if (choices.isNotEmpty()) put("enum", JSONArray(choices))
        range?.let { put("minimum", it.first).put("maximum", it.last) }
        val form = when (type) {
            "chat" -> " (a reference such as c3)"
            "chats" -> " (references such as c3)"
            "message" -> " (a reference such as m7)"
            "folder" -> " (its name)"
            else -> ""
        }
        put("description", about.ifEmpty { name } + form)
    }

    /** The value in its proper type. Models write numbers and switches as text now and then. */
    fun read(raw: Any): Any = when (type) {
        "int" -> (raw as? Number)?.toDouble()?.takeIf { it % 1.0 == 0.0 }?.toInt() ?: (raw as? String)?.trim()?.toIntOrNull()
        "on" -> raw as? Boolean ?: when ((raw as? String)?.trim()?.lowercase()) { "true", "on", "yes" -> true; "false", "off", "no" -> false; else -> null }
        "one" -> (raw as? String)?.trim()?.let { text -> choices.firstOrNull { it.equals(text, true) } }
        "plan" -> planned(raw)
        "lines" -> (raw as? JSONArray)?.let { list -> List(list.length()) { list.opt(it).toString().replace(Regex("\\s+"), " ").trim().take(200) }.filter { it.isNotEmpty() }.distinct() }
        "chats" -> (raw as? JSONArray)?.let { list -> List(list.length()) { list.opt(it) as? String ?: throw ToolFailure("$name must hold references.") }.distinct() }
            ?: (raw as? String)?.split(',', ' ')?.filter { it.isNotBlank() }
        else -> (raw as? String)?.takeIf { '\u0000' !in it && it.length <= if (type == "text") 32_000 else 2000 }
            ?.let { if (type == "text") it.trim() else it.replace(Regex("\\s+"), " ").trim() }?.takeIf { it.isNotEmpty() || optional || name == "emoji" }
    }.let { value ->
        if (value == null || range != null && value as Int !in range) throw ToolFailure("$name must be " + when {
            range != null -> "a whole number from ${range.first} to ${range.last}."
            choices.isNotEmpty() -> "one of: ${choices.joinToString()}."
            type == "on" -> "true or false."
            else -> "given as text."
        })
        value
    }
}

/** The folders of a plan, with the references of the chats as they are. Null if it isn't one. */
private fun planned(raw: Any): List<PlannedFolder>? {
    val list = raw as? JSONArray ?: (raw as? String)?.let { runCatching { JSONArray(it) }.getOrNull() } ?: return null
    return List(list.length()) { index ->
        val row = list.optJSONObject(index) ?: throw ToolFailure("Each folder of the plan is an object with name, in and chats.")
        row.keys().asSequence().firstOrNull { it !in setOf("name", "in", "chats") }?.let { throw ToolFailure("A folder of the plan has no field $it. It has: name, in, chats.") }
        fun word(field: String) = (row.opt(field) as? String)?.replace(Regex("\\s+"), " ")?.trim().orEmpty()
        if (word("name").isEmpty()) throw ToolFailure("A folder of the plan has no name.")
        val chats = row.opt("chats").takeIf { it != null && it != JSONObject.NULL }
        if (chats != null && chats !is JSONArray) throw ToolFailure("chats must be a list of references.")
        PlannedFolder(word("name"), word("in").ifEmpty { null },
            (chats as JSONArray?)?.let { all -> List(all.length()) { all.opt(it) as? String ?: throw ToolFailure("chats must hold references.") } }.orEmpty())
    }
}

internal class ToolSpec(row: JSONObject) {
    val name = row.getString("name")
    val group = row.getString("group")
    val kind = ToolKind.valueOf(row.getString("kind").uppercase())
    val about = row.getString("about")
    /** What "Always allow this" stands for, after "lets me". Empty where it isn't offered. */
    val always = row.string("always")
    val words = if (row.has("words")) row.strings("words") else emptyList()
    val fields = row.getJSONObject("takes").let { takes ->
        takes.keys().asSequence().map { ToolField(it.removeSuffix("?"), it.endsWith("?"), takes.getString(it)) }.toList()
    }

    /** Without [web], a picture tool says nothing of websites and searches. */
    fun about(web: Boolean) = if (web || fields.none { it.name == "describe" }) about else about.substringBefore(" For a logo") + " Sources: icon with color, describe."

    fun schema(web: Boolean): JSONObject = JSONObject().put("type", "function").put("function", JSONObject()
        .put("name", name).put("description", about(web)).put("parameters", JSONObject().put("type", "object")
            .put("properties", JSONObject().apply { fields.filter { web || it.name !in Ability.webFields }.forEach { put(it.name, it.schema()) } })
            .put("required", JSONArray(fields.filterNot { it.optional }.map { it.name })).put("additionalProperties", false)))

    fun read(arguments: String): Map<String, Any> {
        val given = try { JSONObject(arguments.ifBlank { "{}" }) } catch (_: Exception) { throw ToolFailure("The arguments aren’t valid JSON." + if (arguments.length > 4000) " They may have been cut off. Do it in smaller parts." else "") }
        given.keys().asSequence().firstOrNull { key -> fields.none { it.name == key } }
            ?.let { throw ToolFailure("$name has no field $it. It has: ${fields.joinToString { it.name }}.") }
        return buildMap {
            for (field in fields) {
                val raw = given.opt(field.name)
                if (raw == null || raw == JSONObject.NULL || field.optional && raw == "") {
                    if (!field.optional) throw ToolFailure("${field.name} is missing.")
                } else put(field.name, field.read(raw))
            }
        }
    }
}

internal class SettingSpec(row: JSONObject) {
    val name = row.getString("name")
    val label = row.getString("label")
    val field = ToolField("value", false, row.getString("value"))
    val values = when (field.type) {
        "one" -> field.choices.joinToString()
        "int" -> "${field.range!!.first} to ${field.range.last}"
        "on" -> "on or off"
        else -> field.about
    }
}

/** The table that every platform reads: assets/assistant/tools.json. */
internal class ToolBox(source: JSONObject) {
    val instructions = source.getString("instructions")
    private val groups = source.getJSONObject("groups").let { all -> all.keys().asSequence().associateWith(all::getString) }
    val tools = source.entries("tools").map(::ToolSpec)
    val settings = source.entries("settings").map(::SettingSpec)

    fun named(name: String) = tools.firstOrNull { it.name == name }

    /** What the model is told about now: the basic ones and those of the groups it opened. */
    fun offered(open: Set<String>, usable: (ToolSpec) -> Boolean, web: Boolean): JSONArray {
        // A group with nothing in it isn't offered, and without any there are no more tools.
        val more = groups.filterKeys { group -> tools.any { it.group == group && usable(it) } }
        return JSONArray(tools.filter { (it.group.isEmpty() || it.group in open) && usable(it) && (it.name != "more_tools" || more.isNotEmpty()) }.map { tool ->
            tool.schema(web).also { row ->
                if (tool.name == "more_tools") row.getJSONObject("function").apply {
                    put("description", tool.about + more.entries.joinToString("; ", " ", ".") { "${it.key}: ${it.value}" })
                    getJSONObject("parameters").getJSONObject("properties").getJSONObject("group").put("enum", JSONArray(more.keys))
                }
            }
        })
    }

    companion object {
        private var shared: ToolBox? = null
        fun of(context: Context) = shared ?: ToolBox(JSONObject(context.assets.open("assistant/tools.json").bufferedReader().use { it.readText() })).also { shared = it }
    }
}
