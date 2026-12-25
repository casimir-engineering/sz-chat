package org.telegram.friends

import android.app.Activity
import android.app.KeyguardManager
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.hardware.biometrics.BiometricManager.Authenticators
import android.hardware.biometrics.BiometricPrompt
import android.os.Build
import android.os.CancellationSignal
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.SystemClock
import android.provider.Settings
import android.view.View
import android.view.WindowManager
import android.view.inspector.WindowInspector
import androidx.activity.compose.BackHandler
import androidx.activity.compose.LocalActivity
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.content.edit
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.LifecycleRegistry
import androidx.lifecycle.compose.LifecycleResumeEffect
import androidx.lifecycle.compose.LocalLifecycleOwner
import kotlinx.coroutines.delay
import java.util.Collections
import java.util.WeakHashMap

/**
 * Locks the app some time after the person left it, and whenever it starts anew. Android itself asks for the finger,
 * the face or the screen lock, so there is no code of ours that could be forgotten.
 *
 * What was open stays open under the lock, or a photo being picked would be lost. It is not drawn, not read out, and
 * marks nothing as read.
 */
internal object AppLock {
    private lateinit var app: Context
    private val main = Handler(Looper.getMainLooper())
    private val prefs by lazy { app.getSharedPreferences("app_lock", Context.MODE_PRIVATE) }
    var on by mutableStateOf(false)
        private set
    /** How long after leaving the app, in seconds. */
    var after by mutableIntStateOf(60)
        private set
    private var closed by mutableStateOf(false)
    /** The phone's own screen lock may have been taken off since. Then there is nothing left to ask for. */
    private var secure by mutableStateOf(true)
    val locked get() = on && closed && secure
    private var left = 0L
    private var asking = false
    // Asks by itself once each time the app is opened. Saying no there must not ask again at once.
    private var offer = true
    private var refused = 0L
    private val timer = Runnable { check() }
    private var screen: java.lang.ref.WeakReference<Activity>? = null
    // The windows that were on the screen when it locked, and those that may stay.
    private val covered = mutableListOf<View>()
    private val calls: MutableSet<View> = Collections.newSetFromMap(WeakHashMap())

    fun install(context: Context) {
        app = context.applicationContext
        on = prefs.getBoolean("on", false)
        after = prefs.getInt("after", 60)
        secure = hasScreenLock(app)
        closed = on
        // A sleeping phone also holds back the timer.
        app.registerReceiver(object : BroadcastReceiver() {
            override fun onReceive(context: Context, intent: Intent) { check() }
        }, IntentFilter(Intent.ACTION_SCREEN_ON))
    }

    fun hasScreenLock(context: Context) = context.getSystemService(KeyguardManager::class.java)?.isDeviceSecure == true

    /** Whether it is locked now. Closes it if the time is up. */
    fun check(): Boolean {
        val before = locked
        // The phone's screen lock can be set or taken off while the app is in the background.
        secure = hasScreenLock(app)
        if (on && !closed && left > 0 && SystemClock.elapsedRealtime() - left >= after * 1000L) closed = true
        if (locked && !before) {
            screen?.get()?.let(::cover)
            hideCards()
        }
        return locked
    }

    private fun hideCards() {
        MessageNotifications.hideAll(app)
        NeedsYouNotices.hide(app)
    }

    /** Android may have ended the app before the time was up. Then the cards still say everything. */
    fun started() { if (locked) hideCards() }

    fun attach(activity: Activity) {
        screen = java.lang.ref.WeakReference(activity)
        protect(activity)
    }

    /** The picture of the app among the recent ones is made while it is still open, so there is none at all. */
    private fun protect(activity: Activity) {
        if (Build.VERSION.SDK_INT >= 33) activity.setRecentsScreenshotEnabled(!on)
        else if (on) activity.window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
        else activity.window.clearFlags(WindowManager.LayoutParams.FLAG_SECURE)
    }

    fun entered(activity: Activity) {
        check()
        main.removeCallbacks(timer)
        left = 0
        if (!asking && SystemClock.elapsedRealtime() - refused > 1000) offer = true
        // Nothing of the chats may show for a moment before the lock is drawn.
        if (locked) cover(activity) else uncover(activity)
    }

    fun left() {
        if (!on || closed || asking) return
        left = SystemClock.elapsedRealtime()
        if (after == 0) check() else main.postDelayed(timer, after * 1000L + 50)
    }

    fun set(value: Boolean, activity: Activity) {
        on = value
        closed = false
        prefs.edit { putBoolean("on", value) }
        protect(activity)
    }

    fun lockAfter(seconds: Int) {
        after = seconds
        prefs.edit { putInt("after", seconds) }
    }

    /** Lets Android ask. [passed] runs only after the right finger, face or screen lock. */
    fun ask(activity: Activity, title: String, passed: () -> Unit) {
        if (asking) return
        asking = true
        fun done(ok: Boolean) {
            asking = false
            if (!ok) refused = SystemClock.elapsedRealtime()
            if (ok) { left = 0; passed() }
            // Android can ask on a page of its own, and the person can leave from there.
            else if (!activity.hasWindowFocus() && (activity as? LifecycleOwner)?.lifecycle?.currentState?.isAtLeast(Lifecycle.State.STARTED) != true) left()
        }
        val prompt = BiometricPrompt.Builder(activity).setTitle(title).apply {
            if (Build.VERSION.SDK_INT >= 30) setAllowedAuthenticators(Authenticators.BIOMETRIC_WEAK or Authenticators.DEVICE_CREDENTIAL)
            else @Suppress("DEPRECATION") setDeviceCredentialAllowed(true)
        }.build()
        prompt.authenticate(CancellationSignal(), activity.mainExecutor, object : BiometricPrompt.AuthenticationCallback() {
            override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) = done(true)
            override fun onAuthenticationError(code: Int, message: CharSequence) = done(false)
        })
    }

    fun offer(): Boolean = (offer && !asking).also { offer = false }

    fun open() {
        closed = false
        left = 0
        screen?.get()?.let(::uncover)
    }

    /** Also when the phone has no screen lock any more: then nobody is asked, and what was open must come back. */
    private fun uncover(activity: Activity) {
        covered.forEach { it.visibility = View.VISIBLE }
        covered.clear()
        activity.findViewById<View>(android.R.id.content).alpha = 1f
    }

    /** The window of a call stays above the lock. */
    fun keep(window: View) { calls += window }

    // Dialogs and menus are windows of their own, above the lock.
    fun cover(activity: Activity) {
        // The lock screen asks once more before it is gone, and what is open must stay.
        if (!locked) return
        val own = activity.window.decorView
        val token = (own.layoutParams as? WindowManager.LayoutParams)?.token
        val belongs = mutableSetOf<IBinder>()
        own.windowToken?.let { belongs += it }
        for (window in WindowInspector.getGlobalWindowViews()) {
            val parent = (window.layoutParams as? WindowManager.LayoutParams)?.token ?: continue
            // It may have been covered just before it was known to be a call.
            if (window in calls && covered.remove(window)) window.visibility = View.VISIBLE
            if (window === own || window in calls || parent != token && parent !in belongs) continue
            window.windowToken?.let { belongs += it }
            if (window.visibility != View.VISIBLE) continue
            window.visibility = View.GONE
            covered += window
        }
        val content = activity.findViewById<View>(android.R.id.content)
        if (!drawn) content.alpha = 0f
    }

    private var drawn = false
    fun drawn(activity: Activity, value: Boolean) {
        drawn = value
        activity.findViewById<View>(android.R.id.content).alpha = 1f
    }
}

/** What is under a lock counts as not on the screen: it marks nothing read and plays nothing. */
private class Held(private val real: LifecycleOwner) : LifecycleOwner {
    private val registry = LifecycleRegistry(this)
    override val lifecycle get() = registry
    var held = false
        set(value) { field = value; follow() }
    val observer = LifecycleEventObserver { _, _ -> follow() }
    fun follow() {
        val state = real.lifecycle.currentState
        registry.currentState = when {
            state == Lifecycle.State.DESTROYED && registry.currentState == Lifecycle.State.INITIALIZED -> return
            // On coming back, "resumed" is passed on before the first frame, so [held] alone is too late.
            held || AppLock.locked -> minOf(state, Lifecycle.State.CREATED)
            else -> state
        }
    }
}

private val LocalRealOwner = staticCompositionLocalOf<LifecycleOwner?> { null }

@Composable
internal fun Lockable(content: @Composable () -> Unit) {
    val locked = AppLock.locked
    val activity = LocalActivity.current
    val real = LocalLifecycleOwner.current
    val owner = remember(real) { Held(real).also { it.held = locked } }
    DisposableEffect(owner) {
        real.lifecycle.addObserver(owner.observer)
        onDispose { real.lifecycle.removeObserver(owner.observer) }
    }
    SideEffect {
        owner.held = locked
        activity?.let { AppLock.drawn(it, locked) }
    }
    Box(Modifier.fillMaxSize()) {
        Box(if (locked) Modifier.fillMaxSize().onPreviewKeyEvent { true }.drawWithContent { }.clearAndSetSemantics { } else Modifier.fillMaxSize()) {
            CompositionLocalProvider(LocalLifecycleOwner provides owner, LocalRealOwner provides real, content = content)
        }
        if (locked && activity != null) LockScreen(activity)
    }
}

/** For calls, which go on while the app is locked. */
@Composable
internal fun OverLock(content: @Composable () -> Unit) =
    CompositionLocalProvider(LocalLifecycleOwner provides (LocalRealOwner.current ?: LocalLifecycleOwner.current), content = content)

/** In the window of a call. */
@Composable
internal fun StaysOverLock() {
    val window = LocalView.current.rootView
    DisposableEffect(window) { AppLock.keep(window); onDispose { } }
}

@Composable
private fun LockScreen(activity: Activity) {
    val focus = LocalFocusManager.current
    fun unlock() = AppLock.ask(activity, "Unlock SZ Chat", AppLock::open)
    BackHandler { activity.moveTaskToBack(true) }
    LaunchedEffect(Unit) {
        focus.clearFocus(force = true)
        androidx.core.view.WindowCompat.getInsetsController(activity.window, activity.window.decorView).hide(androidx.core.view.WindowInsetsCompat.Type.ime())
        // Something may still open under the lock, as the answer to what was tapped before.
        while (true) { AppLock.cover(activity); delay(100) }
    }
    // Not over a call that is being answered or going on.
    val real = LocalLifecycleOwner.current
    val calling = inCall
    if (!calling) LifecycleResumeEffect(Unit, lifecycleOwner = real) {
        if (AppLock.offer()) unlock()
        onPauseOrDispose { }
    }
    Surface(Modifier.fillMaxSize().pointerInput(Unit) { awaitPointerEventScope { while (true) awaitPointerEvent().changes.forEach { it.consume() } } }) {
        Column(Modifier.fillMaxSize().safeDrawingPadding().padding(32.dp), Arrangement.spacedBy(18.dp, Alignment.CenterVertically), Alignment.CenterHorizontally) {
            Icon(painterResource(R.drawable.msg_permissions), null, Modifier.size(56.dp), tint = MaterialTheme.colorScheme.primary)
            Text("SZ Chat is locked", fontSize = 22.sp, fontWeight = FontWeight.SemiBold)
            Button(::unlock) { Text("Unlock") }
        }
    }
}

private val delays = listOf(0 to "At once", 60 to "After 1 minute", 300 to "After 5 minutes", 3600 to "After 1 hour")

@Composable
internal fun AppLockSettings(account: String, back: () -> Unit) = Column(Modifier.fillMaxSize()) {
    Header("App lock", back = back)
    Column(Modifier.verticalScroll(rememberScrollState())) { LockChoices(account) }
}

@Composable
private fun LockChoices(account: String) {
    val activity = LocalActivity.current ?: return
    val context = LocalContext.current
    var secure by remember { mutableStateOf(AppLock.hasScreenLock(context)) }
    LifecycleResumeEffect(Unit) { secure = AppLock.hasScreenLock(context); onPauseOrDispose { } }
    val quiet = MaterialTheme.colorScheme.onSurfaceVariant
    if (!secure) {
        Column(Modifier.fillMaxWidth().padding(horizontal = 18.dp, vertical = 10.dp)) {
            Text("Lock SZ Chat", fontSize = 17.sp)
            Text("Your phone needs a screen lock first, such as a PIN, a pattern or a fingerprint.", fontSize = 14.sp, color = quiet)
            TextButton({
                val intent = Intent(Settings.ACTION_SECURITY_SETTINGS)
                if (intent.resolveActivity(context.packageManager) != null) context.startActivity(intent)
            }, contentPadding = PaddingValues(0.dp)) { Text("Set one up") }
        }
        return
    }
    Preference("Lock SZ Chat", AppLock.on, "Opens only with your fingerprint, your face or your phone’s screen lock.") { value ->
        AppLock.ask(activity, if (value) "Lock SZ Chat" else "Turn off the lock") { AppLock.set(value, activity) }
    }
    if (!AppLock.on) return
    Text("When you leave SZ Chat, lock it", Modifier.padding(start = 18.dp, end = 18.dp, top = 14.dp, bottom = 4.dp),
        color = MaterialTheme.colorScheme.primary, fontWeight = FontWeight.Medium, fontSize = 14.sp)
    for ((seconds, label) in delays) Row(Modifier.fillMaxWidth().selectable(AppLock.after == seconds, role = Role.RadioButton) { AppLock.lockAfter(seconds) }
        .heightIn(min = 48.dp).padding(horizontal = 18.dp), Arrangement.spacedBy(14.dp), Alignment.CenterVertically) {
        RadioButton(AppLock.after == seconds, null)
        Text(label, fontSize = 17.sp)
    }
    val linked = LocalCarriers.current.orEmpty().isNotEmpty()
    val assistant = PhoneAssistant.access(context, account).use
    val access = when {
        linked && assistant -> "Linked apps and your phone’s assistant can still do what you allowed them."
        linked -> "Linked apps can still do what you allowed them."
        assistant -> "Your phone’s assistant can still do what you allowed it."
        else -> null
    }
    Column(Modifier.padding(horizontal = 18.dp, vertical = 12.dp), Arrangement.spacedBy(8.dp)) {
        for (line in listOfNotNull("While it’s locked, notifications don’t say who wrote or what. When someone calls, you see who it is and can answer.", access,
            if (Build.VERSION.SDK_INT < 33) "While this is on, you can’t take screenshots of SZ Chat." else null)) Text(line, fontSize = 14.sp, color = quiet)
    }
}
