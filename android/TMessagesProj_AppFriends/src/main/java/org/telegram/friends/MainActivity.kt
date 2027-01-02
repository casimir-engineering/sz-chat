package org.telegram.friends

import android.app.Application
import android.os.Build
import androidx.activity.result.contract.ActivityResultContracts
import app.shenzhen.friends.notify.Notifications
import android.os.Bundle
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import androidx.lifecycle.repeatOnLifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import android.widget.ImageButton
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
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
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.shenzhen.friends.home.FriendsHome
import app.shenzhen.friends.plugin.*
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import kotlinx.coroutines.flow.conflate
import org.json.JSONObject
import org.telegram.ui.Components.CubicBezierInterpolator
import org.telegram.ui.Components.ScaleStateListAnimator

class Messenger : Application() {
    override fun onCreate() {
        super.onCreate()
        Updates.start(this)
        if (BuildConfig.UPDATE_TEST) return
        check(FriendsHome.isolated(this)) { "A local Friends identity is required" }
        AppLock.install(this)
        MessageNotifications.install(this)
        PhoneAssistant.install(this)
        MuteTimes.install(this)
        Translation.install(this)
        ChatOrder.install(this)
        NeedsYouNotices.install(this)
        OlderMessagesHere.install(this)
        AppLock.started()
        FriendsHost.install(this, FriendsConfig("SZ Chat", "szmessenger", listOf("*"),
            qrImage = ::friendsIdQr, supportsIdScanner = true, releaseHints = BuildConfig.UPDATE_ENABLED))
        Feedback.cleanUp(this)
        MeshRelay.install(this)
        GroupPictures.install()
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
        if (Build.VERSION.SDK_INT >= 33 && Notifications.wantedOnceAlone(this)) {
            Notifications.markAsked(this)
            notifications.launch(android.Manifest.permission.POST_NOTIFICATIONS)
        }
    }

    internal fun updateCallService() {
        BackgroundCalls.reconcile(this)
    }

    override fun onStart() {
        super.onStart()
        if (!BuildConfig.UPDATE_TEST) AppLock.entered(this)
    }

    override fun onStop() {
        if (!BuildConfig.UPDATE_TEST) AppLock.left()
        super.onStop()
    }

    override fun onPause() {
        MessageNotifications.launcherVisible = false
        if (!BuildConfig.UPDATE_TEST) BackgroundCalls.setForeground(this, false)
        super.onPause()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        window.decorView.importantForAutofill = android.view.View.IMPORTANT_FOR_AUTOFILL_NO_EXCLUDE_DESCENDANTS
        if (android.os.Build.VERSION.SDK_INT >= 30) {
            window.decorView.importantForContentCapture = android.view.View.IMPORTANT_FOR_CONTENT_CAPTURE_NO_EXCLUDE_DESCENDANTS
        }
        if (BuildConfig.UPDATE_TEST) {
            setContent { TelegramTheme { Surface(Modifier.fillMaxSize()) { Box(Modifier.safeDrawingPadding()) { UpdateScreen() } } } }
            return
        }
        AppLock.attach(this)
        BackgroundCalls.attach(this)
        if (savedInstanceState == null) {
            MessageNotifications.open(intent)
            ScanLinks.open(intent)
            SharedIn.open(this, intent)
        }
        addOnNewIntentListener { MessageNotifications.open(it); ScanLinks.open(it); SharedIn.open(this, it) }
        val chatRecreation = ViewModelProvider(this, viewModelFactory {
            initializer { ChatRecreation() }
        })[ChatRecreation::class.java]
        val savedChat = chatRecreation.chat.takeIf { savedInstanceState != null }
        chatRecreation.chat = null
        enableEdgeToEdge()
        setContent {
            TelegramTheme {
                LaunchedEffect(Unit) { FriendsHost.start() }
                PatternAhead()
                Lockable { MessengerScreens(savedChat, chatRecreation) }
            }
        }
    }
}

private fun groupPlace(group: Page.Group) = "group:${group.account}:${group.id}:${group.highlight.orEmpty()}"

/** What is on screen: a page, and over Chats the folder that is open or the archive. */
private data class Shown(val page: Page, val over: String?) {
    val isChat get() = page is Page.Chat || page is Page.Group

    /** The entry of the bottom bar that this page belongs to. */
    val tab get() = when (page) {
        Page.Chats -> MainTab.CHATS.takeIf { over == null }
        Page.Contacts -> MainTab.CONTACTS
        Page.Settings -> MainTab.SETTINGS
        Page.Bitchat -> MainTab.CHATS
        Page.Profile -> MainTab.PROFILE
        else -> null
    }
}

private class PendingAppConnection(val source: String)

private class SharedReturn(val profile: FriendsHost.ListProfile, val position: SharedPosition)

private sealed interface Page {
    data object Chats : Page
    data object Settings : Page
    data object Marketplace : Page
    data class Plugin(val entry: BundledPlugin, val from: Page = Marketplace) : Page
    data object Bitchat : Page
    data class Folders(val account: String, val from: Page, val initial: Set<String>? = null, val only: String? = null) : Page
    data class LinkedApps(val from: Page) : Page
    data class BringOlder(val account: String, val app: String, val chat: String?, val from: Page) : Page
    data class Assistant(val from: Page) : Page
    data class Translation(val from: Page) : Page
    data object Profile : Page
    data class Devices(val from: Page, val link: Boolean = false) : Page
    data object Notifications : Page
    data object Storage : Page
    data object Privacy : Page
    data class FriendsSee(val from: Page) : Page
    data object Lock : Page
    data object Calls : Page
    data object Mesh : Page
    data object Licenses : Page
    data class LicenseOf(val license: License) : Page
    data object PhoneAssistant : Page
    data object AddFriends : Page
    data object Contacts : Page
    data object Updates : Page
    data object Appearance : Page
    data object Cities : Page
    data object ChatBackground : Page
    data class NewGroup(val account: String) : Page
    data class Group(val account: String, val id: String, val highlight: String? = null, val returnToMedia: Shared? = null) : Page
    data class Chat(val id: String, val highlight: String? = null, val returnToMedia: Shared? = null) : Page
    data class Details(val chat: Chat, val account: String, val request: JSONObject?, val from: Page = chat) : Page
    data class GroupInfo(val account: String, val id: String, val from: Page) : Page
    data class Person(val account: String, val from: Page, val person: PersonRef, val begin: Boolean = false) : Page
    data class AddContact(val account: String, val app: String) : Page
    data class Request(val account: String, val id: String, val from: Page) : Page
    data class Shared(val account: String, val chat: String, val title: String, val kind: SharedKind, val from: Page,
                      val restored: SharedReturn? = null) : Page
    data class Compare(val account: String, val chat: String, val title: String, val from: Page) : Page
    data class ShareTo(val given: SharedIn) : Page

    val mediaOrigin: Shared? get() = when (this) {
        is Chat -> returnToMedia
        is Group -> returnToMedia
        else -> null
    }

    /** For a feedback: which screen it is, never whose. */
    val label get() = when (this) {
        Chats -> "Chats"
        Settings -> "Settings"
        Marketplace -> "Plugins"
        is Plugin -> entry.title
        Bitchat -> "bitchat"
        is Folders -> "Chat folders"
        is LinkedApps -> "Linked apps"
        is BringOlder -> "Bring older messages"
        is Assistant -> "Assistant"
        is Translation -> "Translation"
        Profile -> "Profile"
        is Devices -> "Devices"
        Notifications -> "Notifications and sounds"
        Storage -> "Data and storage"
        Privacy -> "Privacy"
        is FriendsSee -> "What friends can see"
        Lock -> "App lock"
        Calls -> "Calls"
        Mesh -> "Help people nearby"
        Licenses, is LicenseOf -> "Open-source licenses"
        PhoneAssistant -> "Phone assistant"
        AddFriends -> "Add friends"
        Contacts -> "Contacts"
        Updates -> "App updates"
        Appearance -> "Appearance"
        Cities -> "City"
        ChatBackground -> "Chat background"
        is NewGroup -> "New group"
        is Group -> "Group chat"
        is Chat -> if (isChannelRef(id)) "Feedback channel" else "Chat"
        is Details -> if (isChannelRef(chat.id)) "Channel info" else "Contact info"
        is Person -> "Contact info"
        is AddContact -> "Add a contact"
        is Request -> "Friend request"
        is Shared -> "Shared media"
        is Compare -> "Compare"
        is ShareTo -> "Send to"
        is GroupInfo -> "Group info"
    }
}

private data class RecreatedChat(val profile: FriendsHost.ListProfile, val page: Page) {
    fun currentPage(): Page = if (FriendsHost.ready.value && FriendsHost.isCurrentList(profile, FriendsHost.list.value) &&
        FriendsHome.notice == null && !AppLock.locked && MessageNotifications.target.value == null &&
        FriendsHost.pendingOpen.value == null && ScanLinks.opened.value == null && SharedIn.arrived.value == null) page
    else Page.Chats
}

/** Non-configuration memory only. The chat draft remains in the account vault. */
private class ChatRecreation : ViewModel() {
    var chat: RecreatedChat? = null
}

/** Cancel unfinished nearby joins before the room starts its outgoing animation. */
private class MessengerPage(initial: Page, initialProfile: FriendsHost.ListProfile?,
                            private val currentProfile: () -> FriendsHost.ListProfile?,
                            private val cancelPendingBitchat: () -> Unit) : MutableState<Page> {
    private val backing = mutableStateOf(initial)
    var enteredProfile = initialProfile
        private set

    override var value: Page
        get() = backing.value
        set(page) {
            if (backing.value == page) return
            if (backing.value == Page.Bitchat && page != Page.Bitchat) cancelPendingBitchat()
            enteredProfile = currentProfile()
            backing.value = page
        }

    override fun component1(): Page = value
    override fun component2(): (Page) -> Unit = { value = it }
}

@Composable
private fun MessengerScreens(savedChat: RecreatedChat?, chatRecreation: ChatRecreation) {
    val list by FriendsHost.list.collectAsState()
    val listProfile by FriendsHost.listProfile.collectAsState()
    val currentProfile by rememberUpdatedState<() -> FriendsHost.ListProfile?> {
        listProfile?.takeIf { FriendsHost.ready.value && FriendsHost.isCurrentList(it, list) }
    }
    val bitchatAccess = remember { BitchatAccess() }
    val pageState = remember {
        val restored = savedChat?.currentPage() ?: Page.Chats
        MessengerPage(restored, savedChat?.profile?.takeIf { restored != Page.Chats },
            { currentProfile() }, bitchatAccess::cancelPending)
    }
    var page: Page by pageState
    // A home can revoke access while this activity is in the foreground. Hide its last
    // snapshot and show the account notice immediately.
    var notice by remember { mutableStateOf(FriendsHome.notice) }
    DisposableEffect(Unit) {
        val stop = FriendsHome.watchNotice {
            notice = it
            if (it != null) BitchatSession.leave()
        }
        onDispose { stop() }
    }
    // Kept as long as its page, also while the library starts again and there is no account for a moment.
    val toShare = (page as? Page.ShareTo)?.given
    DisposableEffect(toShare) { onDispose { toShare?.drop() } }
    val application = LocalContext.current.applicationContext as Application
    val marketplace = remember(application) { PluginMarketplace(application) }
    val account = list?.optJSONObject("footer")?.string("friends_id").orEmpty()
    val currentPage = page
    SideEffect {
        val profile = pageState.enteredProfile?.takeIf {
            it.account == account && it == currentProfile() && FriendsHome.notice == null && !AppLock.locked
        }
        chatRecreation.chat = when (currentPage) {
            // Gallery returns and one-time jumps belong to the current activity.
            is Page.Chat -> profile?.takeIf { currentPage.highlight == null && currentPage.mediaOrigin == null &&
                !isChannelRef(currentPage.id) }?.let { RecreatedChat(it, currentPage) }
            is Page.Group -> profile?.takeIf { currentPage.highlight == null && currentPage.mediaOrigin == null &&
                it.account == currentPage.account }?.let { RecreatedChat(it, currentPage) }
            else -> null
        }
    }
    val nearbyProfile = listProfile?.takeIf { it.account == account && notice == null }
    val nearbyUnavailable = notice != null || AppLock.locked || !marketplace.bitchatEnabled
    val joinBitchat = bitchatAccess.bind(application, nearbyProfile) {
        marketplace.bitchatEnabled && page == Page.Bitchat && FriendsHome.notice == null && !AppLock.locked &&
            nearbyProfile != null && FriendsHost.listProfile.value == nearbyProfile
    }
    SideEffect {
        if (nearbyUnavailable) bitchatAccess.leave()
        if (notice != null) BitchatSession.useAccount("")
        else nearbyProfile?.let { BitchatSession.useAccount(it.account) }
    }
    if (notice != null) {
        Surface(Modifier.fillMaxSize()) { notice?.let { AccountNotice(it) } }
        return
    }
    var preview by remember { mutableStateOf<String?>(null) }
    preview?.let { path -> PrivatePreview(path) { preview = null } }
    val context = application
    val bitchatDraft = remember(account, marketplace.bitchatEnabled) { BitchatDraft() }
    val library = remember(account) { ChatLibrary(ChatVault(context, account)) }
    val holder = rememberSaveableStateHolder()
    LaunchedEffect(library, list != null) { if (list != null && !library.loaded) library.load() }
    DisposableEffect(library) { onDispose { library.flush() } }
    LaunchedEffect(library, library.loaded) {
        if (library.loaded && library.warning == null && account.isNotBlank()) kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) {
            Waiting.sweep(context, library.state.drafts.values)
            runCatching { OwnCopies.sweep(context.noBackupFilesDir, library.state.drafts.values) }
        }
    }
    LifecycleEventEffect(Lifecycle.Event.ON_STOP) { library.flush() }
    val pending by FriendsHost.pendingOpen.collectAsState()
    val ready by FriendsHost.ready.collectAsState()
    WarmConversations(ready)
    LaunchedEffect(ready) { if (ready) SpokenNames.load() }
    val groupList = groups(ready, account)
    val plugins = remember(account) { PluginStore() }
    val folders = remember(account) { FolderStore(account).apply { apps = { plugins.tabs } } }
    var searchVisit by remember(folders) { mutableStateOf<Pair<Page, InboxSearchPosition>?>(null) }
    fun discardSearchReturn() {
        searchVisit = null
        folders.discardSearchReturn()
    }
    // While the library starts again there is no account for a moment. The Assistant's conversation goes on.
    var assistantOwner by remember { mutableStateOf(account) }
    if (account.isNotBlank() && account != assistantOwner) assistantOwner = account
    val assistant = remember(assistantOwner) { AssistantSession(assistantOwner, context) }
    val channels = remember(account) { ChannelStore() }
    // Only there when the library can take feedback.
    val feedback = ready && list?.opt("feedback_revision") != null
    FollowFeedback(channels, feedback)
    DisposableEffect(assistant) { onDispose { assistant.close() } }
    LifecycleEventEffect(Lifecycle.Event.ON_STOP) { assistant.keep() }
    val supportsPlugins = ready && account.isNotBlank() && "chat.plugins" in FriendsHost.helperCapabilities()
    LaunchedEffect(plugins, supportsPlugins) {
        // The library counts every change to linked apps. Without a count, or after a failure, look at each new list.
        if (supportsPlugins) snapshotFlow {
            list?.opt("plugins_revision")?.takeIf { it is Number && plugins.failure == null } ?: list
        }.conflate().collect { change ->
            plugins.load()
            if (change is Number && appsInFolders()) plugins.loadConnections()
            kotlinx.coroutines.delay(250)
        }
    }
    val appChats = supportsPlugins && appsInFolders()
    val screenOwner = androidx.lifecycle.compose.LocalLifecycleOwner.current
    LaunchedEffect(plugins, appChats, plugins.connections.any { it.waiting }, screenOwner) {
        if (appChats) screenOwner.lifecycle.repeatOnLifecycle(Lifecycle.State.RESUMED) {
            do {
                plugins.loadConnections()
                kotlinx.coroutines.delay(1200)
            } while (plugins.connections.any { it.waiting })
        }
    }
    var scanning by remember { mutableStateOf(false) }
    var scanned by remember(account) { mutableStateOf<String?>(null) }
    var scannedId by remember(account) { mutableStateOf<String?>(null) }
    var connecting by remember(account) { mutableStateOf<PendingAppConnection?>(null) }
    val scan = remember { { scanning = true } }
    var found by remember(account) { mutableStateOf<JSONObject?>(null) }
    val looks = rememberCoroutineScope()
    var contactScan by remember(account) { mutableStateOf<Job?>(null) }
    DisposableEffect(account) { onDispose { contactScan?.cancel() } }
    fun use(code: Scanned) {
        contactScan?.cancel()
        val friend = readScan(code.text) as? Scan.Friend
        fun add(id: String) {
            scannedId = id
            page = Page.AddFriends
        }
        if (friend == null) scanned = code.text
        else if (!canCompare()) add(friend.id)
        else contactScan = looks.launch {
            val said = scanContact(code)
            val chat = said?.string("conversation_id").orEmpty()
            when (said?.string("result")) {
                null, "new" -> add(said?.string("friends_id").orEmpty().ifBlank { friend.id })
                "checked", "friend" -> if (chat.isNotBlank()) page = Page.Chat(chat)
            }
            found = said
        }
    }
    found?.let { ScanOutcome(it) { found = null } }
    if (scanning) FriendsScanner(onCancel = { scanning = false }, anyCode = true) {
        if (scanning) {
            scanning = false
            use(it)
        }
    }
    val openedLink by ScanLinks.opened.collectAsState()
    LaunchedEffect(openedLink, account) {
        val link = openedLink ?: return@LaunchedEffect
        if (account.isBlank()) return@LaunchedEffect
        if (!ScanLinks.opened.compareAndSet(link, null)) return@LaunchedEffect
        discardSearchReturn()
        scanning = false
        scanned = link
    }
    scanned?.let { text ->
        val channel = remember(text) { readScan(text) as? Scan.Channel }
        if (channel != null && (!ready || list == null || feedback)) {
            ReadChannel(channel.name, text, feedback, channels, {
                if (scanned == text) {
                    scanned = null
                    page = if (it == null) Page.Chats else Page.Chat(it)
                }
            }) { if (scanned == text) scanned = null }
        } else ScannedCode(text, ready, plugins, { source ->
            if (scanned == text) {
                scanned = null
                connecting = PendingAppConnection(source)
            }
        }) { if (scanned == text) scanned = null }
    }
    connecting?.let { pending ->
        AppConnection(pending.source, plugins, scan, { appId ->
            if (connecting === pending) {
                connecting = null
                folders.openApp(appId)
                page = Page.Chats
            }
        }) { if (connecting === pending) connecting = null }
    }
    val linkedPluginPeers = remember(plugins.apps, plugins.connections) { plugins.carrierPeers }
    val routeSnapshot = list
    val visibleList = remember(routeSnapshot, linkedPluginPeers) { shownChats(routeSnapshot, linkedPluginPeers) }
    val carriers = when {
        // After a failed first load, nothing is known yet.
        plugins.loaded && (plugins.failure == null || plugins.apps.isNotEmpty()) &&
            (!appChats || plugins.connectionsLoaded) -> linkedPluginPeers
        ready && account.isNotBlank() && !supportsPlugins -> emptySet()
        else -> null
    }
    val directory = remember(visibleList, groupList?.data) { chatDirectory(visibleList, groupList?.data) }
    val supportsFolders = ready && account.isNotBlank() && "chat.folders" in FriendsHost.helperCapabilities()
    // Counts what changed on any of the person's devices. Only libraries that keep folders the same everywhere have it.
    val folderChanges = list?.opt("folders_revision")
    // The tab of a folder can come and go with its app.
    val tabChanges = if (supportsFolders && folderTabs()) list?.opt("plugins_revision") else null
    LaunchedEffect(folders, supportsFolders, folderChanges, tabChanges) {
        if (supportsFolders) {
            while (folders.busy) kotlinx.coroutines.delay(100)
            folders.load()
        }
    }
    LaunchedEffect(assistant, supportsFolders) { if (supportsFolders) assistant.load() }
    fun launchAssistant(from: Page, selection: Set<String>) {
        assistant.clearContext()
        assistant.initial = selection
        assistant.typing = selection.isEmpty() && from == Page.Chats
        page = Page.Assistant(from)
    }
    /** Where the Assistant leads once it is done, unless the person has gone elsewhere meanwhile. */
    fun show(target: AgentPage) {
        if (page !is Page.Assistant) return
        val chat = target.chat?.takeIf { (it in directory || it in assistant.older) && !isChannelRef(it) }
        val group = chat?.takeIf { it.startsWith("group:") }?.removePrefix("group:")
        page = when (target.name) {
            "chats", "archived", "search", "folder" -> {
                folders.archive = target.name == "archived"
                folders.openFolder(target.folder, plugins.tabs)
                folders.search = target.words?.takeIf { target.name == "search" }
                Page.Chats
            }
            "chat" -> if (group != null) Page.Group(account, group) else Page.Chat(chat ?: return)
            "chat info" -> if (chat != null && chat !in directory) Page.Chat(chat) else if (group != null) Page.GroupInfo(account, group, page) else Page.Details(Page.Chat(chat ?: return), account, null, page)
            "folders" -> Page.Folders(account, page)
            "linked apps" -> Page.LinkedApps(page)
            "settings" -> Page.Settings
            "appearance" -> Page.Appearance
            "city" -> Page.Cities
            "profile" -> Page.Profile
            "devices" -> Page.Devices(page)
            "notifications" -> Page.Notifications
            "privacy" -> Page.Privacy
            "storage" -> Page.Storage
            "mesh relay" -> Page.Mesh
            "translation" -> Page.Translation(page)
            "phone assistant" -> Page.PhoneAssistant
            "updates" -> if (BuildConfig.UPDATE_ENABLED) Page.Updates else return
            "add friends" -> Page.AddFriends
            "new group" -> Page.NewGroup(account)
            else -> return
        }
    }
    val style = LocalAppearance.current
    val window = androidx.activity.compose.LocalActivity.current
    val shutApps = remember(directory, plugins.apps) { ShutApps.find(directory.values, plugins.apps) }
    val assistantDirectory = remember(directory, shutApps) { assistantChats(directory, shutApps) }
    val tagConnection by FriendsHost.connectionGeneration.collectAsState()
    val linkedTagApps = plugins.apps.filter { it.linked }.map { it.id }
    val tags = remember(account, tagConnection, AppLock.locked, linkedTagApps) { ChatTags(tagConnection) }
    val profileTags = tags.takeIf { account.isNotBlank() && !AppLock.locked }
    SideEffect {
        ShutApps.tabs = shutApps
        assistant.leaveShut()
        assistant.app = AgentApp(context, style, folders, library, profileTags, assistantDirectory, ::show) { words ->
            if (Feedback.canStart) Feedback.text = words
            window?.let { Feedback.open(it, "Assistant") }
        }
    }
    fun sameMediaOwner(profile: FriendsHost.ListProfile) =
        !AppLock.locked && FriendsHome.notice == null && account == profile.account && FriendsHost.listProfile.value == profile
    fun mediaRouteCurrent(value: Page): Boolean {
        val restore = ((value as? Page.Shared) ?: value.mediaOrigin)?.restored ?: return true
        return sameMediaOwner(restore.profile)
    }
    LaunchedEffect(page, account, listProfile, AppLock.locked) {
        val current = page
        if (!mediaRouteCurrent(current)) {
            discardSearchReturn()
            page = Page.Chats
        } else if ((current is Page.Group && current.account != account) ||
            (current is Page.AddContact && current.account != account) ||
            (current is Page.Request && current.account != account) ||
            (current is Page.GroupInfo && current.account != account) ||
            (current is Page.NewGroup && current.account != account) ||
            (current is Page.Folders && current.account != account) ||
            (current is Page.Person && current.account != account) ||
            (current is Page.Shared && current.account != account) ||
            (current is Page.Compare && current.account != account) ||
            (current is Page.BringOlder && current.account != account) ||
            (current is Page.Details && current.account != account)) page = Page.Chats
    }
    // Its app was unlinked, here or on another device.
    LaunchedEffect(page, plugins.apps) {
        val open = (page as? Page.Chat)?.id ?: (page as? Page.Details)?.chat?.id ?: (page as? Page.Person)?.person?.chat ?: (page as? Page.Shared)?.chat ?: return@LaunchedEffect
        if (plugins.loaded && plugins.failure == null && !plugins.shows(open)) page = Page.Chats
    }
    // A channel that was removed here, or on another account. One just joined isn't in the list yet.
    var channelSeen by remember(account) { mutableStateOf<String?>(null) }
    LaunchedEffect(page, list) {
        val open = ((page as? Page.Chat)?.id ?: (page as? Page.Details)?.chat?.id)?.takeIf(::isChannelRef)
        val seen = channelSeen
        if (open == null && seen == null) return@LaunchedEffect
        val snapshot = list ?: return@LaunchedEffect
        val rows = snapshot.optJSONArray("rows")
        var stillThere = false
        for (index in 0 until (rows?.length() ?: 0)) {
            val id = rows?.optJSONObject(index)?.string("conversation_id")
            if (open != null && id == open) {
                channelSeen = open
                return@LaunchedEffect
            }
            if (seen != null && id == seen) {
                if (open == null) return@LaunchedEffect
                stillThere = true
            }
        }
        val gone = seen?.takeUnless { stillThere } ?: return@LaunchedEffect
        channelSeen = null
        library.update(library.state.edit(gone, Draft()))
        if (open == gone) page = Page.Chats
    }
    // The tab that Contacts opens with, when something led to it.
    var contactsTab by remember(account) { mutableStateOf<String?>(null) }
    LaunchedEffect(page) { if (page != Page.Contacts) contactsTab = null }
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
    val target by MessageNotifications.target.collectAsState()
    LaunchedEffect(target, ready, listProfile, routeSnapshot, visibleList, groupList?.data, groupList?.failure, plugins.apps,
        plugins.loaded, plugins.connectionsLoaded) {
        val route = target ?: return@LaunchedEffect
        val routeProfile = listProfile ?: return@LaunchedEffect
        if (!ready || account.isBlank() || routeProfile.account != account || !FriendsHost.isCurrentList(routeProfile, routeSnapshot) ||
            (supportsPlugins && !plugins.loaded) || (appChats && !plugins.connectionsLoaded)) return@LaunchedEffect
        val direct = visibleList?.entries("rows")?.firstOrNull {
            route == noticeTag(account, it.string("conversation_id"))
        }
        val plugin = plugins.apps.firstOrNull { it.linked && noticeTag(account, it.peerId) == route }
        val olderOf = plugins.apps.firstOrNull { it.linked && noticeTag(account, OlderMessagesHere.thread(it.id)) == route }
        val contactsIn = plugins.apps.firstOrNull { it.linked && noticeTag(account, contactsOf(it.id)) == route }
        val group = groupList?.data?.entries("groups")?.firstOrNull {
            route == noticeTag(account, "group:" + it.string("group_id"))
        }
        page = when {
            route == "inbox" -> Page.Chats
            route == NEEDS_YOU -> { folders.tab = null; folders.archive = false; Page.Chats }
            route == noticeTag(account, "join") -> Page.Devices(Page.Chats)
            plugin != null -> { folders.openApp(plugin.id); Page.Chats }
            olderOf != null -> page.takeIf { it is Page.BringOlder && it.app == olderOf.id } ?: Page.BringOlder(account, olderOf.id, null, Page.Chats)
            contactsIn != null -> { contactsTab = contactsIn.id; Page.Contacts }
            direct != null && incomingRequest(direct) -> Page.AddFriends
            direct != null && sentRequest(direct) -> Page.Request(account, direct.string("conversation_id"), Page.Chats)
            direct != null -> Page.Chat(direct.string("conversation_id"))
            group != null -> Page.Group(account, group.string("group_id"))
            groupList != null && groupList.data == null && !groupList.failure -> return@LaunchedEffect
            else -> Page.Chats
        }
        discardSearchReturn()
        dismissInput()
        scanning = false
        scanned = null
        scannedId = null
        connecting = null
        contactScan?.cancel()
        contactScan = null
        found = null
        preview = null
        MessageNotifications.target.compareAndSet(route, null)
    }
    // Only asks. The person still starts the call on this screen.
    val calling by MessageNotifications.calling.collectAsState()
    val callClient = BackgroundCalls.client?.takeIf { it.belongsTo(account) }
    LaunchedEffect(calling, page, callClient) {
        val tag = calling ?: return@LaunchedEffect
        val chat = (page as? Page.Chat)?.id ?: return@LaunchedEffect
        if (callClient == null || noticeTag(account, chat) != tag) return@LaunchedEffect
        MessageNotifications.calling.value = null
        val row = visibleList?.entries("rows")?.firstOrNull { it.string("conversation_id") == chat }
        if (callablePeer(row) && !inCall) callClient.confirm = DialRequest(chat, row!!.string("title"))
    }
    // GroupContent manages focus while the newest message is visible.
    val windowFocused = LocalWindowInfo.current.isWindowFocused
    val currentThread = if (windowFocused && mediaRouteCurrent(page)) (page as? Page.Chat)?.id else null
    val lifecycleOwner = androidx.lifecycle.compose.LocalLifecycleOwner.current
    LaunchedEffect(currentThread, ready, account, lifecycleOwner) {
        if (ready && account.isNotEmpty() && currentThread != null) {
            lifecycleOwner.lifecycle.repeatOnLifecycle(Lifecycle.State.RESUMED) {
                MessageNotifications.focus(context, currentThread)
            }
        }
    }
    OverLock { CallOverlay(ready, account) }
    LaunchedEffect(page, library.loaded) {
        val selected = (page as? Page.Chat)?.id ?: (page as? Page.Group)?.let { groupKey(it.id) }
        if (mediaRouteCurrent(page) && selected != null && selected in library.state.reminders) library.update(library.state.remind(selected))
    }
    LaunchedEffect(pending) {
        pending?.let {
            page = when {
                it.conversationId in linkedPluginPeers -> {
                    plugins.apps.firstOrNull { app -> app.linked && app.peerId == it.conversationId }
                        ?.let { app -> folders.openApp(app.id) }
                    Page.Chats
                }
                visibleList?.entries("rows")?.any { row -> row.string("conversation_id") == it.conversationId && sentRequest(row) } == true ->
                    Page.Request(account, requireNotNull(it.conversationId), Page.Chats)
                it.conversationId != null && (isAppRequest(it.conversationId!!) || visibleList?.entries("rows")
                    ?.any { row -> row.string("conversation_id") == it.conversationId && incomingRequest(row) } == true) -> Page.AddFriends
                it.conversationId != null -> Page.Chat(requireNotNull(it.conversationId))
                else -> Page.Chats
            }
            discardSearchReturn()
            FriendsHost.pendingOpen.compareAndSet(it, null)
        }
    }
    val home = {
        dismissInput()
        val origin = searchVisit?.takeIf { it.first == page }?.second
        searchVisit = null
        if (origin != null) folders.resumeSearch(origin)
        page = Page.Chats
    }
    fun leaveChat(current: Page) {
        if (page != current) return
        val origin = current.mediaOrigin
        if (origin != null && mediaRouteCurrent(current)) {
            dismissInput()
            page = origin
        } else home()
    }
    val shared by SharedIn.arrived.collectAsState()
    LaunchedEffect(shared, account) {
        val given = shared ?: return@LaunchedEffect
        if (account.isBlank() || !SharedIn.arrived.compareAndSet(given, null)) return@LaunchedEffect
        discardSearchReturn()
        dismissInput()
        scanning = false
        scanned = null
        preview = null
        page = Page.ShareTo(given)
    }
    // Add friends and New group are also opened from Contacts, and lead back there.
    var fromContacts by remember { mutableStateOf(false) }
    LaunchedEffect(page) { if (page != Page.AddFriends && page !is Page.NewGroup) fromContacts = false }
    val leave = {
        dismissInput()
        page = if (fromContacts) Page.Contacts else Page.Chats
    }
    // The page that a result of the search of the settings opened. Back leads from it to the results.
    val settingsSearch = remember(account) { SettingsSearch() }
    var led by remember { mutableStateOf<Page?>(null) }
    LaunchedEffect(page) {
        if (page != led) { FoundRow.forget(); if (page == Page.Settings) led = null }
        if (page == Page.Chats || page == Page.Contacts) { led = null; settingsSearch.edit("") }
    }
    fun openSetting(place: SettingsPlace, row: String?) {
        dismissInput()
        FoundRow.look(place, row)
        val from = Page.Settings
        when (place) {
            SettingsPlace.MAIN -> return
            SettingsPlace.PROFILE -> page = Page.Profile
            SettingsPlace.CALLS -> page = Page.Calls
            SettingsPlace.APPEARANCE -> page = Page.Appearance
            SettingsPlace.BACKGROUND -> page = Page.ChatBackground
            SettingsPlace.PRIVACY -> page = Page.Privacy
            SettingsPlace.FRIENDS_SEE -> page = Page.FriendsSee(from)
            SettingsPlace.LOCK -> page = Page.Lock
            SettingsPlace.NOTIFICATIONS -> page = Page.Notifications
            SettingsPlace.STORAGE -> page = Page.Storage
            SettingsPlace.FOLDERS -> page = Page.Folders(account, from)
            SettingsPlace.APPS -> page = Page.LinkedApps(from)
            SettingsPlace.MARKETPLACE -> page = Page.Marketplace
            SettingsPlace.DEVICES -> page = Page.Devices(from)
            SettingsPlace.TRANSLATION -> page = Page.Translation(from)
            SettingsPlace.MESH -> page = Page.Mesh
            SettingsPlace.ASSISTANT, SettingsPlace.ASSISTANT_SETTINGS -> launchAssistant(from, emptySet())
            SettingsPlace.PHONE_ASSISTANT -> page = Page.PhoneAssistant
            SettingsPlace.UPDATES -> page = Page.Updates
            SettingsPlace.LICENSES -> page = Page.Licenses
        }
        led = page
    }
    val back = {
        if (page == led) { dismissInput(); page = Page.Settings }
        else when (val current = page) {
            is Page.Details -> page = current.from
            is Page.GroupInfo -> page = current.from
            is Page.Person -> page = current.from
            is Page.Request -> if (searchVisit?.first == current) home() else page = current.from
            is Page.AddContact -> { dismissInput(); page = Page.Contacts }
            is Page.Shared -> if (mediaRouteCurrent(current)) page = current.from else home()
            is Page.Chat, is Page.Group -> leaveChat(current)
            is Page.Compare -> page = current.from
            is Page.Devices -> page = current.from
            is Page.FriendsSee -> page = current.from
            is Page.Assistant -> { dismissInput(); page = current.from }
            is Page.Translation -> { dismissInput(); page = current.from }
            is Page.Folders -> { dismissInput(); page = current.from }
            is Page.LinkedApps -> { dismissInput(); page = current.from }
            is Page.BringOlder -> page = current.from
            is Page.Plugin -> page = current.from
            Page.Marketplace -> page = Page.Settings
            Page.Appearance, Page.Updates, Page.Notifications, Page.Storage, Page.Privacy, Page.Lock, Page.Calls, Page.Mesh, Page.PhoneAssistant, Page.Licenses -> page = Page.Settings
            is Page.LicenseOf -> page = Page.Licenses
            Page.Cities, Page.ChatBackground -> page = Page.Appearance
            Page.AddFriends, is Page.NewGroup -> leave()
            else -> home()
        }
    }
    BackHandler(page != Page.Chats) { back() }
    // A group keeps its place while its own pages are open over it, and starts at the newest message otherwise.
    val under = generateSequence(page) { (it as? Page.GroupInfo)?.from ?: (it as? Page.Person)?.from ?: (it as? Page.Shared)?.from }.firstNotNullOfOrNull { it as? Page.Group }
    DisposableEffect(under) { onDispose { under?.let { holder.removeState(groupPlace(it)) } } }
    /** From an open chat: the Assistant used last, which may read that chat for the next message. */
    @Composable
    fun InChat(chat: String, from: Page, content: @Composable () -> Unit) {
        val able = (assistantDirectory[chat]?.let { !isBlocked(it) && !incomingRequest(it) } ?: (isAppRef(chat) && !shut(chat, shutApps))) && supportsFolders
        CompositionLocalProvider(LocalChatAssistant provides remember(chat, from, able) { ChatAssistant(if (!able) null else ({
            dismissInput()
            assistant.clearContext()
            assistant.once = Access(chats = setOf(chat), titles = true, excerpts = true)
            assistant.typing = true
            page = Page.Assistant(from)
        })) }, content = content)
    }
    // Subscribe on entry to Settings so its child pages can draw immediately.
    // Discard private account data when leaving this branch or switching users.
    val accountPages = page == Page.Settings || page == Page.Profile || page is Page.Devices ||
        page == Page.Notifications || page == Page.Storage || page == Page.Mesh || page == Page.Privacy || page is Page.FriendsSee
    val profileData = if (accountPages) nativeView("profile") else null
    val settingsData = if (accountPages) nativeView("settings") else null
    LaunchedEffect(account) { Translation.open(account) }
    CompositionLocalProvider(LocalChatTags provides profileTags,
        LocalTranslationSettings provides { dismissInput(); page = Page.Translation(page) }, LocalScan provides scan,
        LocalFolderName provides { id -> folders.state?.named(id)?.name },
        LocalFolderAround provides { chat -> folders.state?.around(if (chat.startsWith("group/")) "group:" + chat.removePrefix("group/") else chat)?.name },
        LocalCarriers provides carriers, LocalGroups provides groupList?.data,
        LocalShowShared provides { chat, title, kind ->
            dismissInput()
            val parent = when (val current = page) {
                is Page.Details -> if (current.chat.returnToMedia == null) current else {
                    val chatPage = current.chat.copy(returnToMedia = null)
                    current.copy(chat = chatPage, from = if (current.from == current.chat) chatPage else current.from)
                }
                is Page.GroupInfo -> {
                    val group = current.from as? Page.Group
                    if (group?.returnToMedia == null) current else current.copy(from = group.copy(returnToMedia = null))
                }
                else -> current
            }
            page = Page.Shared(account, chat, title, kind, parent)
        },
        LocalBringOlder provides { app, chat -> dismissInput(); page = Page.BringOlder(account, app, chat, page) },
        LocalCompare provides { chat, title -> dismissInput(); page = Page.Compare(account, chat, title, page) },
        LocalShowPerson provides { person -> dismissInput(); page = Page.Person(account, page, person) }) { Surface(Modifier.fillMaxSize()) {
        TranslationNotices()
        Box {
            // A folder and the archive are pages over Chats.
            val over = when {
                page != Page.Chats -> null
                folders.archive -> ARCHIVE
                else -> folders.state?.named(folders.tab)?.id
            }
            val shown = Shown(page, over)
            // What waits in Chats, without the chats that are muted. A request counts as one.
            val unread = remember(visibleList, groupList?.data) {
                inboxWithGroups(visibleList, groupList?.data)?.entries("rows").orEmpty().sumOf { if (it.optBoolean("muted")) 0 else maxOf(it.optInt("unread_count"), if (incomingRequest(it)) 1 else 0) }
            }
            PageChange(shown, { before, after ->
                val from = before.page
                val to = after.page
                if (from == Page.Chats && to == Page.Chats) after.over == null ||
                    folders.state?.let { now -> now.named(before.over)?.let { inner -> now.above(inner).any { it.id == after.over } } } == true
                    else to == Page.Chats || from == Page.Cities || from == Page.ChatBackground || to == Page.Contacts && from != Page.Chats ||
                    (to == (from as? Page.Details)?.from) ||
                    (to == (from as? Page.GroupInfo)?.from) ||
                    (to == (from as? Page.Person)?.from) ||
                    (to == (from as? Page.Request)?.from) ||
                    (to == (from as? Page.Shared)?.from) ||
                    to == from.mediaOrigin ||
                    (to == (from as? Page.Compare)?.from) ||
                    (to == (from as? Page.Devices)?.from) ||
                    (to == (from as? Page.FriendsSee)?.from) ||
                    (to == (from as? Page.Folders)?.from) ||
                    (to == (from as? Page.LinkedApps)?.from) ||
                    (to == (from as? Page.BringOlder)?.from) ||
                    (to == (from as? Page.Plugin)?.from) ||
                    (to == (from as? Page.Assistant)?.from) ||
                    (to == (from as? Page.Translation)?.from) ||
                    (from != Page.Chats && to == Page.Settings)
            }, "Navigation", { if (it.tab == null) it else MainTab.CHATS }, chatSlide = { from, to, back ->
                if (back) from.isChat && !to.isChat else to.isChat && !from.isChat
            }) { place ->
                CompositionLocalProvider(LocalGalleryRouteActive provides {
                    page == place.page && !AppLock.locked && mediaRouteCurrent(place.page)
                }) {
                // An open chat goes to the edges of the screen, all other pages keep clear of them.
                Box(if (place.isChat) Modifier else Modifier.safeDrawingPadding()) {
                MainTabs(place.tab, unread, list?.optJSONObject("footer")?.optJSONObject("avatar"), {
                    dismissInput()
                    page = when (it) {
                        MainTab.CHATS -> Page.Chats
                        MainTab.CONTACTS -> Page.Contacts
                        MainTab.SETTINGS -> Page.Settings
                        MainTab.PROFILE -> Page.Profile
                    }
                }) { tab -> when (val current = when (tab) {
                    // Two of them are on screen while one follows the other.
                    null -> place.page
                    MainTab.CHATS -> Page.Chats
                    MainTab.CONTACTS -> Page.Contacts
                    MainTab.SETTINGS -> Page.Settings
                    MainTab.PROFILE -> Page.Profile
                }) {
                    Page.Chats -> holder.SaveableStateProvider(place.over?.let { "inbox/$it" } ?: "inbox") {
                        val inboxTab = folders.under
                        // AnimatedContent can keep this Inbox composed when a different route owns input.
                        fun inboxPageActive(): Boolean {
                            if (page != place.page || page != Page.Chats && page != Page.Bitchat) return false
                            val overNow = when {
                                page == Page.Bitchat -> null
                                folders.archive -> ARCHIVE
                                else -> folders.state?.named(folders.tab)?.id
                            }
                            return overNow == place.over
                        }
                        fun inboxRowsActive() = page == Page.Chats && inboxPageActive() && folders.under == inboxTab
                        fun openInboxResult(destination: Page, origin: InboxSearchPosition?) {
                            if (!inboxRowsActive()) return
                            if (origin != null) dismissInput()
                            searchVisit = origin?.let { destination to it }
                            page = destination
                        }
                        Inbox(visibleList, ready, library, { if (inboxRowsActive()) page = Page.AddFriends }, { page = Page.Devices(current) }, { page = Page.Devices(current, link = true) },
                            folders, { page = Page.Folders(account, current, it) }, { launchAssistant(current, it) },
                            groupList, plugins, { page = Page.NewGroup(account) },
                            { id, target, origin -> openInboxResult(Page.Group(account, id, target), origin) },
                            { id, origin ->
                                if (inboxRowsActive() && !folders.archive && folders.state?.named(id) != null) {
                                    if (origin != null) dismissInput()
                                    folders.openSearchFolder(id, origin)
                                }
                            },
                            { page = Page.FriendsSee(current) }, { page = Page.Notifications },
                            { connecting = PendingAppConnection(it) }, info@ { ref ->
                                if (!inboxRowsActive()) return@info
                                val id = ref.substringAfter(':')
                                page = when {
                                    isAppRef(ref) -> Page.Details(Page.Chat(ref), account, null, current)
                                    ref.startsWith("folder:") -> Page.Folders(account, current, only = id)
                                    ref.startsWith("group:") -> Page.GroupInfo(account, id, current)
                                    else -> Page.Details(Page.Chat(ref), account, null, current)
                                }
                            }, place.over, inboxPageActive(), canSwitchTab = ::inboxPageActive, canUseRows = ::inboxRowsActive,
                            nearbyEnabled = marketplace.bitchatEnabled,
                            nearbySelected = place.page == Page.Bitchat,
                            selectNearby = { selected ->
                                if (inboxPageActive()) {
                                    dismissInput()
                                    page = if (selected && marketplace.bitchatEnabled) Page.Bitchat else Page.Chats
                                }
                            },
                            nearbyHeader = {
                                BitchatHeader(nearbyProfile, page == Page.Bitchat && !AppLock.locked) {
                                    dismissInput()
                                    page = Page.Plugin(BundledPlugin.BITCHAT, Page.Bitchat)
                                }
                            },
                            nearbyRoom = {
                                BitchatScreen(marketplace, bitchatAccess, bitchatDraft, nearbyProfile,
                                    nearbyProfile != null && marketplace.bitchatEnabled &&
                                        page == Page.Bitchat && !AppLock.locked, joinBitchat)
                            }) {
                            id, highlight, origin ->
                            val destination = if (isAppRequest(id)) Page.Request(account, id, current) else Page.Chat(id, highlight)
                            openInboxResult(destination, origin)
                        }
                    }
                    is Page.Folders -> if (current.account == account) key(account) { ChatFolders(folders, directory, current.initial, home, back, plugins, library, shared = folderChanges != null, only = current.only) }
                    is Page.LinkedApps -> key(account) { LinkedApps(plugins, folderChanges != null, back) }
                    is Page.BringOlder -> if (current.account == account) key(current) { BringOlder(current.app, current.chat, back) }
                    is Page.Assistant -> key(assistantOwner) {
                        AssistantChat(assistant, folders, library, assistantDirectory, back)
                    }
                    Page.AddFriends -> key(account) { AddFriends(account, visibleList.takeIf { ready }, leave, scannedId, { scannedId = null }) { page = Page.Chat(it) } }
                    Page.Contacts -> holder.SaveableStateProvider("contacts:$account") {
                        var searching by remember { mutableStateOf(false) }
                        LocalBar.current?.Hide(searching)
                        Contacts(visibleList, ready, plugins, null, { fromContacts = true; page = Page.AddFriends },
                            { fromContacts = true; page = Page.NewGroup(account) }.takeIf { groupList != null },
                            { page = Page.AddContact(account, it.id) }, { page = Page.Request(account, it, current) }, barSpace, contactsTab, { searching = it }) {
                            page = if (it.chat.isBlank() || it.tagRef.isNotBlank()) Page.Person(account, current, it.person())
                                else Page.Details(Page.Chat(it.chat), account, null, current)
                        }
                    }
                    Page.Settings -> holder.SaveableStateProvider("settings") {
                        ChatSettings(null, { page = Page.Profile }, { page = Page.Appearance },
                            { page = Page.Updates }, { page = Page.Devices(current) }, { page = Page.Notifications },
                            { page = Page.Storage }, { page = Page.Mesh },
                            { page = Page.Folders(account, current) }, { page = Page.Marketplace }, { launchAssistant(current, emptySet()) },
                            { page = Page.PhoneAssistant }, { page = Page.Translation(current) }, { page = Page.Privacy }, { page = Page.Lock }, { page = Page.Calls }, { page = Page.Licenses },
                            settingsSearch, page == current) { SettingsResults(settingsSearch, profileData, settingsData, assistant, ::openSetting) }
                    }
                    Page.Marketplace -> MarketplaceScreen(marketplace, back,
                        linkedApps = { page = Page.LinkedApps(current) }) { page = Page.Plugin(it) }
                    is Page.Plugin -> PluginDetail(current.entry, marketplace, back) { enabled ->
                        if (!enabled) {
                            bitchatAccess.leave()
                            if (page == Page.Bitchat || current.from == Page.Bitchat) page = Page.Chats
                        }
                        marketplace.changeBitchatEnabled(enabled)
                    }
                    Page.Bitchat -> Unit // Rendered by the Chats pager.
                    Page.Privacy -> key(account) { PrivacySettings(settingsData, { page = Page.FriendsSee(current) }, back) }
                    is Page.FriendsSee -> key(account) { PresenceSettings(settingsData, page == current, back) }
                    Page.Lock -> AppLockSettings(account, back)
                    Page.Calls -> CallList(back) { past -> page = if (past.group) Page.Group(account, past.peer) else Page.Chat(past.peer) }
                    is Page.Translation -> key(account) { TranslationSettings(back) }
                    Page.Profile -> key(account) { NativeProfile(profileData, null) { page = Page.Devices(current) } }
                    is Page.Devices -> NativeDevices(profileData, settingsData, current.link, back)
                    Page.Notifications -> key(account) { AlertSettings(settingsData, back) }
                    Page.Licenses -> LicenseList(back) { page = Page.LicenseOf(it) }
                    is Page.LicenseOf -> LicenseText(current.license, back)
                    Page.Mesh -> key(account) { MeshSettings(settingsData, back) }
                    Page.PhoneAssistant -> key(account) { PhoneAssistantSettings(account, back) }
                    Page.Storage -> key(account) { StorageSettings(settingsData, back) }
                    Page.Updates -> UpdateScreen(back)
                    Page.Appearance -> AppearanceScreen(back, { page = Page.ChatBackground }) { page = Page.Cities }
                    Page.ChatBackground -> ChatBackgroundScreen(back)
                    Page.Cities -> CityScreen(back)
                    is Page.ShareTo -> key(current.given) {
                        ShareTo(current.given, library, home) {
                            dismissInput()
                            page = if (it.string("kind") == "group") Page.Group(account, it.string("group_id")) else Page.Chat(it.string("conversation_id"))
                        }
                    }
                    is Page.Details -> if (current.account == account) {
                        key(account, current.chat.id) {
                            val row = list?.entries("rows")?.firstOrNull { it.string("conversation_id") == current.chat.id }
                            if (isLinkedRef(current.chat.id)) ChatInfo(current.chat.id, row, ready, back, { page = current.chat }, home)
                            else ConversationDetails(current.chat.id, row, current.request, ready,
                                back, { page = current.chat }, home, { preview = it })
                        }
                    }
                    is Page.Person -> if (current.account == account) key(account, current.person) {
                        PersonScreen(current.person, ready, back, current.begin) { page = Page.Chat(it) }
                    }
                    is Page.AddContact -> if (current.account == account) key(account, current.app) {
                        val app = plugins.apps.firstOrNull { it.id == current.app && it.linked && it.findBy.isNotEmpty() }
                        // Unlinked meanwhile, or that app can’t do it any more.
                        if (app == null) LaunchedEffect(Unit) { if (page == current) back() }
                        else AddContact(app, ready, back, { dismissInput(); folders.openApp(app.id); page = Page.Chats },
                            { page = Page.Person(account, current, it, begin = true) }) { dismissInput(); page = Page.Chat(it) }
                    }
                    is Page.Request -> if (current.account == account) key(account, current.id) {
                        SentRequest(current.id, list, ready, { if (page == current) back() }) { if (page == current) page = Page.Chat(it) }
                    }
                    is Page.Shared -> if (current.account == account && mediaRouteCurrent(current)) key(current) {
                        SharedMedia(current.chat, current.title, current.kind, current.restored?.position, ready, { if (page == current) back() }) { item, position ->
                            val profile = listProfile
                            if (page == current && profile != null && sameMediaOwner(profile)) {
                                dismissInput()
                                val origin = current.copy(kind = position.kind, restored = SharedReturn(profile, position))
                                page = if (current.chat.startsWith("group:")) {
                                    Page.Group(account, current.chat.removePrefix("group:"), item, origin)
                                } else Page.Chat(current.chat, item, origin)
                            }
                        }
                    }
                    is Page.Compare -> if (current.account == account) key(account, current.chat) { ComparePage(current.chat, current.title, back) }
                    is Page.NewGroup -> if (current.account == account) {
                        NewGroup(groupList, leave, { page = Page.AddFriends }) { page = Page.Group(account, it) }
                    }
                    is Page.Group -> if (current.account == account && mediaRouteCurrent(current)) {
                        holder.SaveableStateProvider(groupPlace(current)) {
                            DraftScreen(groupKey(current.id), library) { draft ->
                                InChat("group:${current.id}", current) {
                                    GroupConversation(current.id, current.highlight, groupList, draft, library.loaded, { page = Page.GroupInfo(account, current.id, current) }) { leaveChat(current) }
                                }
                            }
                        }
                    }
                    is Page.GroupInfo -> if (current.account == account) key(account, current.id) {
                        GroupInfo(current.id, groupList, back, home) { page = current.from as? Page.Group ?: Page.Group(account, current.id) }
                    }
                    is Page.Chat -> if (mediaRouteCurrent(current)) holder.SaveableStateProvider("chat:$account:${current.id}:${current.highlight.orEmpty()}") {
                        DraftScreen(current.id, library) { draft ->
                            InChat(current.id, current) {
                                Conversation(current.id, current.highlight, draft, ready && library.loaded, { leaveChat(current) }, {
                                    if (page == current && !AppLock.locked && mediaRouteCurrent(current)) {
                                        dismissInput()
                                        if (it.chat.isNotBlank()) page = Page.Chat(it.chat)
                                        else { scannedId = it.id; page = Page.AddFriends }
                                    }
                                }) { request ->
                                    dismissInput()
                                    page = Page.Details(current, account, request)
                                }
                            }
                        }
                    }
                } } }
                }
            }
            Box(Modifier.safeDrawingPadding()) { FeedbackEdge(if (inCall) "Call" else page.label) }
        }
    } }
    FeedbackSheet()
    ChatDeletion(library)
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

/** Room for a name and the line below it, also with large text. */
@Composable
internal fun headerHeight() = with(androidx.compose.ui.platform.LocalDensity.current) { maxOf(Sizes.bar, 24.sp.toDp() * 2 + 4.dp) }

/** The picture of an open chat, beside its name. Until the chat is known, its place stays free, so that the name doesn't move. */
@Composable
internal fun HeaderFace(chat: JSONObject?) {
    if (chat == null) Spacer(Modifier.size(Sizes.headerPicture)) else ChatAvatar(chat, Sizes.headerPicture)
}

@Composable
fun Header(title: String, subtitle: String = "", back: (() -> Unit)? = null, route: Connection? = null,
           onTitleClick: (() -> Unit)? = null, shrinks: Boolean = false, face: (@Composable () -> Unit)? = null,
           status: (@Composable RowScope.() -> Unit)? = null, actions: @Composable RowScope.() -> Unit = {}) {
    // Keep room for the title when several buttons share a narrow screen.
    val narrow = androidx.compose.ui.platform.LocalConfiguration.current.screenWidthDp < 380
    CompositionLocalProvider(LocalButtonWidth provides if (shrinks && narrow) 38.dp else if (narrow) 42.dp else 48.dp) { Row(
        Modifier.fillMaxWidth().keepClear().height(headerHeight()).padding(horizontal = 6.dp), verticalAlignment = Alignment.CenterVertically) {
        if (back != null) TelegramButton(R.drawable.msg_arrow_back, "Back", onClick = back)
        val click = if (onTitleClick == null) Modifier else Modifier.fillMaxHeight()
            .clickable(onClickLabel = "Conversation details and actions", onClick = onTitleClick)
        Row(Modifier.weight(1f).then(click), verticalAlignment = Alignment.CenterVertically) {
        face?.invoke()
        Column(Modifier.weight(1f).padding(start = if (face != null) 10.dp else if (back == null) 12.dp else 4.dp),
            verticalArrangement = Arrangement.Center) {
            Text(title, fontSize = 20.sp, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis,
                // Smaller rather than cut off beside many buttons.
                autoSize = if (shrinks) androidx.compose.foundation.text.TextAutoSize.StepBased(12.sp, 20.sp, 0.5.sp) else null)
            if (subtitle.isNotBlank() || route != null) Row(
                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(5.dp)
            ) {
                val words = route?.label?.ifBlank { subtitle } ?: subtitle
                val spokenByIndicator = route?.description?.contains(words) == true
                if (status != null) status() else Text(words, modifier = Modifier.weight(1f, fill = false).then(
                    if (spokenByIndicator) Modifier.clearAndSetSemantics {} else Modifier),
                    color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 13.sp,
                    maxLines = 1, overflow = TextOverflow.Ellipsis)
                if (route != null) RouteIndicator(route)
            }
        }
        }
        actions()
        ScanButton()
    } }
    if (LocalHeaderLine.current) HorizontalDivider(thickness = 0.5.dp, color = MaterialTheme.colorScheme.outlineVariant)
}

internal val LocalButtonWidth = compositionLocalOf { 48.dp }

@Composable
fun TelegramButton(icon: Int, description: String, tint: Color = Tones.barIcon.now,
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
    }, modifier = Modifier.size(LocalButtonWidth.current, 48.dp), shown = { true })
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
    val palette = remember(dark) { lookColors(dark) }
    CompositionLocalProvider(LocalAppearance provides appearance) {
        MaterialTheme(animatedPalette(palette), lookShapes, lookType) {
            // A touched row gets as dark as Telegram's (listSelector).
            CompositionLocalProvider(LocalRippleConfiguration provides RippleConfiguration(rippleAlpha =
                androidx.compose.material.ripple.RippleAlpha(.1f, .1f, .04f, .06f)), content = content)
        }
    }
}
