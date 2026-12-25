package org.telegram.friends

import android.app.*
import android.app.job.*
import android.content.*
import android.net.Uri
import android.provider.Settings
import androidx.core.content.FileProvider
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.MutableStateFlow
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import java.io.File
import java.io.IOException
import java.util.concurrent.TimeUnit

private const val DAILY = 87124
private const val CHECK = 87125
private const val NOTICE = 87126
private const val CHANNEL = "app_updates"
private const val DAY = 86_400_000L
private const val INVALID = "Couldn’t verify update"

internal data class UpdateState(
    val message: String = "Check for updates",
    val release: Release? = null,
    val ready: Boolean = false,
    val busy: Boolean = false,
    val progress: Float? = null,
    /** What the download weighs: less than the package if what changed is enough. */
    val size: Long? = null,
    /** How far the download is, also while it is paused. */
    val pace: Pace? = null,
    /** A paused download goes on without the person. */
    val resumes: Boolean = false,
)

internal object Updates {
    private lateinit var app: Context
    private val prefs by lazy { app.getSharedPreferences("updates", Context.MODE_PRIVATE) }
    private val folder by lazy { File(app.filesDir, "updates").apply { mkdirs() } }
    private val jobs by lazy { app.getSystemService(JobScheduler::class.java) }
    private val notices by lazy { app.getSystemService(NotificationManager::class.java) }
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val lock = Mutex()
    private lateinit var initialized: Deferred<Unit>
    private val staging by lazy { File(folder, "pending.apk") }
    val state = MutableStateFlow(UpdateState())
    val auto = MutableStateFlow(true)
    private val build get() = BuildConfig.VERSION_CODE
    private fun apk(release: Release) = File(folder, "${release.build}.apk")
    private fun small(next: Release) = if (prefs.getInt("whole", 0) == next.build) null else UpdateDelta.of(app, next)
    private fun saved() = prefs.getString("manifest", null)?.let { Release.parse(it, BuildConfig.UPDATE_KEY) }
        ?.takeIf { it.build > build }

    fun start(context: Context) {
        if (!BuildConfig.UPDATE_ENABLED) return
        app = context.applicationContext
        auto.value = prefs.getBoolean("auto", true)
        initialized = scope.async {
            staging.delete()
            val cached = runCatching { saved() }.getOrNull()
            prune(cached)
            if (cached != null) {
                val file = apk(cached)
                if (file.exists() && runCatching { cached.verify(app, file) }.isSuccess) {
                    state.value = UpdateState("Ready to install", cached, ready = true)
                } else {
                    file.delete()
                    notices.cancel(NOTICE)
                    prefs.edit().remove("notified").apply()
                    val queued = prefs.getInt("requested", 0) == cached.build
                    state.value = UpdateState(if (queued) "Download queued" else "Update available", cached, size = small(cached)?.size)
                }
            } else {
                notices.cancel(NOTICE)
                if (prefs.contains("checked")) state.value = UpdateState("Up to date")
            }
            if (jobs.getPendingJob(DAILY) == null) {
                jobs.schedule(job(DAILY).setPeriodic(DAY, TimeUnit.HOURS.toMillis(1)).build())
            }
            Unit
        }
        if (!BuildConfig.UPDATE_TEST) scope.launch {
            FriendsHost.list.collect { row ->
                hint(row?.optJSONObject("szchat_update")?.optInt("android") ?: 0)
            }
        }
    }

    private fun job(id: Int) = JobInfo.Builder(id, ComponentName(app, UpdateJob::class.java))
        .setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY).setPersisted(true)
        .setBackoffCriteria(30_000, JobInfo.BACKOFF_POLICY_EXPONENTIAL)

    // After a break the job waits longer each time. [now]: the person is here, so not that long. Only while no check runs.
    private fun queue(now: Boolean = false) {
        if (now || jobs.getPendingJob(CHECK) == null) jobs.schedule(job(CHECK).build())
    }

    fun foreground() {
        if (!BuildConfig.UPDATE_ENABLED) return
        scope.launch {
            initialized.await()
            lock.withLock {
                val age = System.currentTimeMillis() - prefs.getLong("checked", 0L)
                val pending = state.value.release?.build
                if (age !in 0 until DAY || (pending != null && !state.value.ready &&
                        (auto.value || prefs.getInt("requested", 0) == pending))) queue(now = true)
            }
        }
    }

    // The system lets a job that comes again wait for minutes. Whoever looks at the page needn't.
    fun again() {
        scope.launch {
            initialized.await()
            lock.withLock { if (state.value.resumes) queue(now = true) }
        }
    }

    // Friends reports only release numbers over authenticated sessions.
    // A peer can prompt a rate-limited check but cannot supply a URL or file.
    fun hint(number: Int) {
        if (!BuildConfig.UPDATE_ENABLED || number <= build) return
        scope.launch {
            initialized.await()
            lock.withLock {
                val now = System.currentTimeMillis()
                if (number <= prefs.getInt("highest", 0) ||
                    now - prefs.getLong("hinted", 0L) in 0 until 60_000L) return@withLock
                prefs.edit().putLong("hinted", now).apply()
                queue()
            }
        }
    }

    private fun prune(keep: Release?) {
        folder.listFiles()?.forEach { f ->
            if (f.name.matches(Regex("[0-9]+[.](part|pieces|got|got[.]new|delta|delta[.]got|delta[.]got[.]new|apk)")) && f.name.substringBefore('.').toIntOrNull() != keep?.build) f.delete()
        }
    }

    fun automatic(enabled: Boolean) {
        auto.value = enabled
        prefs.edit().putBoolean("auto", enabled).apply()
        if (enabled && !state.value.ready) queue()
    }

    fun manual(download: Boolean = false) {
        if (state.value.busy) return
        val requested = if (download) state.value.release?.build else null
        scope.launch {
            initialized.await()
            if (requested == null) {
                if (checkNow()) queue()
            } else {
                // Only this build is authorized when automatic downloads are off.
                lock.withLock {
                    val current = state.value
                    if (current.release?.build != requested || current.ready) return@withLock
                    if (prefs.edit().putInt("requested", requested).commit()) {
                        state.value = current.copy(message = "Download queued", resumes = false)
                        queue(now = true)
                    } else {
                        state.value = current.copy(message = "Couldn’t save download")
                    }
                }
            }
        }
    }

    // Returns true for transient transport failures only. JobScheduler then
    // resumes the partial file under its network and backoff constraints.
    suspend fun checkNow(): Boolean {
        initialized.await()
        return lock.withLock { checkLocked() }
    }

    private suspend fun checkLocked(): Boolean {
        val prior = state.value
        var candidate: Release? = null
        var pace: Pace? = null
        var load: Long? = null
        val context = currentCoroutineContext()
        fun paused(full: Boolean = false) = UpdateState(if (full) "Not enough free space" else "Download paused", candidate,
            size = load, pace = pace?.copy(speed = null, still = false), resumes = !full && candidate != null && (auto.value || prefs.getInt("requested", 0) == candidate?.build))
        return try {
            state.value = UpdateState("Checking…", busy = true)
            val sources = updateSources()
            val highest = prefs.getInt("highest", 0)
            val old = runCatching { saved() }.getOrNull()
            val (selected, body, next) = sources.firstVerified { source ->
                context.ensureActive()
                val raw = source.fetchRelease()
                val signed = Release.parse(raw, BuildConfig.UPDATE_KEY)
                if ((highest > build && signed.build < highest) ||
                    (old?.build == signed.build && old.sha256 != signed.sha256)) throw UntrustedUpdate()
                Triple(source, raw, signed)
            }
            if (next.build <= build) {
                prefs.edit().remove("manifest").remove("requested").putLong("checked", System.currentTimeMillis()).apply()
                notices.cancel(NOTICE)
                prune(null)
                state.value = UpdateState("Up to date")
                return false
            }
            candidate = next
            val download = prefs.getInt("requested", 0) == next.build
            if (!download) prefs.edit().remove("requested").apply()
            if (old?.build != next.build) notices.cancel(NOTICE)
            prefs.edit().putInt("highest", next.build).putString("manifest", body)
                .putLong("checked", System.currentTimeMillis()).commit()
            prune(next)
            val file = apk(next)
            val part = File(folder, "${next.build}.part")
            // Once it has come to fetching the whole package one source after another, it stays with that.
            val delta = if (file.exists() || part.exists()) null else small(next)
            load = delta?.size
            if (!file.exists() && !download && !auto.value) {
                state.value = UpdateState("Update available", next, size = load)
                return false
            }
            if (!file.exists()) {
                val pieces = File(folder, "${next.build}.pieces")
                val list = File(folder, "${next.build}.got")
                state.value = UpdateState("Downloading…", next, busy = true, progress = 0f, size = load)
                val downloads = listOf(selected) + sources.drop(1).filter { it !== selected }
                val active = { context.isActive && (download || auto.value) }
                fun report(at: Pace) {
                    pace = at
                    state.value = UpdateState("Downloading…", next, busy = true, progress = at.got.toFloat() / (load ?: next.size), size = load, pace = at)
                }
                // Only what changed, if that goes. Whatever fails here, the whole package is fetched instead.
                val rebuilt = delta != null && run {
                    val changes = File(folder, "${next.build}.delta")
                    val listed = File(folder, "${next.build}.delta.got")
                    val fetch = PieceDownload(next.parcel(delta), changes, listed)
                    try {
                        if (folder.usableSpace < next.size + delta.size - fetch.here() + MARGIN) throw NoSpaceLeft()
                        fetch.run(downloads, active, ::report)
                        context.ensureActive()
                        state.value = UpdateState("Verifying…", next, busy = true, size = load)
                        // Noted before: should the app die in there, it must not come here again.
                        if (!prefs.edit().putInt("whole", next.build).commit()) throw IllegalStateException()
                        UpdateDelta.rebuild(app, delta, changes, staging, next.size)
                        next.verify(app, staging)
                        true
                    } catch (e: CancellationException) { throw e }
                    catch (e: Throwable) {
                        // It is on its way and only broke off: the rest of it later, not everything now.
                        if (e is IOException && e !is WrongAnswer && e !is NoSpaceLeft && fetch.came) throw e
                        if (e is NoSpaceLeft || e !is IOException) {
                            // Without room for both, the whole package may still fit.
                            if (e !is NoSpaceLeft) prefs.edit().putInt("whole", next.build).apply()
                            changes.delete()
                            listed.delete()
                        }
                        staging.delete()
                        load = null
                        pace = null
                        false
                    }
                }
                fun check(whole: File) {
                    context.ensureActive()
                    if (!whole.renameTo(staging)) throw IOException()
                    state.value = UpdateState("Verifying…", next, busy = true)
                    next.verify(app, staging)
                }
                // One source with wrong bytes must not spoil what the others have: then each one alone, one after another.
                // The part says that it has come to this, so that it goes on there after a break.
                fun alone() {
                    part.delete()
                    staging.delete()
                    if (!part.createNewFile()) throw IOException()
                }
                val whole = rebuilt || !part.exists() && try {
                    PieceDownload(next.parcel, pieces, list).run(downloads, active, ::report)
                    check(pieces)
                    true
                } catch (_: UntrustedUpdate) { false }
                catch (_: WrongAnswer) { false }
                if (!whole) {
                    if (!part.exists()) alone()
                    pieces.delete()
                    downloads.firstVerified { source ->
                        val meter = Meter()
                        try {
                            next.download(source, part, active) { report(meter.at(it)) }
                            check(part)
                        } catch (bad: UntrustedUpdate) {
                            alone()
                            throw bad
                        }
                    }
                }
                if (!staging.renameTo(file)) throw IOException()
                folder.listFiles()?.forEach { if (it.name.startsWith("${next.build}.") && it != file) it.delete() }
            } else {
                state.value = UpdateState("Verifying…", next, busy = true)
                next.verify(app, file)
            }
            prefs.edit().remove("requested").apply()
            state.value = UpdateState("Ready to install", next, ready = true)
            if (prefs.getInt("notified", 0) != next.build) runCatching { notifyReady(next) }
            false
        } catch (e: CancellationException) {
            state.value = paused()
            if (!context.isActive) throw e
            false
        } catch (e: IOException) {
            state.value = if (prior.ready && (candidate == null || candidate == prior.release)) prior
                else if (candidate == null) UpdateState("Couldn’t check for updates")
                else paused(full = e is NoSpaceLeft)
            true
        } catch (_: Exception) {
            candidate?.let {
                folder.listFiles()?.forEach { f -> if (f.name.startsWith("${it.build}.")) f.delete() }
                notices.cancel(NOTICE)
                prefs.edit().remove("requested").remove("notified").apply()
            }
            state.value = if (prior.ready && candidate == null) prior.copy(message = INVALID) else UpdateState(INVALID)
            false
        } finally {
            staging.delete()
        }
    }

    private fun notifyReady(next: Release) {
        notices.createNotificationChannel(NotificationChannel(CHANNEL, "App updates", NotificationManager.IMPORTANCE_LOW).apply {
            setSound(null, null)
            enableVibration(false)
            setShowBadge(false)
        })
        if (!notices.areNotificationsEnabled()) return
        val intent = Intent(app, UpdateActivity::class.java)
        val pending = PendingIntent.getActivity(app, NOTICE, intent,
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        val notification = Notification.Builder(app, CHANNEL)
            .setContentTitle("Update ready").setContentText("SZ Chat · Build ${next.build}")
            .setSmallIcon(android.R.drawable.stat_sys_download_done)
            .setContentIntent(pending).setAutoCancel(true).setOnlyAlertOnce(true).build()
        notices.notify(NOTICE, notification)
        prefs.edit().putInt("notified", next.build).apply()
    }

    fun install(activity: Activity) {
        val current = state.value
        if (!current.ready || current.busy || activeCall()) return
        scope.launch {
            initialized.await()
            lock.withLock {
                if (current != state.value) return@withLock
                state.value = current.copy(message = "Verifying…", busy = true)
                try {
                    val next = saved() ?: throw UntrustedUpdate()
                    if (next != current.release) throw UntrustedUpdate()
                    val file = apk(next)
                    next.verify(app, file)
                    withContext(Dispatchers.Main) {
                        if (activity.isFinishing || activity.isDestroyed || !activity.hasWindowFocus() || activeCall()) {
                            state.value = current
                            return@withContext
                        }
                        val allowed = app.packageManager.canRequestPackageInstalls()
                        val intent = if (!allowed) {
                            Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:${app.packageName}"))
                        } else {
                            val uri = FileProvider.getUriForFile(app, "${app.packageName}.updates", file)
                            Intent(Intent.ACTION_VIEW).setDataAndType(uri, "application/vnd.android.package-archive")
                                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                        }
                        state.value = if (allowed) current else current.copy(message = "Allow updates, then tap Install update")
                        activity.startActivity(intent)
                    }
                } catch (_: UntrustedUpdate) {
                    current.release?.let { apk(it).delete() }
                    notices.cancel(NOTICE)
                    prefs.edit().remove("notified").apply()
                    state.value = UpdateState(INVALID)
                } catch (_: Exception) {
                    state.value = current.copy(message = "Couldn’t open installer")
                }
            }
        }
    }
    fun activeCall(): Boolean = BackgroundCalls.client?.let { it.call != null || it.busy } == true
}

class UpdateJob : JobService() {
    private val running = mutableMapOf<Int, Job>()
    override fun onStartJob(params: JobParameters): Boolean {
        if (!BuildConfig.UPDATE_ENABLED) return false
        val job = CoroutineScope(Dispatchers.Main).launch(start = CoroutineStart.LAZY) {
            val retry = withContext(Dispatchers.IO) { Updates.checkNow() }
            running.remove(params.jobId)
            jobFinished(params, retry)
        }
        running[params.jobId] = job
        job.start()
        return true
    }
    override fun onStopJob(params: JobParameters): Boolean {
        running.remove(params.jobId)?.cancel()
        return true
    }
}
