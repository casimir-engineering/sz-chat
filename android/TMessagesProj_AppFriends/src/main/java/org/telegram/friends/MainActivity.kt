package org.telegram.friends

import android.app.Application
import android.os.Build
import androidx.activity.result.contract.ActivityResultContracts
import app.shenzhen.friends.notify.Notifications
import android.os.Bundle
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.repeatOnLifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import android.widget.ImageButton
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.core.tween
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import app.shenzhen.friends.home.FriendsHome
import app.shenzhen.friends.plugin.*
import org.json.JSONObject
import org.telegram.ui.Components.CubicBezierInterpolator
import org.telegram.ui.Components.ScaleStateListAnimator

class Messenger : Application() {
    override fun onCreate() {
        super.onCreate()
        Updates.start(this)
        if (BuildConfig.UPDATE_TEST) return
        check(FriendsHome.isolated(this)) { "A local Friends identity is required" }
        MessageNotifications.install(this)
        FriendsHost.install(this, FriendsConfig("SZ Chat", "szmessenger", privateFormats,
            qrImage = ::friendsIdQr, supportsIdScanner = true, releaseHints = BuildConfig.UPDATE_ENABLED))
        MeshRelay.install(this)
    }
}

class MainActivity : ComponentActivity() {
    private val notifications = registerForActivityResult(ActivityResultContracts.RequestPermission()) {
        Notifications.answered(this, alone = true, noDialog = false)
        if (lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED)) updateCallService()
    }

    override fun onResume() {
        super.onResume()
        Updates.foreground()
        if (BuildConfig.UPDATE_TEST) return
        MessageNotifications.launcherVisible = true
        BackgroundCalls.setForeground(this, true)
        updateCallService()
        if (Build.VERSION.SDK_INT >= 33 && backgroundCallsEnabled(this) && Notifications.wantedOnceAlone(this)) {
            Notifications.markAsked(this)
            notifications.launch(android.Manifest.permission.POST_NOTIFICATIONS)
        }
    }

    internal fun updateCallService() {
        BackgroundCalls.reconcile(this)
    }

    override fun onPause() {
        MessageNotifications.launcherVisible = false
        if (!BuildConfig.UPDATE_TEST) BackgroundCalls.setForeground(this, false)
        super.onPause()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        window.addFlags(android.view.WindowManager.LayoutParams.FLAG_SECURE)
        window.decorView.importantForAutofill = android.view.View.IMPORTANT_FOR_AUTOFILL_NO_EXCLUDE_DESCENDANTS
        if (android.os.Build.VERSION.SDK_INT >= 30) {
            window.decorView.importantForContentCapture = android.view.View.IMPORTANT_FOR_CONTENT_CAPTURE_NO_EXCLUDE_DESCENDANTS
        }
        if (BuildConfig.UPDATE_TEST) {
            setContent { TelegramTheme { Surface(Modifier.fillMaxSize()) { Box(Modifier.safeDrawingPadding()) { UpdateScreen() } } } }
            return
        }
        BackgroundCalls.attach(this)
        if (savedInstanceState == null) MessageNotifications.open(intent)
        addOnNewIntentListener { MessageNotifications.open(it) }
        enableEdgeToEdge()
        setContent {
            TelegramTheme {
                LaunchedEffect(Unit) { FriendsHost.start() }
                MessengerScreens()
            }
        }
    }
}

private sealed interface Page {
    data object Chats : Page
    data object Settings : Page
    data class Folders(val account: String, val from: Page, val initial: Set<String>? = null) : Page
    data class Assistant(val from: Page) : Page
    data object Profile : Page
    data class Devices(val from: Page) : Page
    data object Notifications : Page
    data object Storage : Page
    data object Mesh : Page
    data object AddFriends : Page
    data object Updates : Page
    data object Appearance : Page
    data object Cities : Page
    data class NewGroup(val account: String) : Page
    data class Group(val account: String, val id: String, val highlight: String? = null) : Page
    data class Chat(val id: String, val highlight: String? = null) : Page
    data class PluginFolder(val appId: String) : Page
    data class PluginThread(val appId: String, val threadId: String) : Page
    data class Details(val chat: Chat, val account: String, val request: JSONObject?) : Page
    data class SharedFiles(val arrival: FriendsHost.OpenRequest) : Page
}

@Composable
private fun MessengerScreens() {
    var page by remember { mutableStateOf<Page>(Page.Chats) }
    // A home can revoke access while this activity is in the foreground. Hide its last
    // snapshot and show the account notice immediately.
    var notice by remember { mutableStateOf(FriendsHome.notice) }
    DisposableEffect(Unit) {
        val stop = FriendsHome.watchNotice { notice = it }
        onDispose { stop() }
    }
    if (notice != null) {
        Surface(Modifier.fillMaxSize()) { notice?.let { AccountNotice(it) } }
        return
    }
    var preview by remember { mutableStateOf<String?>(null) }
    preview?.let { path -> PrivatePreview(path) { preview = null } }
    val context = LocalContext.current.applicationContext
    val list by FriendsHost.list.collectAsState()
    val account = list?.optJSONObject("footer")?.string("friends_id").orEmpty()
    val library = remember(account) { ChatLibrary(ChatVault(context, account)) }
    val holder = rememberSaveableStateHolder()
    LaunchedEffect(library, list != null) { if (list != null && !library.loaded) library.load() }
    DisposableEffect(library) { onDispose { library.flush() } }
    LifecycleEventEffect(Lifecycle.Event.ON_STOP) { library.flush() }
    val pending by FriendsHost.pendingOpen.collectAsState()
    val ready by FriendsHost.ready.collectAsState()
    WarmConversations(ready)
    val groupList = groups(ready, account)
    val folders = remember(account) { FolderStore(account) }
    val plugins = remember(account) { PluginStore() }
    val assistant = remember(account) { AssistantSession(account) }
    DisposableEffect(assistant) { onDispose { assistant.reset() } }
    val supportsPlugins = ready && account.isNotBlank() && "chat.plugins" in FriendsHost.helperCapabilities()
    LaunchedEffect(plugins, supportsPlugins, list) {
        if (supportsPlugins) {
            if (plugins.loaded) kotlinx.coroutines.delay(250)
            plugins.load(list?.entries("rows").orEmpty())
        }
    }
    val linkedPluginPeers = remember(plugins.apps) { plugins.apps.filter { it.linked }.mapTo(hashSetOf()) { it.peerId } }
    val visibleList = remember(list, linkedPluginPeers) {
        if (list == null || linkedPluginPeers.isEmpty()) list else JSONObject(list.toString()).apply {
            put("rows", org.json.JSONArray(list?.entries("rows").orEmpty().filterNot {
                it.string("conversation_id") in linkedPluginPeers
            }))
        }
    }
    val directory = remember(visibleList, groupList?.data) { chatDirectory(visibleList, groupList?.data) }
    val supportsFolders = ready && account.isNotBlank() && "chat.folders" in FriendsHost.helperCapabilities()
    LaunchedEffect(folders, supportsFolders) { if (supportsFolders) folders.load() }
    LaunchedEffect(assistant, supportsFolders) { if (supportsFolders) assistant.load() }
    fun launchAssistant(from: Page, selection: Set<String>) {
        assistant.clearContext()
        assistant.initial = selection
        page = Page.Assistant(from)
    }
    fun navigate(control: Control) {
        val destination = when (control.tool) {
            Tool.SETTINGS -> Page.Settings
            Tool.PROFILE -> Page.Profile
            Tool.NOTIFICATIONS, Tool.CALLS -> Page.Notifications
            Tool.STORAGE -> Page.Storage
            Tool.DEVICES -> Page.Devices(Page.Settings)
            Tool.UPDATES -> Page.Updates
            Tool.APPEARANCE -> Page.Appearance
            Tool.CITIES -> Page.Cities
            Tool.RELAY -> Page.Mesh
            Tool.ADD_FRIENDS -> Page.AddFriends
            Tool.NEW_GROUP -> Page.NewGroup(account)
            Tool.FOLDERS -> Page.Folders(account, Page.Chats)
            Tool.CHAT, Tool.CALL -> {
                val ref = control.chats.single()
                if (ref !in directory) return
                if (ref.startsWith("group:")) Page.Group(account, ref.removePrefix("group:")) else Page.Chat(ref)
            }
            Tool.CHATS, Tool.ARCHIVED, Tool.SEARCH, Tool.NEARBY -> {
                folders.archive = control.tool == Tool.ARCHIVED
                folders.tab = null
                folders.nearby = control.tool == Tool.NEARBY
                folders.search = control.value.takeIf { control.tool == Tool.SEARCH }
                Page.Chats
            }
            else -> return
        }
        page = destination
    }
    LaunchedEffect(page, account) {
        val current = page
        if ((current is Page.Group && current.account != account) ||
            (current is Page.NewGroup && current.account != account) ||
            (current is Page.Folders && current.account != account) ||
            (current is Page.Details && current.account != account)) page = Page.Chats
    }
    val target by MessageNotifications.target.collectAsState()
    LaunchedEffect(target, ready, list, groupList?.data, plugins.loaded) {
        val route = target ?: return@LaunchedEffect
        if (!ready || account.isBlank() || (supportsPlugins && !plugins.loaded)) return@LaunchedEffect
        val direct = visibleList?.entries("rows")?.firstOrNull {
            route == noticeTag(account, it.string("conversation_id"))
        }
        val plugin = plugins.apps.firstOrNull { it.linked && noticeTag(account, it.peerId) == route }
        val group = groupList?.data?.entries("groups")?.firstOrNull {
            route == noticeTag(account, "group:" + it.string("group_id"))
        }
        page = when {
            route == "inbox" -> Page.Chats
            route == noticeTag(account, "join") -> Page.Devices(Page.Chats)
            plugin != null -> Page.PluginFolder(plugin.id)
            direct != null -> Page.Chat(direct.string("conversation_id"))
            group != null -> Page.Group(account, group.string("group_id"))
            groupList != null && groupList.data == null && !groupList.failure -> return@LaunchedEffect
            else -> Page.Chats
        }
        preview = null
        MessageNotifications.target.compareAndSet(route, null)
    }
    val currentThread = when (val selected = page) {
        is Page.Chat -> selected.id
        // GroupContent manages focus while the newest message is visible.
        else -> null
    }
    val lifecycleOwner = androidx.lifecycle.compose.LocalLifecycleOwner.current
    LaunchedEffect(currentThread, ready, account, lifecycleOwner) {
        if (ready && account.isNotEmpty() && currentThread != null) {
            lifecycleOwner.lifecycle.repeatOnLifecycle(Lifecycle.State.RESUMED) {
                MessageNotifications.focus(context, currentThread)
            }
        }
    }
    CallOverlay(ready, account)
    LaunchedEffect(page, library.loaded) {
        val selected = (page as? Page.Chat)?.id ?: (page as? Page.Group)?.let { groupKey(it.id) }
        if (selected != null && selected in library.state.reminders) library.update(library.state.remind(selected))
    }
    LaunchedEffect(pending) {
        pending?.let {
            page = when {
                it.shared -> Page.SharedFiles(it)
                it.conversationId != null -> Page.Chat(requireNotNull(it.conversationId))
                else -> Page.Chats
            }
            FriendsHost.pendingOpen.compareAndSet(it, null)
        }
    }
    // The animated outgoing page still owns its focused EditText during
    // the slide. Dismiss it on navigation, never on a message submission.
    val activity = androidx.activity.compose.LocalActivity.current
    val focus = androidx.compose.ui.platform.LocalFocusManager.current
    val dismissInput = {
        focus.clearFocus(force = true)
        activity?.window?.let { window ->
            androidx.core.view.WindowCompat.getInsetsController(window, window.decorView)
                .hide(androidx.core.view.WindowInsetsCompat.Type.ime())
        }
    }
    val home = {
        dismissInput()
        page = Page.Chats
    }
    val back = {
        when (val current = page) {
            is Page.Details -> page = current.chat
            is Page.Devices -> page = current.from
            is Page.Assistant -> { dismissInput(); page = current.from }
            is Page.Folders -> { dismissInput(); page = current.from }
            Page.Appearance, Page.Updates, Page.Profile, Page.Notifications, Page.Storage, Page.Mesh -> page = Page.Settings
            Page.Cities -> page = Page.Appearance
            else -> home()
        }
    }
    BackHandler(page != Page.Chats) { back() }
    // Subscribe on entry to Settings so its child pages can draw immediately.
    // Discard private account data when leaving this branch or switching users.
    val accountPages = page == Page.Settings || page == Page.Profile || page is Page.Devices ||
        page == Page.Notifications || page == Page.Storage || page == Page.Mesh
    val profileData = if (accountPages) nativeView("profile") else null
    val settingsData = if (accountPages) nativeView("settings") else null
    Surface(Modifier.fillMaxSize()) {
        Box(Modifier.safeDrawingPadding().imePadding()) {
            AnimatedContent(page, transitionSpec = {
                val back = targetState == Page.Chats || initialState == Page.Cities ||
                    (initialState is Page.Details && targetState is Page.Chat) ||
                    (targetState == (initialState as? Page.Devices)?.from) ||
                    (targetState == (initialState as? Page.Folders)?.from) ||
                    (targetState == (initialState as? Page.Assistant)?.from) ||
                    (initialState != Page.Chats && targetState == Page.Settings)
                val direction = if (back) -1 else 1
                val easing = androidx.compose.animation.core.Easing { CubicBezierInterpolator.EASE_OUT.getInterpolation(it) }
                ((slideInHorizontally(tween(185, easing = easing)) { direction * it / 7 } + fadeIn(tween(125))) togetherWith
                    (slideOutHorizontally(tween(170, easing = easing)) { -direction * it / 12 } +
                        fadeOut(tween(115)))).using(null)
            }, label = "Navigation") { current ->
                when (current) {
                    Page.Chats -> holder.SaveableStateProvider("inbox") {
                        Inbox(visibleList, ready, library, { page = Page.Settings }, { page = Page.AddFriends }, { page = Page.Devices(current) },
                            folders, { page = Page.Folders(account, current, it) }, { launchAssistant(current, it) },
                            groupList, plugins, { page = Page.PluginFolder(it) }, { page = Page.NewGroup(account) },
                            { id, target -> page = Page.Group(account, id, target) }) {
                            id, highlight -> page = Page.Chat(id, highlight)
                        }
                    }
                    is Page.Folders -> if (current.account == account) key(account) { ChatFolders(folders, directory, current.initial, home, back, plugins) }
                    is Page.PluginFolder -> plugins.apps.firstOrNull { it.id == current.appId && it.linked }?.let { app ->
                        key(account, app.id) { PluginFolderScreen(app, plugins, back) { id -> page = Page.PluginThread(app.id, id) } }
                    } ?: run { page = Page.Chats }
                    is Page.PluginThread -> plugins.apps.firstOrNull { it.id == current.appId && it.linked }?.let { app ->
                        key(account, app.id, current.threadId) { PluginConversationScreen(app, current.threadId, plugins, back) }
                    } ?: run { page = Page.Chats }
                    is Page.Assistant -> key(account) {
                        AssistantChat(assistant, folders, library, remember(directory) { accessibleChats(directory) }, groupList != null, back) {
                            dismissInput()
                            navigate(it)
                        }
                    }
                    Page.AddFriends -> key(account) { AddFriends(account, ready, home) }
                    Page.Settings -> holder.SaveableStateProvider("settings") {
                        ChatSettings(home, { page = Page.Profile }, { page = Page.Appearance },
                            { page = Page.Updates }, { page = Page.Devices(current) }, { page = Page.Notifications },
                            { page = Page.Storage }, { page = Page.Mesh },
                            { page = Page.Folders(account, current) }, { launchAssistant(current, emptySet()) })
                    }
                    Page.Profile -> key(account) { NativeProfile(profileData, back) { page = Page.Devices(current) } }
                    is Page.Devices -> NativeDevices(profileData, settingsData, back)
                    Page.Notifications -> key(account) { AlertSettings(settingsData, back) }
                    Page.Mesh -> key(account) { MeshSettings(settingsData, back) }
                    Page.Storage -> key(account) { StorageSettings(settingsData, back) }
                    Page.Updates -> UpdateScreen(back)
                    Page.Appearance -> AppearanceScreen(back) { page = Page.Cities }
                    Page.Cities -> CityScreen(back)
                    is Page.SharedFiles -> key(account, current.arrival) {
                        SharedFilesScreen(list, home) { page = Page.Chat(it) }
                    }
                    is Page.Details -> if (current.account == account) {
                        key(account, current.chat.id) {
                            val row = list?.entries("rows")?.firstOrNull { it.string("conversation_id") == current.chat.id }
                            ConversationDetails(current.chat.id, row, current.request, ready,
                                { page = current.chat }, home, { preview = it })
                        }
                    }
                    is Page.NewGroup -> if (current.account == account) {
                        NewGroup(groupList, home, { page = Page.AddFriends }) { page = Page.Group(account, it) }
                    }
                    is Page.Group -> if (current.account == account) {
                        DraftScreen(groupKey(current.id), library) { draft ->
                            GroupConversation(current.id, current.highlight, groupList, draft, library.loaded, home)
                        }
                    }
                    is Page.Chat -> holder.SaveableStateProvider("chat:$account:${current.id}:${current.highlight.orEmpty()}") {
                        DraftScreen(current.id, library) { draft ->
                            Conversation(current.id, current.highlight, draft, ready && library.loaded, { preview = it }, home) { request ->
                                dismissInput()
                                page = Page.Details(current, account, request)
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun DraftScreen(id: String, library: ChatLibrary, display: @Composable (MutableState<Draft>) -> Unit) {
    key(id, library, library.loaded) {
        val draft = remember { mutableStateOf(library.state.drafts[id] ?: Draft()) }
        if (library.loaded) {
            fun persist() {
                val next = library.state.edit(id, draft.value)
                library.update(next, typing = !draft.value.empty)
            }
            LaunchedEffect(draft) { snapshotFlow { draft.value }.collect { persist() } }
            LifecycleEventEffect(Lifecycle.Event.ON_PAUSE) { persist(); library.flush() }
            DisposableEffect(draft) { onDispose { persist(); library.flush() } }
        }
        display(draft)
    }
}

@Composable
fun Header(title: String, subtitle: String = "", back: (() -> Unit)? = null, route: Connection? = null,
           onTitleClick: (() -> Unit)? = null, actions: @Composable RowScope.() -> Unit = {}) {
    Row(Modifier.fillMaxWidth().height(60.dp).padding(horizontal = 6.dp),
        verticalAlignment = Alignment.CenterVertically) {
        if (back != null) TelegramButton(R.drawable.msg_arrow_back, "Back", onClick = back)
        val click = if (onTitleClick == null) Modifier else Modifier.fillMaxHeight()
            .clickable(onClickLabel = "Conversation details and actions", onClick = onTitleClick)
        Column(Modifier.weight(1f).then(click).padding(start = if (back == null) 12.dp else 4.dp),
            verticalArrangement = Arrangement.Center) {
            Text(title, fontSize = 20.sp, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
            if (subtitle.isNotBlank() || route != null) Row(
                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(5.dp)
            ) {
                val status = route?.label?.ifBlank { subtitle } ?: subtitle
                val spokenByIndicator = route?.description?.contains(status) == true
                Text(status, modifier = Modifier.weight(1f, fill = false).then(
                    if (spokenByIndicator) Modifier.clearAndSetSemantics {} else Modifier),
                    color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 13.sp,
                    maxLines = 1, overflow = TextOverflow.Ellipsis)
                if (route != null) RouteIndicator(route)
            }
        }
        actions()
    }
    HorizontalDivider(thickness = 0.5.dp, color = MaterialTheme.colorScheme.outlineVariant)
}

@Composable
fun TelegramButton(icon: Int, description: String, tint: Color = MaterialTheme.colorScheme.primary,
                   enabled: Boolean = true, sendOnRelease: Boolean = false, onClick: () -> Unit) {
    AndroidView(factory = { context ->
        val button = if (sendOnRelease) ComposerSendButton(context) else ImageButton(context)
        button.apply {
            background = null
            ScaleStateListAnimator.apply(this)
        }
    }, update = {
        it.contentDescription = description
        it.setImageResource(icon)
        it.setColorFilter(tint.toArgb())
        it.setOnClickListener { onClick() }
        it.isEnabled = enabled
        it.alpha = if (enabled) 1f else 0.35f
    }, modifier = Modifier.size(48.dp))
}

@Composable
internal fun TelegramTheme(content: @Composable () -> Unit) {
    val appearance = rememberAppearance()
    val dark = appearance.dark
    val activity = androidx.activity.compose.LocalActivity.current
    LaunchedEffect(dark, activity) {
        activity?.window?.let { window ->
            val insets = androidx.core.view.WindowCompat.getInsetsController(window, window.decorView)
            insets.isAppearanceLightStatusBars = !dark
            insets.isAppearanceLightNavigationBars = !dark
        }
    }
    val context = LocalContext.current
    val palette = remember(dark) {
        val asset = if (dark) "night.attheme" else "day.attheme"
        val values = context.assets.open(asset).bufferedReader().useLines { lines ->
            lines.mapNotNull { line -> line.substringAfter('=').toIntOrNull()?.let { line.substringBefore('=') to Color(it) } }.toMap()
        }
        val base = if (dark) darkColorScheme() else lightColorScheme()
        val surface = values.getValue("actionBarDefault")
        val inset = values["windowBackgroundGray"] ?: Color(0xFFF1F3F5)
        val accent = values.getValue("chat_messagePanelSend")
        base.copy(
            surfaceContainer = surface,
            surfaceContainerLow = surface,
            surfaceContainerHigh = surface,
            surfaceContainerHighest = inset,
            surfaceTint = Color.Transparent,
            secondary = accent,
            secondaryContainer = accent.copy(alpha = 0.13f),
            onSecondaryContainer = accent,
            primary = values.getValue("chat_messagePanelSend"),
            onPrimary = Color.White,
            primaryContainer = values.getValue("chat_outBubble"),
            onPrimaryContainer = values.getValue("chat_messageTextOut"),
            surface = values.getValue("actionBarDefault"),
            surfaceVariant = values.getValue("chat_inBubble"),
            onSurface = values["chats_name"] ?: Color(0xFF18252F),
            onSurfaceVariant = values["chats_message"] ?: Color(0xFF75808B),
            background = values.getValue("chat_wallpaper"),
            outlineVariant = if (dark) Color(0xFF34383E) else Color(0xFFE2E6EA),
        )
    }
    CompositionLocalProvider(LocalAppearance provides appearance) {
        MaterialTheme(colorScheme = animatedPalette(palette), content = content)
    }
}
