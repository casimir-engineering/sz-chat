// This app's own Friends account on disk (ADR 0030 § 2–3), read and moved without the core: what describe answers,
// the folder an export streams, the folder an import puts in place, and a retirement's rename.
//
// Friends keeps, in Context.getNoBackupFilesDir(): Friends/ (the store, friends.sqlite, and its files), FriendsKeys/
// (one `<name>.sealed` per secret, AES-GCM under the Android Keystore key `szfriends.<name>`, the alias as associated
// data: FriendsPlugin's seal format) and FriendsAnimals/ (the core unpacks it again when missing).
//
// When the identity was made: the store's own record, meta `created_at`, written when the store is created, which
// is when the identity is (the service records the key it starts with in a new store). Nothing else records the
// identity's creation time.
//
// Whether the account is in use (a chosen name, friends, conversations, linked devices): what decides which account a
// phone keeps (Settle), before age. Accounts put aside (`Friends.retired-<stamp>` with `FriendsKeys.retired-<stamp>`)
// are described too, so one in use put aside for an empty one comes back.

package app.shenzhen.friends.home

import android.content.Context
import android.database.sqlite.SQLiteDatabase
import android.os.Bundle
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.security.KeyStore
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.zip.ZipEntry
import java.util.zip.ZipInputStream
import java.util.zip.ZipOutputStream
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

internal object Account {
    const val HAS_IDENTITY = "hasIdentity"
    const val FRIENDS_ID = "friendsId"
    const val CREATED_AT = "createdAt"
    const val FRIENDS = "friends"
    const val BASE = "base"
    const val LABEL = "label"
    const val PACKAGE = "package"
    const val ROLE = "role"
    /** The profile has a name the person chose. */
    const val NAMED = "named"
    /** Conversations with at least one message. */
    const val CONVERSATIONS = "conversations"
    /** The person's other devices linked to this account. */
    const val DEVICES = "devices"
    /** The identity's public key (hex): the same account in two folders has the same one. */
    const val IDENTITY = "identity"
    /** When the store was last written (ms since 1970). */
    const val LAST_USED = "lastUsed"
    /** Which of the app's folders: "" for its account, `retired-<stamp>` for one put aside. */
    const val SLOT = "slot"
    /** describe's list of the accounts this app has put aside, each described as above. */
    const val RETIRED = "retired"

    private const val STORE = "friends.sqlite"
    private const val DESCRIBED = "szfriends_described"
    /** In DESCRIBED: the facts include whether the account is in use (written by this version on). */
    private const val USAGE = "usage"
    private const val RETIRED_PREFIX = "retired-"
    private const val IDENTITY_KEY = "identity"
    /** The app's staging folder inside Friends/ (files being sent), as HomeService and the apps name it. */
    private const val OUTGOING = "Outgoing"
    private const val KEYSTORE = "AndroidKeyStore"
    private const val SEALED_VERSION: Byte = 1

    fun base(context: Context): File = context.noBackupFilesDir
    fun friends(context: Context): File = File(base(context), "Friends")
    fun keys(context: Context): File = File(base(context), "FriendsKeys")

    /** Whether this app holds an identity: a sealed key whose Keystore key is still here. */
    fun hasIdentity(context: Context): Boolean {
        val sealed = File(keys(context), "$IDENTITY_KEY.sealed")
        if (!sealed.isFile || sealed.length() == 0L) return false
        return keystore().containsAlias(alias(IDENTITY_KEY))
    }

    /** What describe answers about this app's account. */
    fun describe(context: Context): Bundle {
        val out = Bundle()
        out.putString(PACKAGE, context.packageName)
        out.putString(LABEL, FriendsHome.label(context, context.packageName))
        out.putString(BASE, base(context).absolutePath)
        val identity = hasIdentity(context)
        val store = File(friends(context), STORE)
        out.putBoolean(HAS_IDENTITY, identity && store.isFile)
        if (!identity || !store.isFile) return out
        // Never open the core's own store files here: the core is SQLite of its own in this same process, and a second
        // SQLite on the same files (or any descriptor on them closed) undoes its locks, so Android's SQLite, finding
        // itself alone, checkpoints and deletes the write-ahead log the core is still writing to; whatever the core
        // writes after that is lost when the process ends. While the core runs, answer what was read before it
        // started (its identity and creation time do not change); otherwise read a private copy.
        val cache = context.getSharedPreferences(DESCRIBED, Context.MODE_PRIVATE)
        if (FriendsHome.core?.running() == true && cache.contains(CREATED_AT)) {
            out.putDouble(CREATED_AT, java.lang.Double.longBitsToDouble(cache.getLong(CREATED_AT, 0L)))
            cache.getString(FRIENDS_ID, null)?.let { out.putString(FRIENDS_ID, it) }
            cache.getString(IDENTITY, null)?.let { out.putString(IDENTITY, it) }
            out.putInt(FRIENDS, cache.getInt(FRIENDS, 0))
            out.putBoolean(NAMED, cache.getBoolean(NAMED, false))
            out.putInt(CONVERSATIONS, cache.getInt(CONVERSATIONS, 0))
            out.putInt(DEVICES, cache.getInt(DEVICES, 0))
            out.putLong(LAST_USED, System.currentTimeMillis())
            return out
        }
        read(context, friends(context), out)
        if (out.containsKey(CREATED_AT) && out.getDouble(CREATED_AT) != Double.MAX_VALUE) remember(context, out)
        return out
    }

    /**
     * The store in `folder` read from a private copy (never the live files: see describe): when it was made, its
     * Friends ID and identity, and whether it is in use. A store this cannot read still holds an identity: it is the
     * newest possible and not in use, so never kept over a readable one.
     */
    private fun read(context: Context, folder: File, out: Bundle) {
        val store = File(folder, STORE)
        val copy = File(context.cacheDir, "szfriends-describe")
        try {
            copy.deleteRecursively()
            copy.mkdirs()
            var lastUsed = 0L
            for (suffix in listOf("", "-wal")) {
                val source = File(store.path + suffix)
                if (source.isFile) {
                    lastUsed = maxOf(lastUsed, source.lastModified())
                    source.copyTo(File(copy, STORE + suffix), overwrite = true)
                }
            }
            out.putLong(LAST_USED, lastUsed)
            // Read-write on the copy, kept in WAL, so its log is replayed; without Android's own locale table.
            val flags = SQLiteDatabase.OPEN_READWRITE or SQLiteDatabase.NO_LOCALIZED_COLLATORS or
                SQLiteDatabase.ENABLE_WRITE_AHEAD_LOGGING
            SQLiteDatabase.openDatabase(File(copy, STORE).path, null, flags).use { db ->
                db.rawQuery("SELECT value FROM meta WHERE key = 'created_at'", null).use {
                    if (it.moveToFirst()) out.putDouble(CREATED_AT, it.getString(0).toDoubleOrNull() ?: 0.0)
                }
                db.rawQuery("SELECT value FROM meta WHERE key = 'identity_pk'", null).use {
                    if (it.moveToFirst() && !it.isNull(0)) out.putString(IDENTITY, it.getString(0))
                }
                db.rawQuery("SELECT friends_id, name FROM profile WHERE id = 1", null).use {
                    if (it.moveToFirst()) {
                        if (!it.isNull(0)) out.putString(FRIENDS_ID, it.getString(0))
                        out.putBoolean(NAMED, !it.isNull(1) && it.getString(1).isNotBlank())
                    }
                }
                db.rawQuery("SELECT count(*) FROM friends WHERE relation = 2", null).use {
                    if (it.moveToFirst()) out.putInt(FRIENDS, it.getInt(0))
                }
                // Each of these is the newer schema's; a store without it simply has none.
                count(db, "SELECT count(DISTINCT conversation_id) FROM messages")?.let { out.putInt(CONVERSATIONS, it) }
                count(
                    db,
                    "SELECT count(*) FROM chain_devices WHERE state = 1 AND root_pk = " +
                        "(SELECT root_pk FROM device_chains WHERE own = 1)",
                )?.let { out.putInt(DEVICES, maxOf(0, it - 1)) }
            }
        } catch (e: Exception) {
            out.putDouble(CREATED_AT, Double.MAX_VALUE)
        } finally {
            copy.deleteRecursively()
        }
    }

    private fun count(db: SQLiteDatabase, sql: String): Int? = try {
        db.rawQuery(sql, null).use { if (it.moveToFirst()) it.getInt(0) else null }
    } catch (e: Exception) {
        null
    }

    /** Whether the account behind `facts` is in use: a chosen name, friends, conversations or linked devices. */
    fun used(facts: Bundle): Boolean =
        facts.getBoolean(NAMED, false) || facts.getInt(FRIENDS, 0) > 0 || facts.getInt(CONVERSATIONS, 0) > 0 ||
            facts.getInt(DEVICES, 0) > 0

    /** The folders this app put aside, by slot (`retired-<stamp>`): its Friends/ and FriendsKeys/ as they were. */
    private fun slots(context: Context): List<String> =
        base(context).listFiles()?.filter { it.isDirectory && it.name.startsWith("Friends.$RETIRED_PREFIX") }
            ?.map { it.name.removePrefix("Friends.") }
            ?.filter { validSlot(it) && File(base(context), "FriendsKeys.$it").isDirectory }
            ?.sorted().orEmpty()

    private fun validSlot(slot: String) = slot.matches(Regex("$RETIRED_PREFIX[0-9]{8}-[0-9]{4}(-[0-9]{1,4})?"))

    private fun friends(context: Context, slot: String): File =
        if (slot.isEmpty()) friends(context) else File(base(context), "Friends.$slot")

    private fun keys(context: Context, slot: String): File =
        if (slot.isEmpty()) keys(context) else File(base(context), "FriendsKeys.$slot")

    /**
     * The accounts this app has put aside that could come back: a store, and an identity key this app's Keystore
     * still opens (one sealed before a Reset Friends never opens again).
     */
    fun describeRetired(context: Context): ArrayList<Bundle> {
        val out = ArrayList<Bundle>()
        for (slot in slots(context)) {
            val folder = friends(context, slot)
            val sealed = File(keys(context, slot), "$IDENTITY_KEY.sealed")
            if (!File(folder, STORE).isFile || !sealed.isFile) continue
            try {
                unseal(IDENTITY_KEY, sealed.readBytes()).fill(0)
            } catch (e: Exception) {
                continue
            }
            val facts = Bundle()
            facts.putString(PACKAGE, context.packageName)
            facts.putString(SLOT, slot)
            facts.putBoolean(HAS_IDENTITY, true)
            read(context, folder, facts)
            if (facts.getDouble(CREATED_AT, Double.MAX_VALUE) != Double.MAX_VALUE) out += facts
        }
        return out
    }

    /** Whether describe has what to answer while the core runs (it never reads the live store then). */
    fun described(context: Context): Boolean =
        context.getSharedPreferences(DESCRIBED, Context.MODE_PRIVATE).let { it.contains(CREATED_AT) && it.contains(USAGE) }

    /** What describe answers from now on while the core runs: `facts` of the account now in this app's folder. */
    fun remember(context: Context, facts: Bundle) {
        if (!facts.containsKey(CREATED_AT)) return
        context.getSharedPreferences(DESCRIBED, Context.MODE_PRIVATE).edit()
            .putLong(CREATED_AT, java.lang.Double.doubleToRawLongBits(facts.getDouble(CREATED_AT)))
            .putString(FRIENDS_ID, facts.getString(FRIENDS_ID))
            .putInt(FRIENDS, facts.getInt(FRIENDS))
            .putString(IDENTITY, facts.getString(IDENTITY))
            .putBoolean(NAMED, facts.getBoolean(NAMED, false))
            .putInt(CONVERSATIONS, facts.getInt(CONVERSATIONS, 0))
            .putInt(DEVICES, facts.getInt(DEVICES, 0))
            .putBoolean(USAGE, true)
            .commit()
    }

    // --- The key ---------------------------------------------------------------------------------------------

    private fun alias(name: String) = "szfriends.$name"

    private fun keystore(): KeyStore = KeyStore.getInstance(KEYSTORE).apply { load(null) }

    private fun key(alias: String, create: Boolean): SecretKey? {
        (keystore().getKey(alias, null) as? SecretKey)?.let { return it }
        if (!create) return null
        val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, KEYSTORE)
        generator.init(
            KeyGenParameterSpec.Builder(alias, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build()
        )
        return generator.generateKey()
    }

    private fun seal(name: String, secret: ByteArray): ByteArray {
        val alias = alias(name)
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, key(alias, true))
        cipher.updateAAD(alias.toByteArray())
        val iv = cipher.iv
        return byteArrayOf(SEALED_VERSION, iv.size.toByte()) + iv + cipher.doFinal(secret)
    }

    private fun unseal(name: String, sealed: ByteArray): ByteArray {
        val alias = alias(name)
        val key = key(alias, false) ?: throw IOException("the key for $name is gone")
        if (sealed.size < 2 || sealed[0] != SEALED_VERSION) throw IOException("unknown format")
        val ivLength = sealed[1].toInt()
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(128, sealed.copyOfRange(2, 2 + ivLength)))
        cipher.updateAAD(alias.toByteArray())
        return cipher.doFinal(sealed, 2 + ivLength, sealed.size - 2 - ivLength)
    }

    /** Every secret in FriendsKeys/ (or the one put aside as `slot`), opened: name to bytes. The caller wipes them. */
    fun secrets(context: Context, slot: String = ""): Map<String, ByteArray> {
        require(slot.isEmpty() || validSlot(slot)) { "no such account" }
        val out = LinkedHashMap<String, ByteArray>()
        keys(context, slot).listFiles()?.filter { it.isFile && it.name.endsWith(".sealed") && !it.name.startsWith(".") }
            ?.forEach { out[it.name.removeSuffix(".sealed")] = unseal(it.name.removeSuffix(".sealed"), it.readBytes()) }
        if (IDENTITY_KEY !in out) throw IOException("no identity key")
        return out
    }

    // --- The folder ------------------------------------------------------------------------------------------

    /**
     * The files of Friends/ (or the one put aside as `slot`) that make the account, with their sizes, relative to it:
     * everything but the app's staging folder (copies of files being sent, which stay with the app).
     */
    fun files(context: Context, slot: String = ""): List<Pair<String, Long>> {
        require(slot.isEmpty() || validSlot(slot)) { "no such account" }
        val root = friends(context, slot)
        return root.walkTopDown().onEnter { it == root || it.relativeTo(root).invariantSeparatorsPath != OUTGOING }
            .filter { it.isFile }.map { it.relativeTo(root).invariantSeparatorsPath to it.length() }.toList()
    }

    /** One of [files], or null when `name` is not in that folder. */
    fun file(context: Context, slot: String, name: String): File? {
        if (!(slot.isEmpty() || validSlot(slot))) return null
        val root = friends(context, slot).canonicalFile
        val file = File(root, name).canonicalFile
        if (!file.path.startsWith(root.path + File.separator) || !file.isFile) return null
        if (file.path.startsWith(File(root, OUTGOING).path + File.separator)) return null
        return file
    }

    /**
     * Friends/ as a zip stream, written to `out` and closed: what a home from before [files] asks for. Stored, not
     * deflated: received files are mostly compressed already, and deflating them took minutes on a phone.
     */
    fun writeFolder(context: Context, out: OutputStream, slot: String = "") {
        require(slot.isEmpty() || validSlot(slot)) { "no such account" }
        val root = friends(context, slot)
        ZipOutputStream(out.buffered(256 * 1024)).use { zip ->
            zip.setLevel(0)
            files(context, slot).map { File(root, it.first) }.forEach { file ->
                val relative = file.relativeTo(root).invariantSeparatorsPath
                zip.putNextEntry(ZipEntry(relative))
                file.inputStream().use { it.copyTo(zip, 256 * 1024) }
                zip.closeEntry()
            }
        }
    }

    /** Reads what writeFolder wrote into `target` (a new folder). Names that would leave it are refused. */
    fun readFolder(input: InputStream, target: File) {
        val root = target.canonicalFile
        ZipInputStream(input.buffered(256 * 1024)).use { zip ->
            while (true) {
                val entry = zip.nextEntry ?: break
                val file = File(root, entry.name).canonicalFile
                if (!file.path.startsWith(root.path + File.separator)) throw IOException("bad entry ${entry.name}")
                if (entry.isDirectory) {
                    file.mkdirs()
                    continue
                }
                file.parentFile?.mkdirs()
                FileOutputStream(file).use { out ->
                    zip.copyTo(out, 256 * 1024)
                    out.fd.sync()
                }
            }
        }
    }

    private fun stamp(): String = SimpleDateFormat("yyyyMMdd-HHmm", Locale.ROOT).format(Date())

    /** `name.retired-<stamp>`, or with `-2`, `-3`… when that is taken. */
    private fun retiredName(parent: File, name: String, stamp: String): File {
        var candidate = File(parent, "$name.retired-$stamp")
        var n = 2
        while (candidate.exists()) candidate = File(parent, "$name.retired-$stamp-${n++}")
        return candidate
    }

    /**
     * Puts this app's Friends/ and FriendsKeys/ aside (`*.retired-<stamp>`): never opened again, never deleted. The
     * app's staging folder (Friends/Outgoing, copies of files being sent, no part of the account) stays where the app
     * stages, so it keeps being swept there.
     */
    @Synchronized
    fun retire(context: Context): Boolean {
        val stamp = stamp()
        var ok = true
        for (folder in listOf(friends(context), keys(context))) {
            if (!folder.exists()) continue
            val aside = retiredName(folder.parentFile!!, folder.name, stamp)
            if (!folder.renameTo(aside)) {
                ok = false
                continue
            }
            val staged = File(aside, OUTGOING)
            if (folder == friends(context) && staged.isDirectory && folder.mkdirs()) staged.renameTo(File(folder, OUTGOING))
        }
        return ok
    }

    /**
     * Brings back the account this app put aside as `slot`: its folders go back in place, and the account there now
     * goes aside (retired, never deleted). All or nothing.
     */
    @Synchronized
    fun restore(context: Context, slot: String) {
        require(validSlot(slot)) { "no such account" }
        val base = base(context)
        val friends = friends(context)
        val keys = keys(context)
        val back = friends(context, slot)
        val backKeys = keys(context, slot)
        if (!back.isDirectory || !backKeys.isDirectory) throw IOException("the account put aside is gone")
        val stamp = stamp()
        val friendsAside = retiredName(base, friends.name, stamp)
        val keysAside = retiredName(base, keys.name, stamp)
        if (friends.exists() && !friends.renameTo(friendsAside)) throw IOException("Friends could not be put aside")
        if (keys.exists() && !keys.renameTo(keysAside)) {
            friendsAside.renameTo(friends)
            throw IOException("FriendsKeys could not be put aside")
        }
        val movedFriends = back.renameTo(friends)
        if (!movedFriends || !backKeys.renameTo(keys)) {
            if (movedFriends) friends.renameTo(back)
            if (friendsAside.exists()) friendsAside.renameTo(friends)
            if (keysAside.exists()) keysAside.renameTo(keys)
            throw IOException("the account could not be put back")
        }
        // The app's staging folder stays where the app stages (see retire).
        val staged = File(friendsAside, OUTGOING)
        if (staged.isDirectory && !File(friends, OUTGOING).exists()) staged.renameTo(File(friends, OUTGOING))
    }

    /** An account another app handed over, written beside this app's folders, not in place yet. */
    class Incoming internal constructor(val friends: File, val keys: File)

    /**
     * Writes the account another app hands over beside this app's folders: `fill` writes its folder into the one it
     * is given, and its secrets are sealed here. Nothing of this app's changes; on any failure what was written is
     * removed. Partial copies an earlier attempt left (the process ended during a move) are removed first: the source
     * still holds the account until the move is confirmed.
     */
    @Synchronized
    fun receive(context: Context, secrets: Map<String, ByteArray>, fill: (File) -> Unit): Incoming {
        val base = base(context)
        base.listFiles()?.filter { it.name.startsWith("Friends.incoming-") || it.name.startsWith("FriendsKeys.incoming-") }
            ?.forEach { it.deleteRecursively() }
        val stamp = stamp()
        val incoming = File(base, "Friends.incoming-$stamp")
        val incomingKeys = File(base, "FriendsKeys.incoming-$stamp")
        try {
            if (!incoming.mkdirs() || !incomingKeys.mkdirs()) throw IOException("no room for the account")
            fill(incoming)
            if (!File(incoming, STORE).isFile) throw IOException("the account came without its store")
            for ((name, secret) in secrets) {
                if (!name.matches(Regex("[A-Za-z0-9._-]{1,64}")) || name.startsWith(".")) continue
                FileOutputStream(File(incomingKeys, "$name.sealed")).use {
                    it.write(seal(name, secret))
                    it.fd.sync()
                }
            }
            for (dir in listOf(incoming, incomingKeys)) {
                dir.setReadable(false, false); dir.setReadable(true, true)
                dir.setExecutable(false, false); dir.setExecutable(true, true)
            }
            return Incoming(incoming, incomingKeys)
        } catch (e: Throwable) {
            incoming.deleteRecursively()
            incomingKeys.deleteRecursively()
            throw e
        }
    }

    /** What [receive] wrote, removed (the move did not happen). */
    fun discard(incoming: Incoming) {
        incoming.friends.deleteRecursively()
        incoming.keys.deleteRecursively()
    }

    /**
     * Puts what [receive] wrote in place: this app's folders go aside (retired, never deleted) and the new ones take
     * their place, a few renames. On failure this app's folders are as they were and the new ones are removed.
     */
    @Synchronized
    fun place(context: Context, incoming: Incoming) {
        val base = base(context)
        val stamp = stamp()
        try {
            val friends = friends(context)
            val keys = keys(context)
            val friendsAside = retiredName(base, friends.name, stamp)
            val keysAside = retiredName(base, keys.name, stamp)
            if (friends.exists() && !friends.renameTo(friendsAside)) throw IOException("Friends could not be put aside")
            if (keys.exists() && !keys.renameTo(keysAside)) {
                friendsAside.renameTo(friends)
                throw IOException("FriendsKeys could not be put aside")
            }
            val movedFriends = incoming.friends.renameTo(friends)
            if (!movedFriends || !incoming.keys.renameTo(keys)) {
                // Back as it was: the new folder goes back to be removed, the old ones return.
                if (movedFriends) friends.renameTo(incoming.friends)
                if (friendsAside.exists()) friendsAside.renameTo(friends)
                if (keysAside.exists()) keysAside.renameTo(keys)
                throw IOException("the account could not be put in place")
            }
            // The app's staging folder stays where the app stages (see retire).
            val staged = File(friendsAside, OUTGOING)
            if (staged.isDirectory && !File(friends, OUTGOING).exists()) staged.renameTo(File(friends, OUTGOING))
        } finally {
            // Only what was not put in place.
            discard(incoming)
        }
    }

    /** Takes the account another app exported as a zip stream (writeFolder): [receive] then [place]. */
    fun import(context: Context, folder: InputStream, secrets: Map<String, ByteArray>) =
        place(context, receive(context, secrets) { readFolder(folder, it) })
}
