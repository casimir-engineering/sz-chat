package app.shenzhen.friends.plugin

import android.annotation.SuppressLint
import android.app.Activity
import android.content.Context
import android.content.ContextWrapper
import android.view.ViewGroup
import android.webkit.WebResourceRequest
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.activity.compose.BackHandler
import androidx.activity.compose.LocalOnBackPressedDispatcherOwner
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import app.shenzhen.friends.embed.SZFriends
import app.shenzhen.friends.home.Access
import app.shenzhen.friends.home.FriendsHome
import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.size
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.text.font.FontWeight
import androidx.core.graphics.drawable.toBitmap
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.io.File

/** Where the panel opens: a conversation (null: the list), or files another app shared with "Send to a friend". */
sealed interface FriendsOpen {
    data class Conversation(val id: String?) : FriendsOpen
    data object SharedFiles : FriendsOpen
}

/** Something the app offers to attach with `#` in a conversation: an open document, a recent one. */
data class FriendsAttachable(
    val key: String,
    val title: String,
    /** Under the title: "Open", "Opened 5 minutes ago". */
    val detail: String,
    /** The small file icon's word: "PDF", "Image". */
    val kindLabel: String,
    /** A pill after the title, e.g. "Current" for what is in front. */
    val badge: String? = null,
)

/** What `#` attaches: the app's list, and a private copy of the one chosen, made when it is chosen. */
interface FriendsAttachables {
    val items: Flow<List<FriendsAttachable>>
    /** The picker's one row when nothing matches what was typed after `#`. */
    val emptyText: String get() = "Nothing open or recent has that name"
    /** A copy of [key] for sending, in [FriendsHost.newOutgoingFolder]; throw with a sentence the person can read. */
    suspend fun stage(key: String): File
}

/** How the panel behaves in this app. */
data class FriendsPanelOptions(
    /** What `#` offers in a conversation; null: `#` offers nothing. */
    val attachables: FriendsAttachables? = null,
    /** The app's own Open on a received file (true when it opened it); null or false: the app that opens it on the phone. */
    val openFile: (suspend (path: String) -> Boolean)? = null,
    /** System Back steps back through the panel's pages, then calls onClose. False when the app handles Back. */
    val handleBack: Boolean = true,
    /** Returns only the approved field value. The host keeps camera data in its own UI. */
    val scanId: (suspend () -> String?)? = null,
)

/**
 * Friends: the list, conversations, Nearby and the profile, in the app's look ([theme]). Fills [modifier]'s bounds;
 * the app pads it for the system bars and the keyboard when it is full screen. [open] opens a conversation (a
 * notification's tap) or shared files; [onClose] is called when Back leaves the list. The theme's back arrow before
 * the list's title ([FriendsLayout.backArrow], on with [FriendsTheme.fromMaterial]) presses the system's Back.
 */
@Composable
fun FriendsPanel(
    modifier: Modifier = Modifier,
    theme: FriendsTheme = FriendsTheme.fromMaterial(),
    options: FriendsPanelOptions = remember { FriendsPanelOptions() },
    open: FriendsOpen? = null,
    onClose: () -> Unit = {},
) {
    val page = PanelPage.get(LocalContext.current.activity(), PanelPage.PANEL, theme)
    val back = LocalOnBackPressedDispatcherOwner.current?.onBackPressedDispatcher
    val close by rememberUpdatedState(onClose)
    SideEffect {
        page.bridge.options = options
        page.bridge.onBack = { back?.onBackPressed() ?: close() }
    }
    LaunchedEffect(page, open) {
        page.js("window.dispatchEvent(new Event('szf-mount'))")
        when (open) {
            is FriendsOpen.Conversation -> page.open(open.id)
            FriendsOpen.SharedFiles -> page.lookForShares()
            null -> {}
        }
    }
    val attachables = options.attachables
    if (attachables != null) LaunchedEffect(page, attachables) {
        attachables.items.map { list -> attachablesJson(list) }.distinctUntilChanged().collect { json ->
            page.js("window.szfHost&&window.szfHost.attachables($json,${JSONObject.quote(attachables.emptyText)})")
        }
    }
    BackHandler(enabled = options.handleBack) {
        page.web.evaluateJavascript("window.szfHost?window.szfHost.back():'close'") { result ->
            if (result?.trim('"') != "pop") onClose()
        }
    }
    Box(modifier) {
        PageView(page, theme, Modifier.fillMaxSize())
        HomeNotice(theme)
    }
}

/**
 * Over the panel while this phone's Friends account cannot be used here yet: it is being brought over from another
 * app, or an app that may hold it needs an update first (with a way to start here without it).
 */
@Composable
private fun HomeNotice(theme: FriendsTheme) {
    var notice by remember { mutableStateOf(FriendsHome.notice) }
    DisposableEffect(Unit) {
        val stop = FriendsHome.watchNotice { next -> android.os.Handler(android.os.Looper.getMainLooper()).post { notice = next } }
        onDispose { stop() }
    }
    val shown = notice ?: return
    val size = with(LocalDensity.current) { (theme.type.fontSize ?: 14.dp).toSp() }
    Column(
        Modifier.fillMaxSize().background(theme.colors.surface).padding(24.dp),
        verticalArrangement = Arrangement.Center,
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        when (shown) {
            is FriendsHome.Notice.Moving -> {
                CircularProgressIndicator(color = theme.colors.accent)
                Text(
                    "Bringing your Friends account over from ${shown.from}…",
                    style = TextStyle(color = theme.colors.ink, fontSize = size, textAlign = TextAlign.Center),
                    modifier = Modifier.padding(top = 16.dp),
                )
            }
            is FriendsHome.Notice.Outdated -> {
                val apps = shown.apps.joinToString(" and ")
                Text(
                    "Update $apps first",
                    style = TextStyle(color = theme.colors.ink, fontSize = size * 1.2f, textAlign = TextAlign.Center),
                )
                Text(
                    "If you use Friends in $apps, your account there comes here once $apps is updated.",
                    style = TextStyle(color = theme.colors.secondary, fontSize = size, textAlign = TextAlign.Center),
                    modifier = Modifier.padding(top = 8.dp),
                )
                TextButton(onClick = { SZFriends.startAnyway() }, modifier = Modifier.padding(top = 16.dp)) {
                    Text("Start a new account here", color = theme.colors.accent, fontSize = size)
                }
            }
            is FriendsHome.Notice.Asking -> {
                CircularProgressIndicator(color = theme.colors.accent)
                Text(
                    "Answer in ${shown.home} to use Friends here",
                    style = TextStyle(color = theme.colors.ink, fontSize = size, textAlign = TextAlign.Center),
                    modifier = Modifier.padding(top = 16.dp),
                )
            }
            is FriendsHome.Notice.NotAllowed -> {
                val app = ownName()
                Text(
                    "Friends is off in $app",
                    style = TextStyle(color = theme.colors.ink, fontSize = size * 1.2f, textAlign = TextAlign.Center),
                )
                Text(
                    if (shown.refused) "Your Friends account is kept in ${shown.home}, and you chose not to let $app use it."
                    else "Your Friends account is kept in ${shown.home}. $app can use it once you allow it there.",
                    style = TextStyle(color = theme.colors.secondary, fontSize = size, textAlign = TextAlign.Center),
                    modifier = Modifier.padding(top = 8.dp),
                )
                TextButton(onClick = { SZFriends.askAgain() }, modifier = Modifier.padding(top = 16.dp)) {
                    Text("Ask again", color = theme.colors.accent, fontSize = size)
                }
            }
        }
    }
}

/** The app's name as Friends says it (FriendsConfig.appName), else its launcher label. */
@Composable
private fun ownName(): String {
    val context = LocalContext.current
    return remember {
        runCatching { FriendsHost.config.appName }.getOrNull()
            ?: context.applicationInfo.loadLabel(context.packageManager).toString()
    }
}

/**
 * In the home's Settings: the apps from other developers the person answered (ADR 0031), with a way to take access
 * back or give it. Nothing when there are none.
 */
@Composable
private fun OtherApps(theme: FriendsTheme) {
    val context = LocalContext.current
    var entries by remember { mutableStateOf(emptyList<Access.Entry>()) }
    DisposableEffect(Unit) {
        val main = android.os.Handler(android.os.Looper.getMainLooper())
        // Every answer, installed or not: this app may not see other apps until they come to it, and an answer
        // stays with the app if it comes back.
        val load = { entries = Access.entries(context) }
        load()
        val stop = Access.watch { main.post(load) }
        onDispose { stop() }
    }
    if (entries.isEmpty()) return
    val size = with(LocalDensity.current) { (theme.type.fontSize ?: 14.dp).toSp() }
    Column(Modifier.padding(horizontal = 16.dp, vertical = 8.dp)) {
        Text(
            "Other apps using your Friends account",
            style = TextStyle(color = theme.colors.ink, fontSize = size * 1.1f, fontWeight = FontWeight.SemiBold),
            modifier = Modifier.padding(bottom = 4.dp),
        )
        for (entry in entries) {
            val allowed = entry.decision == Access.Decision.ALLOWED
            Row(Modifier.fillMaxWidth().padding(vertical = 6.dp), verticalAlignment = Alignment.CenterVertically) {
                val icon = remember(entry.packageName) {
                    runCatching { context.packageManager.getApplicationIcon(entry.packageName).toBitmap(96, 96).asImageBitmap() }
                        .getOrNull()
                }
                if (icon != null) Image(icon, contentDescription = null, modifier = Modifier.size(36.dp))
                Column(Modifier.weight(1f).padding(start = 12.dp)) {
                    Text(entry.label, style = TextStyle(color = theme.colors.ink, fontSize = size))
                    Text(
                        if (allowed) "Sees your friends and conversations, and can send as you" else "Not allowed",
                        style = TextStyle(color = theme.colors.secondary, fontSize = size * 0.9f),
                    )
                }
                TextButton(onClick = {
                    Access.set(context, entry.packageName, if (allowed) Access.Decision.REFUSED else Access.Decision.ALLOWED)
                }) {
                    Text(if (allowed) "Remove access" else "Allow", color = theme.colors.accent, fontSize = size)
                }
            }
        }
    }
}

/** Friends' part of the app's Settings: notifications, received files, your devices, in the app's look. */
@Composable
fun FriendsSettings(
    modifier: Modifier = Modifier,
    theme: FriendsTheme = FriendsTheme.fromMaterial(),
    onClose: (() -> Unit)? = null,
    header: @Composable () -> Unit = {},
    options: FriendsPanelOptions = remember { FriendsPanelOptions() },
) {
    val page = PanelPage.get(LocalContext.current.activity(), PanelPage.SETTINGS, theme)
    SideEffect { page.bridge.options = options }
    // Handle a confirmation or the profile form before closing the app's Settings.
    if (onClose != null) {
        val close by rememberUpdatedState(onClose)
        BackHandler {
            page.web.evaluateJavascript("window.szfHost?window.szfHost.back():'close'") { result ->
                if (result?.trim('"') != "pop" && page.web.isAttachedToWindow) close()
            }
        }
    }
    // Which app on this phone holds Friends for every app (null: this one keeps it to itself).
    var note by remember { mutableStateOf<String?>(null) }
    val context = LocalContext.current
    LaunchedEffect(Unit) {
        note = withContext(Dispatchers.IO) {
            val home = runCatching { SZFriends.homeName() }.getOrNull() ?: return@withContext null
            val own = context.applicationInfo.loadLabel(context.packageManager).toString()
            if (home == own) "Your other apps with Friends use this same account."
            else "Friends here uses the same account as $home."
        }
    }
    Box(modifier.background(theme.colors.surface)) {
        Column(Modifier.fillMaxSize()) {
            if (!page.bridge.joining.value) header()
            note?.let { text ->
                Text(
                    text,
                    style = TextStyle(color = theme.colors.secondary, fontSize = with(LocalDensity.current) { (theme.type.fontSize ?: 14.dp).toSp() }),
                    modifier = Modifier.padding(horizontal = 16.dp, vertical = 12.dp),
                )
            }
            OtherApps(theme)
            // The rest of the height: fillMaxSize would make the page as tall as the whole column, its end below
            // the screen.
            PageView(page, theme, Modifier.weight(1f).fillMaxWidth())
        }
        // An app from another developer that may not use the phone's account: the same notice as the panel's.
        if (FriendsHome.thirdParty(context)) HomeNotice(theme)
    }
}

@Composable
private fun PageView(page: PanelPage, theme: FriendsTheme, modifier: Modifier) {
    LaunchedEffect(page, theme) { page.theme(theme) }
    DisposableEffect(page) {
        page.web.onResume()
        onDispose {
            page.bridge.options = FriendsPanelOptions()
            page.bridge.onBack = null
            (page.web.parent as? ViewGroup)?.removeView(page.web)
        }
    }
    AndroidView(
        factory = { (page.web.parent as? ViewGroup)?.removeView(page.web); page.web },
        modifier = modifier.background(theme.colors.surface),
    )
}

private fun attachablesJson(items: List<FriendsAttachable>): String {
    val out = JSONArray()
    for (a in items) out.put(
        JSONObject().put("key", a.key).put("title", a.title).put("detail", a.detail).put("kind_label", a.kindLabel)
            .also { o -> a.badge?.let { o.put("badge", it) } },
    )
    return out.toString()
}

/** The activity behind a Compose context: a bottom sheet or dialog wraps it in a ContextThemeWrapper. */
internal tailrec fun Context.activity(): Activity = when (this) {
    is Activity -> this
    is ContextWrapper -> baseContext.activity()
    else -> error("No activity behind $this")
}

/**
 * The page that shows Friends' panel (assets/friends-panel, panel/ in the monorepo): one WebView per activity and mode,
 * kept for the activity's life so the panel stays where the person left it. The theme is written into the page before
 * it is first drawn, and the WebView is the theme's surface colour until then: no frame shows other colours.
 */
internal class PanelPage private constructor(activity: Activity, val mode: String, initial: FriendsTheme, val defer: Boolean) {
    @SuppressLint("SetJavaScriptEnabled")
    val web = WebView(activity)
    val bridge = PanelBridge(web, "panel-$mode-${System.identityHashCode(web)}")
    private var loaded = false
    private val queue = ArrayList<String>()
    private var theme = initial

    init {
        web.setBackgroundColor(initial.colors.surface.toArgb())
        web.settings.javaScriptEnabled = true
        web.settings.domStorageEnabled = true
        if (FriendsHome.isolated(activity)) {
            // android_asset remains accessible with general file access off.
            web.settings.allowFileAccess = false
            web.settings.allowContentAccess = false
            web.settings.blockNetworkLoads = true
            web.settings.cacheMode = android.webkit.WebSettings.LOAD_NO_CACHE
        } else {
            web.settings.allowFileAccess = true
        }
        web.addJavascriptInterface(bridge, "SZFriendsAndroid")
        web.webViewClient = object : WebViewClient() {
            override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest) = true
            override fun onPageFinished(view: WebView, url: String) {
                loaded = true
                queue.forEach { web.evaluateJavascript(it, null) }
                queue.clear()
            }
        }
        web.loadDataWithBaseURL(BASE, html(activity, initial), "text/html", "utf-8", null)
    }

    /** The page's index.html with the theme's tokens and attributes in it, so its first frame is already themed. */
    private fun html(context: Context, theme: FriendsTheme): String {
        val source = context.assets.open("friends-panel/index.html").bufferedReader().use { it.readText() }
        val tools = mapOf(
            "data-szf-profile-settings" to (if (mode == SETTINGS && FriendsHome.isolated(context)) "true" else null),
            "data-szf-scanner" to (if (FriendsHost.config.supportsIdScanner) "true" else null),
            "data-szf-qr" to (if (FriendsHost.config.qrImage != null) "true" else null),
        )
        val attributes = (theme.htmlAttributes + tools + ("data-szf-mode" to mode) + ("data-szf-defer" to if (defer) "true" else null))
            .entries.filter { it.value != null }.joinToString("") { " ${it.key}=\"${it.value}\"" }
        val style = "<style id=\"szf-theme\">" + theme.css().replace("</", "<\\/") + "</style>"
        return source
            .replaceFirst(Regex("<html([^>]*)>"), "<html$1$attributes>")
            .replaceFirst("</head>", "$style</head>")
    }

    fun js(script: String) {
        if (loaded) web.evaluateJavascript(script, null) else queue += script
    }

    /** A new theme (dark mode, dynamic colour): the page's tokens and attributes, and the WebView's own colour. */
    fun theme(next: FriendsTheme) {
        if (next == theme) return
        theme = next
        web.setBackgroundColor(next.colors.surface.toArgb())
        val attributes = JSONObject()
        next.htmlAttributes.forEach { (k, v) -> attributes.put(k, v ?: JSONObject.NULL) }
        js(
            "(function(){var d=document.documentElement,a=$attributes;" +
                "for(var k in a){if(a[k]===null)d.removeAttribute(k);else d.setAttribute(k,a[k]);}" +
                "var s=document.getElementById('szf-theme');if(!s){s=document.createElement('style');s.id='szf-theme';document.head.appendChild(s);}" +
                "s.textContent=${JSONObject.quote(next.css())};})()",
        )
    }

    fun open(conversationId: String?) =
        js("window.szfHost&&window.szfHost.open(${conversationId?.let { JSONObject.quote(it) } ?: "null"})")

    /** Files shared from another app may be waiting: the page looks again. */
    fun lookForShares() = js("document.dispatchEvent(new Event('visibilitychange'))")

    companion object {
        const val PANEL = "panel"
        const val SETTINGS = "settings"
        private const val BASE = "file:///android_asset/friends-panel/"
        private val pages = HashMap<Pair<Int, String>, PanelPage>()

        fun get(activity: Activity, mode: String, theme: FriendsTheme, defer: Boolean = false): PanelPage =
            pages.getOrPut(System.identityHashCode(activity) to mode) { PanelPage(activity, mode, theme, defer) }

        fun destroy(activity: Activity) {
            val key = System.identityHashCode(activity)
            for (k in pages.keys.filter { it.first == key }) {
                pages.remove(k)?.let { FriendsHost.forget(it.bridge.label); it.web.destroy() }
            }
        }
    }
}


/** Prepare packaged UI after first paint. The panel only activates discovery when opened by the user. */
suspend fun warmFriendsPages(activity: Activity, theme: FriendsTheme) {
    if (activity.isDestroyed || activity.isFinishing) return
    PanelPage.get(activity, PanelPage.SETTINGS, theme)
    androidx.compose.runtime.withFrameNanos { }
    if (!activity.isDestroyed && !activity.isFinishing) {
        PanelPage.get(activity, PanelPage.PANEL, theme, defer = true)
    }
}
