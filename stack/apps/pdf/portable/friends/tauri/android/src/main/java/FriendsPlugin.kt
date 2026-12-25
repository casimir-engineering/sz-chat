// The Kotlin half of tauri-plugin-szfriends (ADR 0015 § 7, § 10, § 17). Rust calls it (src/phone/native.rs); the
// page never does. It starts nothing by itself: each command answers one call.
//
// - dirs: the no-backup directory Friends keeps its files in (Auto Backup and device transfers skip it), and the
//   Android version.
// - seal, unseal, forget: the Friends key, sealed with an AES-GCM key the Android Keystore holds and never exports.
// - share: a received file to Save… (the system's document picker), Share… (the share sheet) or Show in SZ Files.
// - locate: a received file shown in SZ Files, selected (Locate).
// - openFile: a received file, any format, in the app that opens it (an APK in the system's installer).
// - pickFiles, sharedFiles: Attach files (SZ Files' picker when it is installed, else the system's document picker;
//   any type, several at once) and files other
//   apps shared with this one (ShareActivity), each copied into the folder Rust names as it is read.
// - publishDownload: a received file into the public Downloads through MediaStore (Android 10 and later, no
//   permission), hidden while it is written (IS_PENDING), named "Name (2).ext" beside one of the same name.
// - openUrl: a web or mail link, or one of the system's settings screens.
// - notifySetup, notifyPost, notifyWithdraw, notifyPermission, notifyAsk, notifyBackground: Friends' notifications
//   (notify/Notifications.kt, src/phone/notify.rs); a tap on one reports its key to the core.
//
// It extends NearbyPlugin, whose commands it answers too: Tauri keeps one Kotlin plugin per Tauri plugin, and a
// second one registered for szfriends replaced the first, so Nearby's calls never reached it.

package com.shenzhen.friends

import android.app.Activity
import android.app.AlertDialog
import android.content.ClipData
import android.content.ContentResolver
import android.content.ContentValues
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.MediaStore
import android.provider.OpenableColumns
import android.provider.Settings
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.webkit.MimeTypeMap
import android.widget.Toast
import androidx.activity.result.ActivityResult
import androidx.appcompat.app.AppCompatActivity
import androidx.core.content.FileProvider
import app.tauri.annotation.ActivityCallback
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.shenzhen.friends.nearby.NearbyPlugin
import app.shenzhen.friends.home.FriendsHome
import app.shenzhen.friends.notify.Notifications
import app.shenzhen.friends.notify.ReplyLabels
import app.shenzhen.friends.notify.Request
import app.tauri.plugin.Channel
import java.io.File
import java.io.FileOutputStream
import java.io.InputStream
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/** "Name (2).ext", "Name (3).ext"… as the Friends core names a clash; the extension stays (16 characters at most). */
internal fun numberedName(name: String, n: Int): String {
  val dot = name.lastIndexOf('.')
  val extension = if (dot > 0 && dot < name.length - 1 && name.length - dot - 1 <= 16) name.substring(dot) else ""
  val base = if (extension.isEmpty()) name else name.substring(0, dot)
  return "$base ($n)$extension"
}

/** A received file the share sheet or the document picker gets: a file Friends published, or a MediaStore item. */
private class Received(val name: String, val open: () -> InputStream?)

/** Received files shared with other apps, as copies in the cache (res/xml/szfriends_share_paths.xml). */
class FriendsShareProvider : FileProvider()

@InvokeArg
class KeyArgs {
  lateinit var alias: String
  var data: String? = null
}

@InvokeArg
class PathArgs {
  lateinit var path: String
  /** Where the file is on this phone when `path` is a content URI the phone's Friends home gave (ADR 0030). */
  var locate: String? = null
}

@InvokeArg
class PublishArgs {
  lateinit var path: String
  lateinit var name: String
}

@InvokeArg
class FolderArgs {
  lateinit var folder: String
}

/** "Send to a friend" in the system's share sheet (AndroidManifest.xml): the files go to the app's own activity,
 * which may read them, and Friends opens on the list to choose who receives them. Any app can share here, so an
 * item this activity may not read is left out: passing it on would ask the system to grant a permission this app
 * does not have, which threw and closed the whole app. What was left out, or a share with no file in it (text, a
 * link), is said in a toast. */
class ShareActivity : Activity() {
  override fun onCreate(savedInstanceState: android.os.Bundle?) {
    super.onCreate(savedInstanceState)
    val shared = sharedUris(intent)
    val uris = shared.filter(::readable)
    val launch = packageManager.getLaunchIntentForPackage(packageName)
    var sent = false
    if (uris.isNotEmpty() && launch != null) {
      launch.action = ACTION_SHARED
      launch.putParcelableArrayListExtra(Intent.EXTRA_STREAM, ArrayList(uris))
      val clip = ClipData.newRawUri("", uris[0])
      uris.drop(1).forEach { clip.addItem(ClipData.Item(it)) }
      launch.clipData = clip
      launch.addFlags(
        Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP
      )
      sent = try {
        startActivity(launch)
        true
      } catch (e: RuntimeException) {
        false
      }
    }
    // Text or a link shared here carries no file; anything left out is said, so a share never ends in nothing.
    val text = when {
      shared.isEmpty() -> "Only files can be sent to a friend."
      !sent -> unopenedText(shared.size, shared.size)
      else -> unopenedText(shared.size - uris.size, shared.size)
    }
    text?.let { Toast.makeText(applicationContext, it, Toast.LENGTH_LONG).show() }
    finish()
  }

  /** Whether this app may read `uri`, as the system checks before it grants that on: a content item through a grant
   * or an open provider, a file on a path this app can read. Nothing is opened. */
  private fun readable(uri: Uri): Boolean = try {
    when (uri.scheme) {
      ContentResolver.SCHEME_CONTENT -> checkUriPermission(
        uri, android.os.Process.myPid(), android.os.Process.myUid(), Intent.FLAG_GRANT_READ_URI_PERMISSION
      ) == PackageManager.PERMISSION_GRANTED
      ContentResolver.SCHEME_FILE -> uri.path?.let { File(it).canRead() } ?: false
      else -> false
    }
  } catch (e: RuntimeException) {
    false
  }
}

/** What the person is told when `missed` of the `total` files they shared could not be read; null when none. */
internal fun unopenedText(missed: Int, total: Int): String? = when {
  missed <= 0 -> null
  missed == total && total == 1 -> "That file couldn’t be opened, so it wasn’t sent."
  missed == total -> "Those files couldn’t be opened, so they weren’t sent."
  missed == 1 -> "One file couldn’t be opened and was left out."
  else -> "$missed files couldn’t be opened and were left out."
}

/** What ShareActivity hands the app's activity. */
internal const val ACTION_SHARED = "com.shenzhen.friends.action.SHARED"

/** The content a share or a pick carries: EXTRA_STREAM (one or several) and the clip's items, each once. */
internal fun sharedUris(intent: Intent?): List<Uri> {
  if (intent == null) return emptyList()
  val found = LinkedHashSet<Uri>()
  // Another app's extras can hold anything, a class this app cannot unparcel included: that share carries nothing.
  val stream = try {
    @Suppress("DEPRECATION")
    intent.extras?.get(Intent.EXTRA_STREAM)
  } catch (e: RuntimeException) {
    null
  }
  when (stream) {
    is Uri -> found.add(stream)
    is ArrayList<*> -> stream.filterIsInstance<Uri>().forEach { found.add(it) }
  }
  intent.clipData?.let { clip -> for (i in 0 until clip.itemCount) clip.getItemAt(i).uri?.let { found.add(it) } }
  intent.data?.let { if (intent.action == Intent.ACTION_SEND || intent.action == ACTION_SHARED) found.add(it) }
  return found.filter { it.scheme == ContentResolver.SCHEME_CONTENT || it.scheme == ContentResolver.SCHEME_FILE }
    .take(100)
}

/** A name a file can have here, as the person saw it: no folder separators, no leading dot, at most 200 bytes with
 * its extension kept. */
internal fun plainName(raw: String?): String {
  var name = (raw ?: "").replace('/', '-').replace('\\', '-').replace("\u0000", "").trim().trimStart('.')
  if (name.isEmpty()) name = "File"
  while (name.toByteArray().size > 200) {
    val dot = name.lastIndexOf('.')
    val extension = if (dot > 0 && name.length - dot <= 17) name.substring(dot) else ""
    val base = name.substring(0, name.length - extension.length)
    name = base.substring(0, maxOf(1, base.length - 1)).trimEnd() + extension
  }
  return name
}

@InvokeArg
class UrlArgs {
  lateinit var url: String
}

@InvokeArg
class LocationArgs {
  lateinit var location: String
}

@InvokeArg
class NotifySetupArgs {
  lateinit var channel: Channel
  var names: Map<String, String> = emptyMap()
}

@InvokeArg
class NotifyReplyArgs {
  var label: String = ""
  var placeholder: String = ""
  var send: String = ""
}

@InvokeArg
class NotifyOpenArgs {
  var url: String = ""
}

@InvokeArg
class NotifyPostArgs {
  var key: String = ""
  var kind: String = ""
  var channel: String = ""
  var thread: String = ""
  var title: String = ""
  var body: String = ""
  var time: String? = null
  var reply: NotifyReplyArgs? = null
  var open: NotifyOpenArgs = NotifyOpenArgs()
  var silent: Boolean = false
  var history_id: String? = null
  var sender_id: String? = null
}

@InvokeArg
class NotifyThreadArgs {
  var thread: String = ""
  var keys: List<String>? = null
  var left: List<NotifyPostArgs> = emptyList()
}

@InvokeArg
class NotifyBackgroundArgs {
  var on: Boolean = false
  var title: String? = null
  var body: String? = null
  var restartTitle: String? = null
  var restartBody: String? = null
  var url: String? = null
}

private const val KEYSTORE = "AndroidKeyStore"
private const val SEALED_VERSION: Byte = 1

private fun hex(bytes: ByteArray): String = bytes.joinToString("") { "%02x".format(it) }

private fun unhex(text: String): ByteArray? {
  if (text.length % 2 != 0) return null
  return try {
    ByteArray(text.length / 2) { text.substring(it * 2, it * 2 + 2).toInt(16).toByte() }
  } catch (e: NumberFormatException) {
    null
  }
}

@TauriPlugin
class FriendsPlugin(private val activity: Activity) : NearbyPlugin(activity) {
  companion object {
    /**
     * The activity in front, for dialogs and activities started from here, when this plugin was made before any
     * activity existed (a Friends home started by a guest, ADR 0030; an app without Tauri sets it). Unset in a
     * Tauri app: the plugin's own activity.
     */
    @JvmStatic
    var uiActivity: (() -> Activity?)? = null

    /**
     * Shows a received file where the person keeps their files, with it selected; false when it cannot. SZ Files
     * sets its own (it opens the folder itself); unset, the file goes to SZ Files when it is installed.
     */
    @JvmStatic
    var locate: ((path: String) -> Boolean)? = null

    /**
     * Whether Locate can show a received file here: the app shows files itself ([locate]) or SZ Files beside it (the
     * same test suffix) does. An app declares `files.locate` in its hello when it can.
     */
    @JvmStatic
    fun showsFiles(context: android.content.Context): Boolean = locate != null || filesAppFor(context) != null

    /** SZ Files beside the app (the same test suffix), when it is installed and shows files for other apps. */
    @JvmStatic
    fun filesAppFor(context: android.content.Context): String? {
      if (FriendsHome.isolated(context)) return null
      val suffix = app.shenzhen.friends.home.FriendsHome.suffixOf(context.packageName)
      val name = if (suffix.isEmpty()) SZ_FILES else "$SZ_FILES.$suffix"
      val found = try {
        Intent(ACTION_SHOW_FILE).setPackage(name).resolveActivity(context.packageManager)
      } catch (e: Exception) {
        null
      }
      return if (found?.packageName == name) name else null
    }

    /** What SZ Files answers to show a file (its own entry point), and the extra naming the file. */
    const val ACTION_SHOW_FILE = "com.intuition.szfiles.action.SHOW_FILE"
    const val EXTRA_PATH = "com.intuition.szfiles.extra.PATH"
    private const val SZ_FILES = "com.intuition.szfiles"
    private const val APK = "application/vnd.android.package-archive"
  }

  private val ui: Activity get() = uiActivity?.invoke() ?: activity

  /** The file waiting for the document picker's answer (Save…). */
  private var saving: Received? = null
  /** Where Attach files copies what the document picker gives. */
  private var picking: File? = null
  /** Files shared from other apps (ShareActivity) that the panel has not taken yet. */
  private val shared = ArrayList<Uri>()

  override fun load(webView: android.webkit.WebView) {
    super.load(webView)
    takeShare(activity.intent)
  }

  /** A share ShareActivity forwarded: kept for the panel (sharedFiles), once. */
  private fun takeShare(intent: Intent?) {
    if (intent?.action != ACTION_SHARED) return
    val uris = sharedUris(intent)
    synchronized(shared) { uris.forEach { if (it !in shared) shared.add(it) } }
    intent.action = Intent.ACTION_MAIN
  }

  /** What `uri` is called where the person saw it, or its last path segment. */
  private fun displayName(uri: Uri): String? = try {
    activity.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use {
      if (it.moveToFirst() && !it.isNull(0)) it.getString(0) else null
    }
  } catch (e: Exception) {
    null
  } ?: uri.lastPathSegment

  /**
   * Each of `uris` copied into `folder/<n>/<name>` as it is read, in 64 KiB pieces (a large file never sits whole in
   * memory), and answered as `{files: [{path}]}`; a file that cannot be read is left out, and with `tell` the person
   * is told so (a share's item the system let through but its app no longer serves: gone, offline, its app stopped).
   */
  private fun copyInto(invoke: Invoke, folder: File, uris: List<Uri>, tell: Boolean = false) {
    Thread {
      val files = app.tauri.plugin.JSArray()
      var missed = 0
      uris.forEachIndexed { index, uri ->
        val directory = File(folder, index.toString())
        val target = File(directory, plainName(displayName(uri)))
        try {
          directory.mkdirs()
          val copied = activity.contentResolver.openInputStream(uri)?.use { input ->
            FileOutputStream(target).use { output ->
              val buffer = ByteArray(64 * 1024)
              while (true) {
                val read = input.read(buffer)
                if (read < 0) break
                output.write(buffer, 0, read)
              }
              output.fd.sync()
            }
            true
          } ?: false
          if (copied) files.put(JSObject().put("path", target.absolutePath))
          else {
            directory.deleteRecursively()
            missed++
          }
        } catch (e: Exception) {
          directory.deleteRecursively()
          missed++
        }
      }
      if (tell) unopenedText(missed, uris.size)?.let { text ->
        activity.runOnUiThread { Toast.makeText(activity.applicationContext, text, Toast.LENGTH_LONG).show() }
      }
      invoke.resolve(JSObject().put("files", files))
    }.start()
  }

  /**
   * Attach files: any type, several at once, in SZ Files' picker when SZ Files is beside the app (the same test
   * suffix), else in the system's document picker. Cancelled answers no files.
   */
  @Command
  fun pickFiles(invoke: Invoke) {
    val folder = File(invoke.parseArgs(FolderArgs::class.java).folder)
    picking = folder
    var intent = Intent(Intent.ACTION_OPEN_DOCUMENT)
      .addCategory(Intent.CATEGORY_OPENABLE)
      .setType("*/*")
      .putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true)
    filesAppFor(activity)?.let { files ->
      val direct = Intent(intent).setPackage(files)
      val found = try { direct.resolveActivity(activity.packageManager) } catch (e: Exception) { null }
      if (found?.packageName == files) intent = direct
    }
    startActivityForResult(invoke, intent, "picked")
  }

  @ActivityCallback
  fun picked(invoke: Invoke, result: ActivityResult) {
    val folder = picking
    picking = null
    val data = result.data
    if (result.resultCode != Activity.RESULT_OK || folder == null || data == null) return invoke.resolve(JSObject())
    val uris = LinkedHashSet<Uri>()
    data.clipData?.let { clip -> for (i in 0 until clip.itemCount) clip.getItemAt(i).uri?.let { uris.add(it) } }
    data.data?.let { uris.add(it) }
    if (uris.isEmpty()) return invoke.resolve(JSObject())
    copyInto(invoke, folder, uris.take(100))
  }

  /** Files other apps shared with this one, each share handed over once; none answers no files. */
  @Command
  fun sharedFiles(invoke: Invoke) {
    val folder = File(invoke.parseArgs(FolderArgs::class.java).folder)
    val uris = synchronized(shared) { ArrayList(shared).also { shared.clear() } }
    if (uris.isEmpty()) return invoke.resolve(JSObject())
    copyInto(invoke, folder, uris, tell = true)
  }

  @Command
  fun dirs(invoke: Invoke) {
    val result = JSObject()
    result.put("base", activity.noBackupFilesDir.absolutePath)
    // An absent SDK advertises no MediaStore publisher to phone/start.rs. Its
    // PhoneFolder.App branch stores every file under the private Friends home.
    if (FriendsHome.isolated(activity)) {
      result.put("name", "Android")
      return invoke.resolve(result)
    }
    result.put("sdk", Build.VERSION.SDK_INT)
    // What the person's other computers call this phone: the name in Settings ▸ About, else the model.
    val named = Settings.Global.getString(activity.contentResolver, Settings.Global.DEVICE_NAME)
    result.put("name", if (named.isNullOrBlank()) Build.MODEL else named)
    // Where Friends' log file may go, best first: the app's external folders, which `adb pull` reads. Asking for
    // them makes the system create them, owned by this app; a folder made earlier by `adb shell` is not writable
    // here, so the core takes the first one it can write to.
    val logs = org.json.JSONArray()
    listOfNotNull(activity.getExternalFilesDir(null), activity.externalMediaDirs.firstOrNull(), activity.externalCacheDir)
      .forEach { logs.put(it.absolutePath) }
    result.put("logs", logs)
    invoke.resolve(result)
  }

  @Command
  fun excludeFromBackup(invoke: Invoke) {
    // The no-backup directory is never backed up; nothing to mark.
    val result = JSObject()
    result.put("done", true)
    invoke.resolve(result)
  }

  private fun keystore(): KeyStore = KeyStore.getInstance(KEYSTORE).apply { load(null) }

  private fun key(alias: String, create: Boolean): SecretKey? {
    (keystore().getKey(alias, null) as? SecretKey)?.let { return it }
    if (!create) return null
    val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, KEYSTORE)
    val purposes = KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT
    generator.init(
      KeyGenParameterSpec.Builder(alias, purposes)
        .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
        .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
        .setKeySize(256)
        .build()
    )
    return generator.generateKey()
  }

  /** version, IV length, IV, then AES-GCM over the secret with the alias as associated data. */
  @Command
  fun seal(invoke: Invoke) {
    try {
      val args = invoke.parseArgs(KeyArgs::class.java)
      val secret = args.data?.let { unhex(it) } ?: return invoke.reject("no secret")
      val cipher = Cipher.getInstance("AES/GCM/NoPadding")
      cipher.init(Cipher.ENCRYPT_MODE, key(args.alias, true))
      cipher.updateAAD(args.alias.toByteArray())
      val iv = cipher.iv
      val body = cipher.doFinal(secret)
      secret.fill(0)
      val result = JSObject()
      result.put("sealed", hex(byteArrayOf(SEALED_VERSION, iv.size.toByte()) + iv + body))
      invoke.resolve(result)
    } catch (e: Exception) {
      invoke.reject("not sealed: ${e.javaClass.simpleName}")
    }
  }

  @Command
  fun unseal(invoke: Invoke) {
    try {
      val args = invoke.parseArgs(KeyArgs::class.java)
      val sealed = args.data?.let { unhex(it) } ?: return invoke.reject("nothing to open")
      val result = JSObject()
      val key = key(args.alias, false)
      if (key == null) {
        result.put("keyGone", true)
        return invoke.resolve(result)
      }
      if (sealed.size < 2 || sealed[0] != SEALED_VERSION) return invoke.reject("unknown format")
      val ivLength = sealed[1].toInt()
      if (sealed.size < 2 + ivLength + 16) return invoke.reject("too short")
      val iv = sealed.copyOfRange(2, 2 + ivLength)
      val cipher = Cipher.getInstance("AES/GCM/NoPadding")
      cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(128, iv))
      cipher.updateAAD(args.alias.toByteArray())
      val secret = cipher.doFinal(sealed, 2 + ivLength, sealed.size - 2 - ivLength)
      result.put("secret", hex(secret))
      secret.fill(0)
      invoke.resolve(result)
    } catch (e: Exception) {
      invoke.reject("not opened: ${e.javaClass.simpleName}")
    }
  }

  @Command
  fun forget(invoke: Invoke) {
    try {
      val args = invoke.parseArgs(KeyArgs::class.java)
      val store = keystore()
      if (store.containsAlias(args.alias)) store.deleteEntry(args.alias)
      val result = JSObject()
      result.put("done", true)
      invoke.resolve(result)
    } catch (e: Exception) {
      invoke.reject("not forgotten: ${e.javaClass.simpleName}")
    }
  }

  private fun done(invoke: Invoke, done: Boolean) {
    val result = JSObject()
    result.put("done", done)
    invoke.resolve(result)
  }

  /**
   * Save… or Share… for a received file. The person tapped Share… on it; they choose whether to keep a copy where
   * they like (the system's document picker) or send it with another app.
   */
  /** What `path` names: a file, or a content URI publishDownload answered (Android 10, where no path reads it). */
  private fun received(path: String): Received? {
    if (path.startsWith("content://")) {
      val uri = Uri.parse(path)
      // MediaStore's (publishDownload on Android 10), or a copy the phone's Friends home handed this guest (ADR 0030).
      val authority = uri.authority ?: return null
      if (authority != MediaStore.AUTHORITY && !authority.endsWith(".szfriends.share")) return null
      val name = try {
        activity.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use {
          if (it.moveToFirst()) it.getString(0) else null
        }
      } catch (e: Exception) {
        null
      } ?: return null
      return Received(name) { activity.contentResolver.openInputStream(uri) }
    }
    val file = File(path)
    if (!file.isFile) return null
    return Received(file.name) { file.inputStream() }
  }

  private fun mimeType(name: String): String =
    MimeTypeMap.getSingleton().getMimeTypeFromExtension(name.substringAfterLast('.', "").lowercase())
      ?: "application/octet-stream"

  /** SZ Files beside this app (the same test suffix), when it is installed and shows files for other apps. */
  private fun filesApp(): String? = filesAppFor(activity)

  /** Whether Locate can show `path` (a file on this phone, by its path). */
  private fun canLocate(path: String?): Boolean =
    path != null && path.startsWith("/") && (locate != null || filesApp() != null)

  /** Locate's words: SZ Files opens the folder itself. */
  private val locateLabel: String
    get() = if (app.shenzhen.friends.home.FriendsHome.baseOf(activity.packageName) == SZ_FILES) "Show in folder"
    else "Show in SZ Files"

  /** Locate: the file in SZ Files, selected. */
  private fun locateFile(path: String): Boolean {
    locate?.let { return it(path) }
    val app = filesApp() ?: return false
    val intent = Intent(ACTION_SHOW_FILE).setPackage(app).putExtra(EXTRA_PATH, path)
      .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
    return try {
      ui.startActivity(intent)
      true
    } catch (e: Exception) {
      false
    }
  }

  /** Locate on a received file (an app that declares `files.locate`): the file in SZ Files, selected. */
  @Command
  fun locate(invoke: Invoke) {
    if (FriendsHome.isolated(activity)) return invoke.reject("Files stay in this app")
    val args = invoke.parseArgs(PathArgs::class.java)
    val where = args.locate ?: args.path
    if (!canLocate(where)) return done(invoke, false)
    ui.runOnUiThread { done(invoke, locateFile(where)) }
  }

  /**
   * Save…, Share… or Show in SZ Files for a received file. The person tapped Share… on it; they choose whether to
   * keep a copy where they like (the system's document picker), send it with another app, or see it among their
   * files.
   */
  @Command
  fun share(invoke: Invoke) {
    if (FriendsHome.isolated(activity)) return invoke.reject("Files stay in this app")
    val args = invoke.parseArgs(PathArgs::class.java)
    val file = received(args.path) ?: return done(invoke, false)
    val where = args.locate ?: args.path
    val items = arrayListOf("Save…", "Share…")
    if (canLocate(where)) items.add(locateLabel)
    val ui = this.ui
    ui.runOnUiThread {
      AlertDialog.Builder(ui)
        .setTitle(file.name)
        .setItems(items.toTypedArray()) { _, which ->
          when (which) {
            0 -> save(invoke, file)
            1 -> send(invoke, file)
            else -> done(invoke, locateFile(where))
          }
        }
        .setOnCancelListener { done(invoke, false) }
        .show()
    }
  }

  /** A copy of `file` in the cache's share folder, as a content URI other apps may be granted. */
  private fun shareCopy(file: Received): Uri? {
    val root = File(activity.cacheDir, "szfriends-share")
    // Copies from earlier days go; a recent one may still be open in another app.
    root.listFiles()?.forEach { if (System.currentTimeMillis() - it.lastModified() > 24 * 3600 * 1000L) it.deleteRecursively() }
    val directory = File(root, java.util.UUID.randomUUID().toString().replace("-", ""))
    directory.mkdirs()
    val copy = File(directory, file.name)
    val copied = copy.outputStream().use { out -> file.open()?.use { it.copyTo(out) } != null }
    if (!copied) {
      directory.deleteRecursively()
      return null
    }
    return FileProvider.getUriForFile(activity, "${activity.packageName}.szfriends.share", copy)
  }

  /** The file Open waits to open once the person allowed installing apps from this one (an APK). */
  private var installing: Pair<Uri, String>? = null

  /**
   * Open for a received file, any format: the app that opens it on this phone; an app (APK) goes to the system's
   * installer, after the person allows this app to install apps if they have not. When no app opens the format,
   * the person is told so, with Show in SZ Files when it can.
   */
  @Command
  fun openFile(invoke: Invoke) {
    if (FriendsHome.isolated(activity)) return invoke.reject("Files stay in this app")
    val args = invoke.parseArgs(PathArgs::class.java)
    val file = received(args.path) ?: return done(invoke, false)
    val where = args.locate ?: args.path
    Thread {
      val uri = try {
        // A content URI is opened as it is (MediaStore's, or the home's copy); a file goes through a copy.
        if (args.path.startsWith("content://")) Uri.parse(args.path) else shareCopy(file)
      } catch (e: Exception) {
        null
      } ?: return@Thread done(invoke, false)
      val type = mimeType(file.name)
      if (type == APK && Build.VERSION.SDK_INT >= 26 && !activity.packageManager.canRequestPackageInstalls()) {
        installing = uri to type
        val settings = Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:${activity.packageName}"))
        activity.runOnUiThread { startActivityForResult(invoke, settings, "installAllowed") }
        return@Thread
      }
      view(invoke, uri, type, file.name, where)
    }.start()
  }

  @ActivityCallback
  fun installAllowed(invoke: Invoke, result: ActivityResult) {
    val (uri, type) = installing ?: return done(invoke, false)
    installing = null
    if (Build.VERSION.SDK_INT >= 26 && !activity.packageManager.canRequestPackageInstalls()) return done(invoke, false)
    view(invoke, uri, type, null, null)
  }

  private fun view(invoke: Invoke, uri: Uri, type: String, name: String?, where: String?) {
    val intent = Intent(Intent.ACTION_VIEW).setDataAndType(uri, type)
      .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
    val ui = this.ui
    ui.runOnUiThread {
      try {
        ui.startActivity(intent)
        done(invoke, true)
      } catch (e: android.content.ActivityNotFoundException) {
        val dialog = AlertDialog.Builder(ui)
          .setTitle(name ?: "This file")
          .setMessage("No app on this phone opens this kind of file.")
          .setPositiveButton("OK", null)
        if (canLocate(where)) dialog.setNeutralButton(locateLabel) { _, _ -> locateFile(where!!) }
        dialog.show()
        done(invoke, false)
      } catch (e: Exception) {
        done(invoke, false)
      }
    }
  }

  private fun save(invoke: Invoke, file: Received) {
    saving = file
    val intent = Intent(Intent.ACTION_CREATE_DOCUMENT)
      .addCategory(Intent.CATEGORY_OPENABLE)
      .setType(mimeType(file.name))
      .putExtra(Intent.EXTRA_TITLE, file.name)
    startActivityForResult(invoke, intent, "saved")
  }

  @ActivityCallback
  fun saved(invoke: Invoke, result: ActivityResult) {
    val file = saving
    saving = null
    val target = result.data?.data
    if (result.resultCode != Activity.RESULT_OK || file == null || target == null) return done(invoke, false)
    Thread {
      val copied = try {
        activity.contentResolver.openOutputStream(target, "w")?.use { out ->
          file.open()?.use { it.copyTo(out) } != null
        } ?: false
      } catch (e: Exception) {
        false
      }
      done(invoke, copied)
    }.start()
  }

  private fun send(invoke: Invoke, file: Received) {
    Thread {
      try {
        // A copy in the cache, so no other app is ever handed a path into the Friends directory.
        val uri = shareCopy(file) ?: return@Thread done(invoke, false)
        val intent = Intent(Intent.ACTION_SEND)
          .setType(mimeType(file.name))
          .putExtra(Intent.EXTRA_STREAM, uri)
          .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        val ui = this.ui
        ui.runOnUiThread { ui.startActivity(Intent.createChooser(intent, null)) }
        done(invoke, true)
      } catch (e: Exception) {
        done(invoke, false)
      }
    }.start()
  }

  /** Whether Downloads already shows `name` as one of this app's items, or as a file this app can see. */
  private fun taken(resolver: ContentResolver, collection: Uri, name: String): Boolean {
    val where = "${MediaStore.MediaColumns.DISPLAY_NAME} = ? AND ${MediaStore.MediaColumns.RELATIVE_PATH} = ?"
    val relative = "${Environment.DIRECTORY_DOWNLOADS}/"
    val listed = try {
      resolver.query(collection, arrayOf(MediaStore.MediaColumns._ID), where, arrayOf(name, relative), null)
        ?.use { it.count > 0 } ?: false
    } catch (e: Exception) {
      false
    }
    @Suppress("DEPRECATION")
    val downloads = Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS)
    return listed || File(downloads, name).exists()
  }

  /**
   * A received file, checked by Friends, into the public Downloads (MediaStore.Downloads, Android 10 and later; no
   * permission): pending (invisible) until every byte is written and synced, under a name no other item has. Answers
   * where Friends finds it again: the file's path where this app can read it by path (Android 11 and later), else
   * the item's content URI; and the name it got. Android 9 and earlier: refused, and Friends keeps the file itself.
   */
  @Command
  fun publishDownload(invoke: Invoke) {
    if (FriendsHome.isolated(activity)) return invoke.reject("Private downloads only")
    val args = invoke.parseArgs(PublishArgs::class.java)
    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) return invoke.reject("no MediaStore downloads")
    Thread {
      val resolver = activity.contentResolver
      val collection = MediaStore.Downloads.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY)
      var item: Uri? = null
      try {
        val source = File(args.path)
        var name = args.name
        var n = 2
        while (taken(resolver, collection, name) && n < 10000) name = numberedName(args.name, n++)
        val values = ContentValues().apply {
          put(MediaStore.MediaColumns.DISPLAY_NAME, name)
          put(MediaStore.MediaColumns.MIME_TYPE, mimeType(name))
          put(MediaStore.MediaColumns.RELATIVE_PATH, "${Environment.DIRECTORY_DOWNLOADS}/")
          put(MediaStore.MediaColumns.IS_PENDING, 1)
        }
        val uri = resolver.insert(collection, values) ?: throw IllegalStateException("not inserted")
        item = uri
        resolver.openFileDescriptor(uri, "w")?.use { descriptor ->
          FileOutputStream(descriptor.fileDescriptor).use { out ->
            source.inputStream().use { it.copyTo(out) }
            out.flush()
            out.fd.sync()
          }
        } ?: throw IllegalStateException("not opened")
        resolver.update(uri, ContentValues().apply { put(MediaStore.MediaColumns.IS_PENDING, 0) }, null, null)
        // MediaStore may have changed the name to keep it unique among other apps' items.
        val shown = resolver.query(uri, arrayOf(MediaStore.MediaColumns.DISPLAY_NAME), null, null, null)?.use {
          if (it.moveToFirst()) it.getString(0) else null
        } ?: name
        @Suppress("DEPRECATION")
        val file = File(Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS), shown)
        val readable = Build.VERSION.SDK_INT >= Build.VERSION_CODES.R && file.canRead()
        val result = JSObject()
        result.put("location", if (readable) file.absolutePath else uri.toString())
        result.put("name", shown)
        invoke.resolve(result)
      } catch (e: Exception) {
        item?.let { try { resolver.delete(it, null, null) } catch (ignored: Exception) {} }
        invoke.reject("not saved: ${e.javaClass.simpleName}")
      }
    }.start()
  }

  // A received file publishDownload left as a MediaStore item (Android 10): its size now, or none once the person
  // deleted it; and a copy Rust can read, to give it to the person's other computers or a friend again.
  private fun mediaItem(location: String): Uri? =
    Uri.parse(location).takeIf { it.scheme == "content" && it.authority == MediaStore.AUTHORITY }

  @Command
  fun downloadSize(invoke: Invoke) {
    val uri = mediaItem(invoke.parseArgs(LocationArgs::class.java).location)
    val result = JSObject()
    try {
      activity.contentResolver.query(uri ?: return invoke.resolve(result), arrayOf(OpenableColumns.SIZE), null, null,
        null)?.use { if (it.moveToFirst() && !it.isNull(0)) result.put("size", it.getLong(0)) }
    } catch (e: Exception) {
      // Gone, or no longer ours: no size.
    }
    invoke.resolve(result)
  }

  @Command
  fun downloadCopy(invoke: Invoke) {
    val uri = mediaItem(invoke.parseArgs(LocationArgs::class.java).location) ?: return invoke.resolve(JSObject())
    Thread {
      val result = JSObject()
      try {
        val directory = File(activity.cacheDir, "friends-out").apply { mkdirs() }
        val copy = File(directory, uri.lastPathSegment ?: "item")
        activity.contentResolver.openInputStream(uri)?.use { input -> copy.outputStream().use { input.copyTo(it) } }
        result.put("path", copy.absolutePath)
      } catch (e: Exception) {
        // Not readable now: no path.
      }
      invoke.resolve(result)
    }.start()
  }

  /** The core started: where taps, replies and permission changes go, and the channels' names from the catalog. */
  @Command
  fun notifySetup(invoke: Invoke) {
    val args = invoke.parseArgs(NotifySetupArgs::class.java)
    Notifications.responses = args.channel
    Notifications.setChannels(activity, args.names)
    // Friends runs again: the note that it stopped at a restart goes.
    Notifications.cancelRestarted(activity)
    val background = Notifications.preferences(activity).getBoolean(Notifications.BACKGROUND_ON, false)
    invoke.resolve(JSObject().put("permission", Notifications.permission(activity)).put("background", background))
    Notifications.report(activity, always = true)
    // The tap that started the app, before the core was there to hear it.
    reportOpened(activity.intent)
  }

  @Command
  fun notifyPost(invoke: Invoke) {
    done(invoke, Notifications.post(activity, noticeRequest(invoke.parseArgs(NotifyPostArgs::class.java))))
  }

  private fun noticeRequest(args: NotifyPostArgs): Request {
    val reply = args.reply?.let { ReplyLabels(it.label, it.placeholder, it.send) }
    return Request(args.key, args.kind, args.channel, args.thread, args.title, args.body, args.time,
      args.open.url, reply, args.silent, args.history_id, args.sender_id)
  }

  @Command
  fun notifyWithdraw(invoke: Invoke) {
    val args = invoke.parseArgs(NotifyThreadArgs::class.java)
    val keys = args.keys
    if (keys == null) Notifications.withdraw(activity, args.thread)
    else Notifications.withdrawSome(activity, args.thread, keys, args.left.map { noticeRequest(it) })
    done(invoke, true)
  }

  @Command
  fun notifyPermission(invoke: Invoke) {
    invoke.resolve(JSObject().put("permission", Notifications.permission(activity)))
  }

  /** Settings' Allow: the system's dialog, while it may still show it; the answer arrives as a permission event. */
  @Command
  fun notifyAsk(invoke: Invoke) {
    done(invoke, askNotifications())
  }

  @Command
  fun notifyBackground(invoke: Invoke) {
    val args = invoke.parseArgs(NotifyBackgroundArgs::class.java)
    try {
      if (FriendsHome.isolated(activity)) {
        Notifications.setBackground(activity, args.on, "Friends", "Background delivery enabled", null,
          "Friends", "Open the app to resume delivery")
      } else {
        Notifications.setBackground(activity, args.on, args.title, args.body, args.url, args.restartTitle, args.restartBody)
      }
      done(invoke, true)
    } catch (e: Exception) {
      // Android refuses a foreground service started from the background: it starts when the app is next in front.
      done(invoke, false)
    }
  }

  override fun onNewIntent(intent: Intent) {
    takeShare(intent)
    reportOpened(intent)
  }

  /** A notification's tap: the app opens on its URL (the deep-link plugin hears that); the core hears its key. */
  private fun reportOpened(intent: Intent?) {
    val key = intent?.getStringExtra(Notifications.EXTRA_KEY) ?: return
    if (Notifications.send(JSObject().put("kind", "open").put("key", key))) intent.removeExtra(Notifications.EXTRA_KEY)
  }

  override fun onResume(activity: AppCompatActivity) {
    super.onResume(activity)
    // The service could not start while the app was in the background: it starts now, with the app in front.
    if (Notifications.preferences(activity).getBoolean(Notifications.BACKGROUND_ON, false)) {
      try {
        Notifications.setBackground(activity, true, null, null, null)
      } catch (e: Exception) {
        // Refused: the switch stays on, and the next time the app is in front tries again.
      }
    }
  }

  // ---- One Friends per phone (ADR 0030 § 5): the home commands for src/link/guest.rs, answered by
  // app.shenzhen.friends.home.TauriGuest. Those that wait on the home run on a thread of their own. ----

  @InvokeArg
  class HomeForegroundArgs {
    var inFront: Boolean = false
  }

  @InvokeArg
  class HomeFetchArgs {
    lateinit var path: String
    lateinit var folder: String
    var inFriends: Boolean = false
  }

  @InvokeArg
  class HomeStopArgs {
    lateinit var channel: Channel
  }

  private fun answer(invoke: Invoke, values: Map<String, Any?>) {
    val result = JSObject()
    values.forEach { (key, value) -> if (value != null) result.put(key, value) }
    invoke.resolve(result)
  }

  private fun onThread(work: () -> Unit) = Thread(work, "szfriends-home").start()

  @Command
  fun homeRole(invoke: Invoke) = onThread {
    // Always an answer: Rust waits for one before it runs a core of its own or reaches the home's.
    try {
      answer(invoke, app.shenzhen.friends.home.TauriGuest.role(activity))
    } catch (e: Exception) {
      invoke.reject(e.toString())
    }
  }

  @Command
  fun homeConnect(invoke: Invoke) = onThread {
    answer(invoke, app.shenzhen.friends.home.TauriGuest.connect(activity))
  }

  @Command
  fun homeForeground(invoke: Invoke) {
    val inFront = invoke.parseArgs(HomeForegroundArgs::class.java).inFront
    answer(invoke, emptyMap())
    onThread { app.shenzhen.friends.home.TauriGuest.foreground(activity, inFront) }
  }

  @Command
  fun homeStage(invoke: Invoke) = onThread {
    val path = invoke.parseArgs(PathArgs::class.java).path
    answer(invoke, mapOf("path" to app.shenzhen.friends.home.TauriGuest.stage(activity, path)))
  }

  @Command
  fun homeFetch(invoke: Invoke) = onThread {
    val args = invoke.parseArgs(HomeFetchArgs::class.java)
    val copy = app.shenzhen.friends.home.TauriGuest.fetch(activity, args.path, args.folder, args.inFriends)
    answer(invoke, mapOf("path" to copy))
  }

  /** Standalone: Rust's channel that stops this app's core; a home taking the account calls it (TauriGuest). */
  @Command
  fun homeStopHook(invoke: Invoke) {
    val channel = invoke.parseArgs(HomeStopArgs::class.java).channel
    app.shenzhen.friends.home.TauriGuest.standalone(activity) { channel.send(JSObject().put("kind", "stop")) }
    answer(invoke, emptyMap())
  }

  // ---- end of the home commands ----

  @Command
  fun openUrl(invoke: Invoke) {
    val url = invoke.parseArgs(UrlArgs::class.java).url
    val intent = when (url) {
      "szfriends-settings:app" ->
        Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", activity.packageName, null))
      "szfriends-settings:notifications" ->
        if (Build.VERSION.SDK_INT >= 26) {
          Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).putExtra(Settings.EXTRA_APP_PACKAGE, activity.packageName)
        } else {
          Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", activity.packageName, null))
        }
      "szfriends-settings:bluetooth" -> Intent(Settings.ACTION_BLUETOOTH_SETTINGS)
      "szfriends-settings:wifi" -> Intent(Settings.ACTION_WIFI_SETTINGS)
      else -> {
        val uri = Uri.parse(url)
        if (uri.scheme !in setOf("https", "http", "mailto")) return done(invoke, false)
        if (FriendsHome.isolated(activity)) return done(invoke, false)
        Intent(Intent.ACTION_VIEW, uri)
      }
    }
    val ui = this.ui
    ui.runOnUiThread {
      val opened = try {
        ui.startActivity(intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        true
      } catch (e: Exception) {
        false
      }
      done(invoke, opened)
    }
  }
}
