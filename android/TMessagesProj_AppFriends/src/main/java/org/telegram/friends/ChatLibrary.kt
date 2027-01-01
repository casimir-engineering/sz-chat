package org.telegram.friends

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.AtomicFile
import androidx.compose.runtime.*
import kotlinx.coroutines.*
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.security.KeyStore
import java.security.MessageDigest
import java.util.UUID
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

internal data class ChatIndex(
    val pins: List<String> = emptyList(),
    val archived: Set<String> = emptySet(),
    val reminders: Set<String> = emptySet(),
    val drafts: Map<String, Draft> = emptyMap(),
    val assistantEdits: List<AssistantEdit> = emptyList(),
) {
    fun pin(id: String) = copy(pins = if (id in pins) pins - id else listOf(id) + pins)
    fun archive(id: String) = copy(archived = if (id in archived) archived - id else archived + id)
    fun remind(id: String) = copy(reminders = if (id in reminders) reminders - id else reminders + id)
    fun edit(id: String, draft: Draft) = copy(drafts =
        if (draft.blank && draft.pending.isEmpty()) drafts - id else drafts + (id to draft))

    /** What this phone keeps of a chat besides its messages goes with them. */
    fun forget(id: String) = copy(pins = pins - id, archived = archived - id, reminders = reminders - id, drafts = drafts - id)

    fun rows(data: JSONObject?, search: String?, archive: Boolean, tagged: Set<String> = emptySet()): List<JSONObject> {
        val needle = search.orEmpty().trim()
        val ranks = pins.withIndex().associate { it.value to it.index }
        return dialogs(data, null).filter {
            val id = it.string("conversation_id")
            if (needle.isEmpty()) (id in archived) == archive && (!it.optBoolean("chat_deleted") || id in drafts)
            else found(needle, it.string("title")) || foundWritten(needle, it.string("subtitle")) ||
                foundWritten(needle, drafts[id]?.text.orEmpty()) ||
                (tagged.isNotEmpty() && !incomingRequest(it) && !isAppRequest(id) && chatRef(it) in tagged)
        }.sortedBy { ranks[it.string("conversation_id")] ?: Int.MAX_VALUE }
    }

    fun encode(): ByteArray {
        val draftRows = JSONArray()
        fun named(mentions: List<Mention>) = mentions.takeIf { it.isNotEmpty() }?.let { all ->
            JSONArray(all.map { JSONObject().put("id", it.id).put("name", it.name).put("at", it.at) }) }
        fun row(draft: Draft) = JSONObject().put("text", draft.text).put("token", draft.token)
            .put("files", JSONArray(draft.files.map { it.absolutePath })).putOpt("quoted", draft.quoted).apply { if (draft.original) put("original", true) }
            .putOpt("mentions", named(draft.mentions))
            .putOpt("own", draft.own?.let { JSONObject().put("text", it.text).put("to", it.to).put("uncertain", it.uncertain).putOpt("mentions", named(it.mentions)) })
        for ((id, draft) in drafts) {
            val record = row(draft).put("id", id)
            if (draft.pending.isNotEmpty()) record.put("pending", JSONArray(draft.pending.map(::row)))
            draftRows.put(record)
        }
        return JSONObject().put("version", 1).put("pins", JSONArray(pins))
            .put("archive", JSONArray(archived)).put("unread", JSONArray(reminders))
            .put("assistant_undo", JSONArray(assistantEdits.map { it.encode() }))
            .put("drafts", draftRows).toString().toByteArray()
    }

    companion object {
        fun decode(data: ByteArray, staging: File): ChatIndex {
            val json = JSONObject(String(data, Charsets.UTF_8))
            require(json.getInt("version") == 1)
            fun strings(obj: JSONObject, key: String): List<String> {
                val array = obj.getJSONArray(key)
                return List(array.length()) { array.getString(it) }
            }
            val root = staging.canonicalFile.toPath()
            val drafts = mutableMapOf<String, Draft>()
            fun named(row: JSONObject) = row.entries("mentions").map { Mention(it.string("id"), it.string("name"), it.optInt("at")) }
            fun read(row: JSONObject, pending: List<Draft> = emptyList()): Draft {
                val paths = strings(row, "files")
                val files = paths.map { File(it).canonicalFile }.filter { it.isFile && it.toPath().startsWith(root) }
                val token = if (files.size == paths.size) row.getString("token") else UUID.randomUUID().toString()
                return Draft(row.getString("text"), files, token, pending, row.string("quoted").ifEmpty { null },
                    named(row), own = row.optJSONObject("own")?.let { OwnText(it.string("text"), named(it), it.string("to"), it.optBoolean("uncertain")) },
                    original = row.optBoolean("original"))
            }
            for (row in json.entries("drafts")) {
                val pending = row.entries("pending").map { read(it) }.filterNot { it.empty }
                val draft = read(row, pending).recover()
                if (!draft.blank || draft.pending.isNotEmpty()) drafts[row.getString("id")] = draft
            }
            return ChatIndex(strings(json,"pins"), strings(json,"archive").toSet(), strings(json,"unread").toSet(), drafts,
                json.entries("assistant_undo").map(AssistantEdit::decode))
        }
    }
}

// The Android Keystore owns the non-exportable key. Bind each blob to its Friends account.
internal class SealedFile(context: Context, private val alias: String, folder: String, bound: String) {
    private val scope = bound.toByteArray()
    private val name = MessageDigest.getInstance("SHA-256").digest(scope).joinToString("") { "%02x".format(it) }
    val path = File(context.noBackupFilesDir, "$folder/$name")
    private val file = AtomicFile(path)
    private val saved: SecretKey? get() = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }.getKey(alias, null) as? SecretKey
    private val key: SecretKey by lazy {
        saved ?: KeyGenerator.getInstance("AES", "AndroidKeyStore").run {
            init(KeyGenParameterSpec.Builder(alias, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM).setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256).build())
            generateKey()
        }
    }
    fun read(): ByteArray? {
        if (!path.exists()) return null
        val bytes = file.readFully()
        require(bytes.size >= 28)
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        // Reading never makes a new key: it would replace the one that opens this file.
        cipher.init(Cipher.DECRYPT_MODE, checkNotNull(saved), GCMParameterSpec(128, bytes, 0, 12))
        cipher.updateAAD(scope)
        return cipher.doFinal(bytes, 12, bytes.size - 12)
    }
    fun delete() = file.delete()
    fun write(plain: ByteArray) {
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, key)
        cipher.updateAAD(scope)
        val bytes = cipher.doFinal(plain)
        require(cipher.iv.size == 12)
        val output = file.startWrite()
        try {
            output.write(cipher.iv)
            output.write(bytes)
            file.finishWrite(output)
        } catch (failure: Exception) {
            file.failWrite(output)
            throw failure
        }
    }
}

internal class ChatVault(context: Context, account: String) {
    private val outgoing = File(context.noBackupFilesDir, "Friends/Outgoing")
    private val file = SealedFile(context, "szchat.index.1", "ChatIndex", "szchat.index.1/$account")
    internal val path = file.path
    fun read() = file.read()?.let { ChatIndex.decode(it, outgoing) } ?: ChatIndex()
    fun write(state: ChatIndex) = if (state == ChatIndex()) file.delete() else file.write(state.encode())
}

// A single writer orders changes across navigation and activity recreation. Coalesce typing bursts.
private val vaultIO = Dispatchers.IO.limitedParallelism(1)
private val writes = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)

internal class ChatLibrary(val vault: ChatVault) {
    var state by mutableStateOf(ChatIndex())
        private set
    var loaded by mutableStateOf(false)
        private set
    var warning by mutableStateOf<String?>(null)
        private set
    val allowsAssistantEdits get() = loaded && writable && warning == null
    private var writable = true
    private var save: Job? = null
    private var dirty = false

    suspend fun load() {
        try { state = withContext(vaultIO) { vault.read() } }
        catch (e: CancellationException) { throw e }
        catch (_: Exception) {
            writable = false
            warning = "Couldn’t unlock saved drafts. Changes will only last this session."
        }
        loaded = true
    }

    fun update(next: ChatIndex, typing: Boolean = false) {
        if (!loaded || next == state) return
        state = next
        dirty = true
        save?.cancel()
        if (typing) save = writes.launch { delay(320); flush() } else flush()
    }

    fun flush() {
        if (!writable || !dirty) return
        val snapshot = state
        dirty = false
        writes.launch {
            try {
                withContext(vaultIO) { vault.write(snapshot) }
                warning = null
            } catch (_: Exception) {
                dirty = true
                warning = "Couldn’t save local chat changes."
            }
        }
    }
}
