package org.telegram.friends

import org.json.JSONObject

// Many folders and chats put in order in one go: worked out first, shown to the person as a whole, then done and undone as one.

/** One folder of a plan, as the model gives it. [parent]: the folder it goes into. */
internal class PlannedFolder(val name: String, val parent: String?, val chats: List<String>)

/** A line of the plan on the card. [chats]: the names of those that come in. */
internal class PlanRow(val depth: Int, val name: String, val new: Boolean, val chats: List<String>)

/** [folder] is null for one that is made. [parent]: a name in this plan or of a folder that is there. */
internal class PlanStep(val name: String, val folder: ChatFolder?, val parent: String?, val moves: Boolean, val add: List<String>)

private fun key(name: String) = name.trim().lowercase()

internal class FolderPlan(private val base: Folders, given: List<PlannedFolder>, private val take: Boolean, find: (String) -> ChatFolder) {
    val steps: List<PlanStep>
    /** What leaves folders that are there: folder to chats. */
    val leave: Map<String, Set<String>>

    init {
        if (given.isEmpty() || given.size > 200) throw ToolFailure("Give 1 to 200 folders.")
        given.groupBy { key(it.name) }.values.firstOrNull { it.size > 1 }
            ?.let { throw ToolFailure("The folder ${it[0].name} is in the plan twice. Every name can be there only once, also in different folders. Choose names such as “${it[0].name} (${it[1].parent ?: "other"})”.") }
        val planned = given.associateBy { key(it.name) }
        fun there(name: String) = base.items.firstOrNull { key(it.name) == key(name) }
        val parents = given.associate { one ->
            key(one.name) to one.parent?.let { wanted -> planned[key(wanted)]?.name ?: there(wanted)?.name ?: find(wanted).name }
        }
        if (parents.values.any { it != null } && !nestedFolders()) throw ToolFailure("Folders can’t be inside folders here yet. Give a plan without in.")
        /** The one above, by the plan or as it is now. */
        fun above(name: String): String? = if (key(name) in parents) parents[key(name)] ?: there(name)?.parent?.let { base.named(it)?.name }
            else there(name)?.parent?.let { base.named(it)?.name }
        fun depth(name: String): Int {
            var at = above(name)
            var steps = 0
            while (at != null) { if (++steps > 100) throw ToolFailure("The folder $name would be inside itself."); at = above(at) }
            return steps
        }
        steps = given.map { one ->
            if (!validGroupTitle(one.name)) throw ToolFailure("A name has 1 to 80 letters: ${one.name}")
            val old = there(one.name)
            val parent = parents[key(one.name)]
            PlanStep(old?.name ?: one.name.trim(), old, parent, old != null && parent != null && base.named(old.parent)?.name != parent,
                one.chats.distinct().filterNot { old != null && it in old.chats })
        }.let { all -> all.map { it to depth(it.name) }.sortedBy { it.second }.map { it.first } }
        val stay = given.flatMap { one -> one.chats.map { it to key(one.name) } }.groupBy({ it.first }, { it.second })
        leave = if (!take) emptyMap() else base.items.associate { folder ->
            folder.id to folder.chats.filterTo(mutableSetOf()) { chat -> stay[chat]?.let { key(folder.name) !in it } == true }
        }.filterValues { it.isNotEmpty() }
    }

    val made get() = steps.count { it.folder == null }
    val chats get() = steps.flatMapTo(mutableSetOf()) { it.add }
    val empty get() = steps.none { it.folder == null || it.moves || it.add.isNotEmpty() } && leave.isEmpty()

    /** The whole plan as a tree. Folders that only hold others of the plan are there too. */
    fun rows(title: (String) -> String): List<PlanRow> {
        val byName = steps.associateBy { key(it.name) }
        val parents = HashMap<String, String?>()
        val names = LinkedHashMap<String, String>()
        fun show(name: String) {
            if (key(name) in names) return
            val step = byName[key(name)]
            val parent = step?.parent ?: base.items.firstOrNull { key(it.name) == key(name) }?.parent?.let { base.named(it)?.name }
            parent?.let(::show)
            names[key(name)] = name
            parents[key(name)] = parent?.let(::key)
        }
        steps.forEach { show(it.name) }
        fun under(parent: String?, depth: Int): List<PlanRow> = names.filterKeys { parents[it] == parent }.flatMap { (at, name) ->
            listOf(PlanRow(depth, name, byName[at]?.let { it.folder == null } == true, byName[at]?.add.orEmpty().map(title))) + under(at, depth + 1)
        }
        return under(null, 0)
    }

    private val created = HashMap<String, String>()
    /** What the plan has made so far. */
    val fresh get() = created.values.toSet()

    /** Does it all through [apply], which gives the folders as they are afterwards. If a part fails, [back] takes back the parts before it. */
    suspend fun run(apply: suspend ((Folders) -> List<JSONObject>) -> Folders) {
        var now = base
        fun id(name: String) = created[key(name)] ?: now.items.firstOrNull { key(it.name) == key(name) }?.id
            ?: throw ToolFailure("The folder $name isn’t there any more.")
        // A folder gets its ID when it is made, so those inside it come after it.
        var left = steps.filter { it.folder == null }
        while (left.isNotEmpty()) {
            val waiting = left.mapTo(mutableSetOf()) { key(it.name) }
            val (ready, later) = left.partition { it.parent == null || key(it.parent) !in waiting }
            if (ready.isEmpty()) throw ToolFailure("These folders would be inside each other.")
            val before = now.items.mapTo(hashSetOf()) { it.id }
            now = apply { ready.map { folderAction("create", name = it.name, chats = it.add, parent = it.parent?.let(::id)) } }
            for (step in ready) now.items.firstOrNull { it.id !in before && key(it.name) == key(step.name) }?.let { created[key(step.name)] = it.id }
            left = later
        }
        val rest = steps.filter { it.folder != null }.flatMap { step ->
            listOfNotNull(if (step.moves) placeFolder(step.folder!!.id, id(step.parent!!)) else null,
                step.add.takeIf { it.isNotEmpty() }?.let { folderAction("add", step.folder!!.id, it) })
        } + leave.map { (folder, chats) -> folderAction("remove", folder, chats) }
        for (part in rest.chunked(500)) apply { part }
    }

    /** The way back from [now], as one change. What the person did with these folders in between stays. A chat that isn’t [there] any more can’t be put back. */
    fun back(now: Folders, there: (String) -> Boolean): List<JSONObject> = buildList {
        // One whose making wasn't confirmed is known by its name.
        fun made(step: PlanStep) = created[key(step.name)] ?: now.items.firstOrNull { key(it.name) == key(step.name) && base.named(it.id) == null }?.id
        val ours = steps.filter { it.folder == null }.mapNotNullTo(mutableSetOf(), ::made)
        // The last move first, so that no folder is put into one that is still in it.
        val order = now.items.groupBy({ it.parent }, { it.id }).mapValues { it.value.toMutableList() }.toMutableMap()
        for (step in steps.asReversed()) if (step.folder != null) {
            val live = now.named(step.folder.id) ?: continue
            if (step.moves && now.named(live.parent)?.let { key(it.name) } == key(step.parent!!)) {
                val parent = step.folder.parent?.takeIf { now.named(it) != null }
                order[live.parent]?.remove(live.id)
                val beside = order.getOrPut(parent) { mutableListOf() }
                // Behind the nearest one that stood before it.
                val place = base.inside(step.folder.parent).takeWhile { it.id != live.id }.maxOfOrNull { beside.indexOf(it.id) + 1 } ?: 0
                beside.add(place, live.id)
                add(placeFolder(live.id, parent, place, step.folder.tab))
            }
            step.add.filter { it in live.chats }.takeIf { it.isNotEmpty() }?.let { add(folderAction("remove", live.id, it)) }
        }
        for ((folder, chats) in leave) now.named(folder)?.let { live ->
            chats.filter { it !in live.chats && there(it) }.takeIf { it.isNotEmpty() }?.let { add(folderAction("add", live.id, it)) }
        }
        // The innermost first. One that the person has used or renamed since stays, without the chats from here.
        for (step in steps.asReversed()) if (step.folder == null) {
            val live = now.named(made(step)) ?: continue
            val moved = steps.mapNotNullTo(mutableSetOf()) { it.folder?.id }
            val used = live.name != step.name || live.chats.any { it !in step.add } || now.inside(live.id).any { it.id !in ours && it.id !in moved }
            if (!used) add(folderAction("delete", live.id))
            else step.add.filter { it in live.chats }.takeIf { it.isNotEmpty() }?.let { add(folderAction("remove", live.id, it)) }
        }
    }
}
