package org.telegram.friends

import app.shenzhen.friends.embed.SZFriends
import app.shenzhen.friends.home.FriendsHome
import app.shenzhen.friends.notify.Notifications
import app.shenzhen.friends.notify.Request
import app.shenzhen.friends.notify.ReplyLabels
import app.shenzhen.friends.plugin.FriendsHost
import android.app.Notification
import android.app.NotificationManager
import android.app.Activity
import android.app.Instrumentation
import android.content.Intent
import android.os.Bundle
import android.os.SystemClock
import android.provider.Settings
import android.view.accessibility.AccessibilityNodeInfo
import androidx.activity.compose.setContent
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.material3.Surface
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import org.json.JSONObject
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.mapNotNull

// Device-only visual and accessibility smoke test. The examples stay in the
// instrumentation APK, separate from the application and the real Friends store.
class RoutePreviewTest : Instrumentation() {
    private var hold = false
    private var notificationsOnly = false
    private var composerOnly = false
    private var routesOnly = false
    private var bluetoothVideoOnly = false
    private var callVideoOnly = false
    private var cameraPreviewOnly = false
    private var callGalleryOnly = false
    private var settingsOnly = false
    private var searchOnly = false
    private var meshOnly = false
    private var foldersOnly = false
    private var infoOnly = false
    private var wakeOnly = false
    private var imageRecognitionOnly = false
    private var pluginsOnly = false
    private lateinit var screen: MainActivity
    private fun saveAppearance(name: String) {
        check(find("Color theme") != null)
        saveScreen(name)
    }
    private fun saveScreen(name: String) {
        runOnMainSync {
            val view = screen.window.decorView
            val preview = android.graphics.Bitmap.createBitmap(view.width, view.height, android.graphics.Bitmap.Config.ARGB_8888)
            view.draw(android.graphics.Canvas(preview))
            java.io.File(targetContext.cacheDir, "$name.png").outputStream().use {
                preview.compress(android.graphics.Bitmap.CompressFormat.PNG, 100, it)
            }
            preview.recycle()
        }
    }
    private fun saveVisibleScreen(name: String) {
        runOnMainSync {
            val windows = android.view.inspector.WindowInspector.getGlobalWindowViews()
            val view = windows.lastOrNull { it.isShown && it.hasWindowFocus() }
                ?: windows.lastOrNull { it.isShown }
                ?: screen.window.decorView
            check(view.width > 0 && view.height > 0) { "Foreground window has no layout for $name" }
            val preview = android.graphics.Bitmap.createBitmap(view.width, view.height, android.graphics.Bitmap.Config.ARGB_8888)
            try {
                view.draw(android.graphics.Canvas(preview))
                java.io.File(targetContext.cacheDir, "$name.png").outputStream().use {
                    check(preview.compress(android.graphics.Bitmap.CompressFormat.PNG, 100, it))
                }
            } finally { preview.recycle() }
        }
    }
    override fun onCreate(arguments: Bundle?) {
        super.onCreate(arguments)
        hold = arguments?.getString("hold") == "true"
        notificationsOnly = arguments?.getString("notifications") == "true"
        composerOnly = arguments?.getString("composer") == "true"
        routesOnly = arguments?.getString("routes") == "true"
        bluetoothVideoOnly = arguments?.getString("bluetoothVideo") == "true"
        callVideoOnly = arguments?.getString("callVideo") == "true"
        cameraPreviewOnly = arguments?.getString("cameraPreview") == "true"
        settingsOnly = arguments?.getString("settings") == "true"
        searchOnly = arguments?.getString("search") == "true"
        meshOnly = arguments?.getString("mesh") == "true"
        foldersOnly = arguments?.getString("folders") == "true"
        infoOnly = arguments?.getString("info") == "true"
        wakeOnly = arguments?.getString("wake") == "true"
        imageRecognitionOnly = arguments?.getString("imageRecognition") == "true"
        pluginsOnly = arguments?.getString("plugins") == "true"
        callGalleryOnly = arguments?.getString("callGallery") == "true"
        start()
    }

    private fun find(label: String, root: AccessibilityNodeInfo? = uiAutomation.rootInActiveWindow, exact: Boolean = false): AccessibilityNodeInfo? {
        root ?: return null
        val text = root.text?.toString()
        if (text == label || (!exact && text?.startsWith(label) == true) || root.contentDescription?.toString() == label) return root
        for (i in 0 until root.childCount) {
            val child = root.getChild(i) ?: continue
            find(label, child, exact)?.let { return it }
        }
        return null
    }

    private fun navigate(label: String, target: String) {
        val deadline = SystemClock.elapsedRealtime() + 6000
        if (android.os.Build.VERSION.SDK_INT >= 33) uiAutomation.clearCache()
        fun action() = find(label, exact = true) ?: find(label)
        var button = action()
        while (button == null && SystemClock.elapsedRealtime() < deadline) { SystemClock.sleep(20); button = action() }
        check(button != null) {
            val window = uiAutomation.rootInActiveWindow
            "Missing $label in " + window?.packageName + " children=" + window?.childCount +
                " focused=" + screen.hasWindowFocus() + " resumed=" + screen.lifecycle.currentState
        }
        // A fixture can replace the root just as accessibility sees its
        // first frame. Resolve the current clickable node after layout.
        waitForIdleSync()
        if (android.os.Build.VERSION.SDK_INT >= 33) uiAutomation.clearCache()
        button = action()
        while (button?.isClickable == false) button = button.parent
        val view = screen.window.decorView
        val first = java.util.concurrent.atomic.AtomicLong()
        val draw = android.view.ViewTreeObserver.OnDrawListener {
            first.compareAndSet(0L, SystemClock.elapsedRealtime())
        }
        runOnMainSync { view.viewTreeObserver.addOnDrawListener(draw) }
        val start = SystemClock.elapsedRealtime()
        check(button?.performAction(AccessibilityNodeInfo.ACTION_CLICK) == true) { "Could not click $label" }
        var reached = false
        while (SystemClock.elapsedRealtime() - start < 5000) {
            if (android.os.Build.VERSION.SDK_INT >= 33) uiAutomation.clearCache()
            if (find(target) != null) { reached = true; break }
            SystemClock.sleep(12)
        }
        check(reached) { "Missing $target after $label" }
        android.util.Log.i("SZChatNavTest", "$label to $target visible to accessibility in ${SystemClock.elapsedRealtime()-start} ms")
        SystemClock.sleep(420)
        runOnMainSync { view.viewTreeObserver.removeOnDrawListener(draw) }
        if (first.get() > 0) android.util.Log.i("SZChatNavTest", "First redraw after $label in ${first.get()-start} ms")
    }

    private fun verifyOfflineNative() = kotlinx.coroutines.runBlocking {
        check("calls.direct" in FriendsHost.helperCapabilities()) { "Missing native direct call support" }
        check("groups" in FriendsHost.helperCapabilities()) { "Missing native group support" }
        check("groups.owner" in FriendsHost.helperCapabilities()) { "Missing native owner group support" }
        check(FriendsHost.call("call_poll", JSONObject(), timeoutMs = 4000).string("state") == "idle") {
            "Unexpected offline call state"
        }
        val routed = kotlinx.coroutines.withTimeout(4000) {
            FriendsHost.request(FriendsHost.HOST, "subscribe", JSONObject().put("view", "groups"))
        }
        val sub = routed.reply.getJSONObject("result").getString("subscription")
        try {
            val received = kotlinx.coroutines.CompletableDeferred<JSONObject>()
            FriendsHost.watch(sub) { received.complete(it) }
            routed.snapshot?.let { received.complete(it) }
            val snapshot = kotlinx.coroutines.withTimeout(4000) { received.await() }
            check(snapshot.getJSONObject("data").optJSONArray("groups") != null)
        } finally {
            FriendsHost.unwatch(sub)
            FriendsHost.call("unsubscribe", JSONObject().put("subscription", sub), timeoutMs = 4000)
        }
    }

    private fun checkChatControls(incomingVideoOnly: Boolean = false, galleryOnly: Boolean = false) {
        val calls = CallFixture()
        // Permit the test emulator's AVC decoder for the generated color bars.
        fun makeVideo(full: Boolean) = CallVideo(targetContext, { error(it) }, {}, conferenceMedia = full) {
            val device = android.media.MediaCodecList(android.media.MediaCodecList.REGULAR_CODECS)
                .codecInfos.first { !it.isEncoder && Coding.AVC.mime in it.supportedTypes }
            val caps = requireNotNull(device.getCapabilitiesForType(Coding.AVC.mime).videoCapabilities)
            CodecHardware(emptyMap(), mapOf(Coding.AVC to CodecRef(device.name, 0, false, caps)))
        }
        val video = makeVideo(false)
        val currentVideo = androidx.compose.runtime.mutableStateOf(video)
        runOnMainSync {
            screen.setContent {
                TelegramTheme {
                    if (calls.call != null) CallContent(calls, calls.peer, calls::accept, currentVideo.value, calls.buttons)
                    else androidx.compose.material3.Text("Call ended")
                }
            }
        }
        waitForIdleSync()
        val deadline = SystemClock.elapsedRealtime() + 5000
        while (find("Answer", exact = true) == null && SystemClock.elapsedRealtime() < deadline) {
            if (android.os.Build.VERSION.SDK_INT >= 33) uiAutomation.clearCache()
            SystemClock.sleep(60)
        }
        check(targetContext.getSystemService(android.os.PowerManager::class.java).isInteractive) {
            "Wake the disposable test emulator"
        }
        SystemClock.sleep(180)
        saveScreen("call-incoming")
        navigate("Answer", "Mute")
        check(calls.call?.phase == Phase.Active)
        saveScreen("call-active")
        navigate("Mute", "Unmute")
        navigate("Speaker", "Default")
        check(calls.muted && calls.speaker)
        saveScreen("call-muted")
        navigate("Unmute", "Mute")
        navigate("Start video", "Flip camera")
        navigate("Flip camera", "Stop video")
        check(calls.source == Source.Camera && calls.flipped)
        saveScreen("call-camera-controls")
        navigate("Stop video", "Share screen")
        navigate("Share screen", "Stop sharing")
        check(calls.source == Source.Screen)
        saveScreen("call-sharing-controls")
        val initialPriority = video.textPriority
        try {
            navigate("Text priority", "Stop sharing")
            check(video.textPriority != initialPriority && calls.source == Source.Screen)
            val saved = targetContext.getSharedPreferences("call_settings", android.content.Context.MODE_PRIVATE)
            check(saved.getBoolean("text_priority", initialPriority) != initialPriority)
            navigate("Text priority", "Stop sharing")
            check(video.textPriority == initialPriority)
        } finally {
            runOnMainSync { video.prioritizeText(initialPriority) }
        }
        navigate("Stop sharing", "Start video")
        val packet = JSONObject().put("video_kind", "camera").put("video_rotation", 90)
            .put("video_ready", true).put("video", COLOR_BARS)
        fun offer(kind: String) = runOnMainSync {
            video.receive(packet.put("video_kind", kind))
        }
        fun assertHidden() {
            check(!video.viewing && video.remoteShape == null)
            val fields = JSONObject()
            runOnMainSync { video.append(fields) }
            check(!fields.has("video_request_idr") && !fields.has("video"))
        }
        fun decode(kind: String) {
            val until = SystemClock.elapsedRealtime() + 6000
            while (video.remoteShape == null && SystemClock.elapsedRealtime() < until) {
                offer(kind)
                SystemClock.sleep(120)
            }
            check(video.remoteShape == VideoShape(320, 240, 90)) { "Synthetic AVC decode failed: " + video.remoteShape }
        }
        offer("camera")
        decode("camera") // No View tap or local camera consent.
        check(video.source == Source.Off)
        check(find("Hide video") != null)
        navigate("Hide video", "View incoming video")
        offer("camera")
        waitForIdleSync()
        assertHidden()
        offer("off")
        offer("camera")
        waitForIdleSync()
        assertHidden()
        offer("screen")
        decode("screen") // No View tap. Confirm rendering and recovery on the same source.
        val screenOffer = video.offer
        // Exercise the actual gesture. The TextureView and its parent
        // can merge their labels into one accessibility node.
        fun tapPicture() {
            val root = screen.window.decorView
            val start = SystemClock.uptimeMillis()
            for (action in listOf(android.view.MotionEvent.ACTION_DOWN, android.view.MotionEvent.ACTION_UP)) {
                val event = android.view.MotionEvent.obtain(start, SystemClock.uptimeMillis(), action,
                    root.width * .50f, root.height * .30f, 0)
                event.source = android.view.InputDevice.SOURCE_TOUCHSCREEN
                try { sendPointerSync(event) } finally { event.recycle() }
            }
            waitForIdleSync()
            SystemClock.sleep(300)
            if (android.os.Build.VERSION.SDK_INT >= 33) uiAutomation.clearCache()
        }
        tapPicture()
        check(video.viewing && video.controlsHidden && find("End call") == null && find("Hide video") == null)
        tapPicture()
        check(find("Hide video") != null)
        check(video.offer === screenOffer && video.viewing && !video.controlsHidden)
        SystemClock.sleep(STALE_VIDEO_MS + 250)
        runOnMainSync {
            check(video.viewing && video.remoteShape == null)
            check(JSONObject().also(video::append).optBoolean("video_request_idr"))
        }
        decode("screen")
        navigate("Hide video", "View shared screen")
        offer("screen")
        waitForIdleSync()
        assertHidden()
        navigate("View shared screen", "Hide video")
        decode("screen")
        offer("camera")
        assertHidden()
        runOnMainSync { video.receive(JSONObject().put("video_kind", "off").put("video_ready", true)) }
        check(video.remote == Source.Off && calls.call?.phase == Phase.Active)
        navigate("End call", "Call ended")
        check(calls.call == null)
        if (incomingVideoOnly) return
        runOnMainSync { calls.dial() }
        waitForIdleSync()
        SystemClock.sleep(250)
        saveScreen("call-dialing")
        navigate("End call", "Call ended")
        runOnMainSync { calls.conference(false) }
        waitForIdleSync()
        SystemClock.sleep(220)
        saveScreen("call-group-incoming")
        navigate("Answer", "Leave call")
        check(find("Start video", exact = true) == null && find("Share screen", exact = true) == null)
        saveScreen("call-group-bluetooth")
        navigate("Leave call", "Call ended")
        runOnMainSync { calls.conference(true) }
        waitForIdleSync()
        SystemClock.sleep(220)
        saveScreen("call-group-host")
        navigate("Start video", "Stop video")
        navigate("Stop video", "Start video")
        navigate("End call", "Call ended")
        val room = makeVideo(true)
        runOnMainSync {
            video.close()
            currentVideo.value = room
            calls.conference(false, true)
        }
        waitForIdleSync()
        SystemClock.sleep(220)
        navigate("Answer", "Start video")
        val roomPacket = JSONObject().put("video_ready", true).put("video", COLOR_BARS)
            .put("video_rotation", 90).put("video_kind", "camera")
        fun deliver(id: String, second: String = "camera") = runOnMainSync {
            room.receive(roomPacket.put("video_sources", org.json.JSONArray()
                .put(JSONObject().put("id", "one").put("name", "Alex").put("kind", "camera"))
                .put(JSONObject().put("id", "two").put("name", "Kai").put("kind", second)))
                .put("video_source", id).put("video_kind", if (id == "one") "camera" else second))
        }
        fun render(id: String, second: String = "camera") {
            val limit = SystemClock.elapsedRealtime() + 4000
            while (room.remoteShape == null && SystemClock.elapsedRealtime() < limit) {
                deliver(id, second)
                SystemClock.sleep(90)
            }
            check(room.viewing && room.remoteShape == VideoShape(320, 240, 90))
        }
        fun cleared() {
            val fields = JSONObject()
            runOnMainSync {
                check(!room.viewing && room.remoteShape == null)
                room.append(fields)
                check(!fields.has("video_request_idr"))
            }
        }
        render("two", "screen")
        deliver("one")
        cleared()
        waitForIdleSync()
        SystemClock.sleep(220)
        saveScreen("call-group-publishers")
        navigate("View camera from Alex", "Hide video")
        render("one")
        val stale = room.offer
        navigate("Choose video", "Automatic")
        navigate("Kai", "Waiting…")
        cleared()
        runOnMainSync {
            val fields = JSONObject()
            room.append(fields)
            check(fields.getString("video_focus") == "two")
        }
        deliver("one")
        cleared()
        deliver("two")
        runOnMainSync { room.view(stale) }
        cleared()
        navigate("View camera from Kai", "Hide video")
        render("two")
        deliver("two", "screen")
        cleared()
        navigate("View screen from Kai", "Hide video")
        runOnMainSync {
            calls.call = calls.call!!.copy(continuing = true, reconnecting = true)
            room.receive(JSONObject().put("reconnecting", true))
        }
        cleared()
        waitForIdleSync()
        SystemClock.sleep(220)
        saveScreen("call-group-reconnecting")
        runOnMainSync { calls.call = calls.call!!.copy(reconnecting = false, route = "mixed") }
        deliver("two")
        cleared()
        // Synthetic AVC only. Two independent decoder surfaces, same source
        // names and identities as above. No media capture or helper traffic.
        fun galleryFrame(first: String = "camera", second: String = "camera") = runOnMainSync {
            fun frame(id: String, name: String, kind: String, degrees: Int) = JSONObject()
                .put("video_source", id).put("video_source_name", name).put("video_kind", kind)
                .put("video", COLOR_BARS).put("video_codec", "avc").put("video_key", true)
                .put("video_width", 320).put("video_height", 240).put("video_rotation", degrees)
            val alex = frame("one", "Alex", first, 90)
            val kai = frame("two", "Kai", second, 0)
            val fields = JSONObject().also(room::append)
            val grid = fields.optBoolean("video_grid")
            val pin = fields.optString("video_focus")
            val featured = pin.isNotEmpty() || (!grid && (first == "screen") != (second == "screen"))
            val main = if (pin == "two" || (pin.isEmpty() && !grid && second == "screen" && first != second)) kai else alex
            val tiles = org.json.JSONArray()
            if (!featured && fields.optBoolean("video_gallery")) tiles.put(kai)
            room.receive(main.put("video_ready", true).put("video_gallery", true)
                .put("video_sources", org.json.JSONArray()
                    .put(JSONObject().put("id", "one").put("name", "Alex").put("kind", first))
                    .put(JSONObject().put("id", "two").put("name", "Kai").put("kind", second)))
                .put("video_tiles", tiles))
        }
        fun galleryRender(expected: Set<String>, first: String = "camera", second: String = "camera") {
            val deadline = SystemClock.elapsedRealtime() + 4000
            do {
                galleryFrame(first, second)
                SystemClock.sleep(110)
                var done = false
                runOnMainSync {
                    val tiles = requireNotNull(room.gallery).tiles
                    done = tiles.map { it.publisher.id }.toSet() == expected &&
                        tiles.all { it.shape == VideoShape(320, 240, if (it.publisher.id == "one") 90 else 0) }
                }
                if (done) return
            } while (SystemClock.elapsedRealtime() < deadline)
            error("Gallery did not display expected streams: " + expected)
        }
        galleryFrame()
        runOnMainSync {
            check(room.gallery == null && !JSONObject().also(room::append).has("video_gallery"))
        }
        navigate("View group video", "Grid")
        val both = setOf("one", "two")
        galleryRender(both)
        saveScreen("call-gallery")
        val groupView = room.gallery
        navigate("Hide call controls", "Show call controls")
        check(room.controlsHidden && find("Leave call") == null && find("Hide video") == null)
        navigate("Show call controls", "Pin Kai · Camera")
        check(!room.controlsHidden && room.gallery === groupView)
        navigate("Pin Kai · Camera", "Back to grid")
        galleryRender(setOf("two"), "screen")
        runOnMainSync { check(JSONObject().also(room::append).getString("video_focus") == "two") }
        navigate("Grid", "Auto")
        galleryRender(both, "screen")
        runOnMainSync { check(JSONObject().also(room::append).getBoolean("video_grid")) }
        navigate("Auto", "Hide video")
        galleryRender(setOf("one"), "screen")
        saveScreen("call-presenter")
        galleryRender(both, "screen", "screen")
        galleryRender(setOf("two"), "camera", "screen")
        navigate("Hide video", "View group video")
        cleared()
        navigate("View group video", "Grid")
        galleryRender(both)
        runOnMainSync {
            calls.call = checkNotNull(calls.call).copy(continuing = true, reconnecting = true)
            room.receive(JSONObject().put("reconnecting", true))
            check(room.gallery == null && !JSONObject().also(room::append).has("video_gallery"))
        }
        cleared()
        // Both layouts expose "Leave call". Wait for the regular call
        // surface's reconnect status so accessibility cannot click the
        // gallery button that Compose is about to remove.
        val reconnectStatus = "Waiting for a direct connection…"
        val reconnectDeadline = SystemClock.elapsedRealtime() + 4000
        do {
            if (android.os.Build.VERSION.SDK_INT >= 33) uiAutomation.clearCache()
            if (find(reconnectStatus, exact = true) != null && find("Grid", exact = true) == null) break
            check(SystemClock.elapsedRealtime() < reconnectDeadline) { "Gallery did not return to the reconnecting call controls" }
            SystemClock.sleep(32)
        } while (true)
        navigate("Leave call", "Call ended")
        check(calls.call == null)
        if (galleryOnly) {
            runOnMainSync { room.close() }
            return
        }
        runOnMainSync {
            room.close()
            calls.conference(true, true)
            calls.call = calls.call!!.copy(continuityReady = false)
        }
        val warning = "Some people may disconnect if you leave."
        waitForIdleSync()
        check(find(warning) == null)
        SystemClock.sleep(4400)
        if (android.os.Build.VERSION.SDK_INT >= 33) uiAutomation.clearCache()
        check(find(warning) != null)
        saveScreen("call-group-continuity")
        runOnMainSync { calls.call = calls.call!!.copy(continuityReady = true) }
        // Idle does not imply that the next Compose frame has been published
        // to accessibility. Verify both the button and the missing warning.
        val handoffDeadline = SystemClock.elapsedRealtime() + 2000
        while (true) {
            if (android.os.Build.VERSION.SDK_INT >= 33) uiAutomation.clearCache()
            if (find("Leave call") != null && find(warning) == null) break
            check(SystemClock.elapsedRealtime() < handoffDeadline) { "Stale continuity warning" }
            SystemClock.sleep(32)
        }
        navigate("Leave call", "Call ended")
        val group = GroupFixture()
        runOnMainSync {
            screen.setContent {
                TelegramTheme {
                    Surface(Modifier.fillMaxSize().safeDrawingPadding()) {
                        GroupContent(group.id, group, group.data, group.draft, true) {}
                    }
                }
            }
        }
        waitForIdleSync()
        SystemClock.sleep(450)
        saveScreen("group-invited")
        navigate("Join group", "Send to group")
        check(group.data.string("state") == "active")
        saveScreen("group-composer")
        navigate("Send to group", "See you at the north gate!")
        check(group.draft.value.empty && group.data.getJSONArray("messages").length() == 4)
        saveScreen("group-chat")
        navigate("Group members", "Done")
        navigate("Done", "Send to group")

        val guest = GroupFixture(ownerDistributed = true)
        runOnMainSync {
            screen.setContent {
                TelegramTheme {
                    Surface(Modifier.fillMaxSize().safeDrawingPadding()) {
                        GroupContent(guest.id, guest, guest.data, guest.draft, true) {}
                    }
                }
            }
        }
        waitForIdleSync()
        SystemClock.sleep(450)
        saveScreen("group-owner-invited")
        navigate("Join group", "Send to group")
        navigate("Send to group", "See you at the north gate!")
        check(guest.draft.value.empty)
        check(groupBubbles(guest.data).first().getJSONObject("status").string("label") == "Accepted by creator")
        saveScreen("group-owner-chat")
        navigate("Group details", "Done")
        navigate("Done", "Send to group")

        val contacts = List(1200) { i ->
            JSONObject().put("conversation_id", "test-$i").put("title", "Friend ${i + 1}").put("drop_label", "Send")
        }
        runOnMainSync {
            screen.setContent {
                TelegramTheme {
                    Surface(Modifier.fillMaxSize().safeDrawingPadding()) {
                        GroupPicker(contacts, true, true, {}, {}) { _, _, _, _ -> error("Unexpected creation") }
                    }
                }
            }
        }
        waitForIdleSync()
        SystemClock.sleep(400)
        navigate("Select all", "1200 selected")
        saveScreen("group-picker")
        navigate("Clear selection", "0 selected")
        navigate("Direct group", "0 of 7 friends selected")
    }

    private fun checkNearby() {
        val fixture = NearbyFixture()
        runOnMainSync {
            screen.setContent {
                TelegramTheme {
                    Surface(Modifier.fillMaxSize().safeDrawingPadding()) {
                        Column {
                            Header("SZ Chat")
                            InboxTabs(true, fixture.inbox.entries("rows").count(::incomingRequest)) {}
                            if (fixture.opened) Header("Conversation with Alex Chen")
                            else NearbyContent(fixture.inbox, fixture) { id ->
                                check(id == "alex")
                                fixture.opened = true
                            }
                        }
                    }
                }
            }
        }
        waitForIdleSync()
        SystemClock.sleep(450)
        saveScreen("nearby")
        navigate("Show for 5 min", "Stop")
        navigate("Compare", "Compare both screens")
        saveScreen("nearby-code")
        navigate("Hide code", "Compare")
        navigate("Invite Mei Liu", "Withdraw request to Mei Liu")
        saveScreen("nearby-pending")
        navigate("Accept Alex Chen", "Chat with Alex Chen")
        navigate("Withdraw request to Mei Liu", "Decline Bo Wang")
        navigate("Decline Bo Wang", "Chat with Alex Chen")
        check(fixture.inbox.entries("rows").size == 1)
        navigate("Stop", "Show for 5 min")
        saveScreen("nearby-chat")
        navigate("Chat with Alex Chen", "Conversation with Alex Chen")
        check(fixture.opened)
    }

    private fun checkRoutePixels() {
        val cases = listOf("carrying", "idle", "found")
        val rows = cases.map { state ->
            val lanes = org.json.JSONArray()
            for (method in listOf("lan", "internet", "bluetooth")) {
                if (method == "bluetooth" && state == "found") continue
                lanes.put(JSONObject().put("method", method).put("state", if (state == "carrying") state else "idle"))
            }
            JSONObject().put("title", "Test contact").put("time_label", "12:30")
                .put("subtitle", "A message preview long enough to exercise truncation on small screens")
                .put("avatar", JSONObject().put("initials", "T"))
                .put("route", JSONObject().put("kind", "local").put("method", "lan")
                    .put("label", "Nearby, on your network, and online, direct").put("live_routes", lanes))
                .apply {
                    if (state == "found") put("found", JSONObject().put("label", "Found over Bluetooth")
                        .put("methods", org.json.JSONArray().put("bluetooth")))
                }
        }
        val bounds = arrayOfNulls<androidx.compose.ui.geometry.Rect>(rows.size)
        val laidOut = java.util.concurrent.CountDownLatch(1)
        var idle = 0
        runOnMainSync {
            screen.setContent {
                TelegramTheme {
                    idle = androidx.compose.material3.MaterialTheme.colorScheme.onSurfaceVariant.toArgb()
                    Surface(Modifier.fillMaxSize()) {
                        Column(Modifier.safeDrawingPadding()) {
                            rows.forEachIndexed { i, row ->
                                DialogRow(row, Modifier.onGloballyPositioned {
                                    bounds[i] = it.boundsInWindow()
                                    if (bounds.all { box -> box != null }) laidOut.countDown()
                                }) {}
                            }
                        }
                    }
                }
            }
        }
        check(laidOut.await(5, java.util.concurrent.TimeUnit.SECONDS)) { "Route fixtures did not lay out" }
        waitForIdleSync()
        runOnMainSync {
            check(screen.window.attributes.flags and android.view.WindowManager.LayoutParams.FLAG_SECURE != 0)
            val view = screen.window.decorView
            val image = android.graphics.Bitmap.createBitmap(view.width, view.height, android.graphics.Bitmap.Config.ARGB_8888)
            try {
                view.draw(android.graphics.Canvas(image))
                val density = view.resources.displayMetrics.density
                val colors = listOf(0xff22a35a.toInt(), 0xff8b5cf6.toInt(), 0xfff59e0b.toInt())
                val active = checkNotNull(bounds.first())
                // Locate the three active glyphs by their ink, independent of screen size and inset.
                val masks = colors.map { mutableListOf<Pair<Int, Int>>() }
                for (y in active.top.toInt() until active.bottom.toInt()) {
                    for (x in (active.right - 75 * density).toInt() until active.right.toInt()) {
                        val i = colors.indexOf(image.getPixel(x, y))
                        if (i >= 0) masks[i].add(x to y)
                    }
                }
                var end = 0
                for ((i, mask) in masks.withIndex()) {
                    check(mask.size >= 8 * density * density && mask.minOf { it.first } > end) {
                        "Missing or overlapping route glyph $i, ink counts ${masks.map { it.size }}"
                    }
                    end = mask.maxOf { it.first }
                }
                // Both idle and discovery-only Bluetooth should have the same visible rune, in neutral ink.
                for (i in 1 until rows.size) {
                    val offset = checkNotNull(bounds[i]).top.toInt() - active.top.toInt()
                    for ((method, mask) in masks.withIndex()) {
                        val matching = mask.count { (x, y) -> image.getPixel(x, y + offset) == idle }
                        check(matching >= mask.size * 0.8) { "${cases[i]} route $method: $matching of ${mask.size} pixels" }
                    }
                }
                android.util.Log.i("SZChatRoutes", "LAN, internet, Bluetooth ink counts ${masks.map { it.size }}")
            } finally {
                image.recycle()
            }
        }
    }

    // Run only on a fresh isolated emulator with no Bluetooth grants.
    private fun checkMeshRelay() = kotlinx.coroutines.runBlocking {
        check(!MeshRelay.granted(targetContext))
        check("mesh.relay" in FriendsHost.helperCapabilities())
        val saved = FriendsHost.call("set_mesh")
        check(MeshOptions.read(saved)?.bitChat == true)
        class FakeLink(override val address: String) : MeshLink {
            override val capacity = 512
            val packets = mutableListOf<ByteArray>()
            override fun offer(packet: ByteArray) { packets.add(packet) }
        }
        val a = FakeLink("a")
        val b = FakeLink("b")
        val links = listOf(a, b)
        val packet = java.nio.ByteBuffer.allocate(46).put(1).put(0x11).put(6)
            .putLong(System.currentTimeMillis()).put(1).putShort(16)
            .putLong(1).putLong(2).putLong(3).putLong(4).array()
        suspend fun forward(bytes: ByteArray) {
            relayPacket(a, bytes, { links }) { FriendsHost.call("relay_bitchat", it, 2000) }
        }
        try {
            navigate("Settings", "My QR code")
            navigate("Mesh relay", "BitChat")
            check(find("Maximum hops") != null)
            navigate("BitChat", "SZ Friends")
            check(!FriendsHost.call("set_mesh").getBoolean("bitchat"))
            forward(packet)
            check(b.packets.isEmpty())
            navigate("BitChat", "SZ Friends")
            check(FriendsHost.call("set_mesh").getBoolean("bitchat"))
            FriendsHost.call("set_mesh", JSONObject().put("hops", 4))
            forward(packet.clone().apply { this[1] = 0x02 })
            check(b.packets.isEmpty())
            forward(packet)
            forward(packet)
            check(a.packets.isEmpty() && b.packets.single()[2].toInt() == 3)
            navigate("Back", "My QR code")
            check(!MeshRelay.granted(targetContext))
        } finally {
            FriendsHost.call("set_mesh", saved)
        }
    }

    private fun checkAssistantFolders() = kotlinx.coroutines.runBlocking {
        val owner = kotlinx.coroutines.withTimeout(15_000) {
            FriendsHost.list.mapNotNull {
                it?.optJSONObject("footer")?.string("friends_id")?.takeIf(String::isNotBlank)
            }.first()
        }
        check("chat.folders" in FriendsHost.helperCapabilities())
        val store = FolderStore(owner)
        check(store.load())
        val first = requireNotNull(store.state)
        check(first.items.isEmpty() && !first.canUndo) { "Use a fresh emulator" }
        val library = ChatLibrary(ChatVault(targetContext, "test-undo"))
        library.load()
        check(library.allowsAssistantEdits && library.state.assistantEdits.isEmpty())
        val hops = FriendsHost.call("set_mesh").getInt("hops")
        check(hops != 2)
        navigate("New message", "New folder")
        navigate("Assistant", "Set up OpenRouter")
        navigate("Set up OpenRouter", "Assistant settings")
        navigate("Cancel", "Choose chats to share")
        val session = AssistantSession(owner)
        check(session.load())
        val agent = requireNotNull(session.active)
        check(!agent.grant.granted)
        val question = Question(first, "Make Travel, set hops to two and turn on night mode.", agent,
            Access(), emptyList(), emptyList(), assistantTools(false, true, true))
        // Exercise the real helper before and after the network boundary. Never use a key or make a request.
        val proposal = askAssistant(owner, question, emptyMap()) { body ->
            check(body.getJSONObject("provider").getBoolean("zdr"))
            check(body.getJSONObject("provider").getString("data_collection") == "deny")
            check(owner !in body.toString())
            val message = JSONObject(body.getJSONArray("messages").getJSONObject(1).getString("content"))
            check(message.getJSONArray("chats").length() == 0 && message.getJSONArray("folders").length() == 0)
            """{"reply":"Here is the plan.","actions":[{"op":"create","folder":"","name":"Travel","chats":[]}],
                "controls":[{"id":"theme","value":"night","chats":[]},{"id":"set_hops","value":"2","chats":[]}]}"""
        }
        check(!FriendsHost.call("chat_folders").getBoolean("can_undo"))
        check(FriendsHost.call("set_mesh").getInt("hops") == hops)
        session.apply {
            turns += Turn(true, question.prompt)
            turns += Turn(false, proposal.reply)
            this.proposal = proposal
        }
        runOnMainSync {
            screen.setContent {
                TelegramTheme { Surface(Modifier.fillMaxSize().safeDrawingPadding()) {
                    AssistantChat(session, store, library, emptyMap(), true, {}) { error("Unexpected navigation") }
                } }
            }
        }
        waitForIdleSync()
        SystemClock.sleep(450)
        check(find("Needs your input") != null && find("Maximum relay hops") != null)
        navigate("Apply", "Undo all assistant changes")
        check(FriendsHost.call("set_mesh").getInt("hops") == 2)
        val reopened = FolderStore(owner)
        check(reopened.load() && reopened.state?.items?.single()?.name == "Travel")
        check(reopened.state?.canUndo == true)
        val reloaded = ChatLibrary(library.vault)
        reloaded.load()
        check(reloaded.state.assistantEdits.single().field == "theme")
        navigate("Undo all assistant changes", "Undo all assistant changes?")
        navigate("Undo all", "Assistant changes undone")
        check(reopened.load() && reopened.state?.items?.isEmpty() == true && reopened.state?.canUndo == false)
        check(FriendsHost.call("set_mesh").getInt("hops") == hops)
        check(library.state.assistantEdits.isEmpty())
        // A controls-only approval must consume its ticket too.
        val current = requireNotNull(store.state)
        val controls = askAssistant(owner, question.copy(base = current), emptyMap()) {
            """{"reply":"Open settings?","actions":[],"controls":[{"id":"settings","value":"","chats":[]}]}"""
        }
        check(controls.actions.isEmpty() && store.approve(controls))
        check(runCatching { FriendsHost.call("chat_folders_apply", controls.approval()) }.isFailure)
        val other = AssistantSession(owner)
        check(other.load() && other.save(null, "Organizer", DEFAULT_MODEL, Access()))
        check(session.load())
        navigate("Choose agent", "Organizer")
        navigate("Organizer", "Choose chats to share")
        check(session.turns.isEmpty() && session.active?.name == "Organizer")
        navigate("Choose chats to share", "Agent access")
        navigate("Until revoked", "Chat titles")
        navigate("Chat titles", "All chats")
        navigate("All chats", "Include all chats")
        navigate("Include all chats", "Confirm context")
        navigate("Confirm context", "Allow until revoked?")
        navigate("Allow", "Until revoked · All chats")
        check(other.load() && other.active?.grant == Access(all = true, titles = true))
        navigate("Access", "Agent access")
        navigate("Revoke", "Revoke access?")
        navigate("Revoke", "Choose chats to share")
        check(other.load() && other.active?.grant == Access())
        navigate("Choose agent", "Delete Organizer")
        navigate("Delete Organizer", "Delete Organizer?")
        navigate("Delete", "Choose chats to share")
        check(other.load() && other.agents.single() == agent)
        val gid = "ae".repeat(16)
        val directory = chatDirectory(JSONObject("""{"rows":[{"conversation_id":"a","title":"Alice"}]}"""),
            JSONObject("""{"groups":[{"group_id":"$gid","title":"Study group","state":"active"}]}"""))
        val picked = androidx.compose.runtime.mutableStateOf(emptySet<String>())
        runOnMainSync {
            screen.setContent {
                TelegramTheme { Surface(Modifier.fillMaxSize().safeDrawingPadding()) {
                    Column {
                        androidx.compose.material3.Text("${picked.value.size} chosen")
                        ChatPicker(directory, picked.value, Modifier.fillMaxSize()) { picked.value = it }
                    }
                } }
            }
        }
        navigate("Alice", "1 chosen")
        navigate("Study group", "2 chosen")
        check(picked.value == setOf("a", "group:$gid"))
        navigate("Clear selection", "0 chosen")
        val snapshot = JSONObject().put("rows", org.json.JSONArray(directory.values.toList()))
        val selection = java.util.concurrent.atomic.AtomicReference<Set<String>>()
        runOnMainSync {
            screen.setContent {
                TelegramTheme { Surface(Modifier.fillMaxSize().safeDrawingPadding()) {
                    Inbox(snapshot, true, library, {}, {}, {}, reopened, { selection.set(it) },
                        { error("Unexpected assistant") }, null, PluginStore(), {}, {},
                        { _, _ -> error("Opened group") }) { _, _ -> error("Opened chat") }
                } }
            }
        }
        waitForIdleSync()
        SystemClock.sleep(450)
        if (android.os.Build.VERSION.SDK_INT >= 33) uiAutomation.clearCache()
        var node = find("Alice")
        while (node?.isLongClickable == false) node = node.parent
        check(node?.performAction(AccessibilityNodeInfo.ACTION_LONG_CLICK) == true)
        SystemClock.sleep(450)
        navigate("Study group", "Pin to top")
        navigate("Add to folder", "New folder")
        navigate("New folder", "Ask Assistant")
        check(selection.get() == setOf("a", "group:$gid"))
    }

    private fun checkPlugins() = kotlinx.coroutines.runBlocking {
        check("chat.plugins" in FriendsHost.helperCapabilities()) { "Missing app folder IPC capability" }
        val real = FriendsHost.call("plugin_apps", JSONObject(), timeoutMs = 5000)
        check(real.optJSONArray("apps") != null) { "Helper did not return app folders" }

        val observed = java.util.concurrent.CopyOnWriteArrayList<Pair<String, JSONObject>>()
        val store = PluginStore { kind, args ->
            observed += kind to JSONObject(args.toString())
            when (kind) {
                "plugin_apps" -> JSONObject().put("apps", org.json.JSONArray().put(JSONObject()
                    .put("app_id", "app-demo").put("peer_id", "peer-demo").put("source", "demo.chat")
                    .put("name", "Demo").put("linked", true).put("unread", 2).put("thread_count", 1)))
                "plugin_threads" -> JSONObject().put("threads", org.json.JSONArray().put(JSONObject()
                    .put("thread_id", "thread-ui").put("title", "Android UI").put("sender", "Ada")
                    .put("text", "Exact reply target fixture").put("timestamp_ms", 1798015000000L)
                    .put("unread", 2).put("can_reply", true).put("event_id", "event-target")
                    .put("match_id", if (args.optString("query").isBlank()) "" else "event-target"))).put("more", false)
                "plugin_history" -> {
                    val filtered = args.optString("query").isNotBlank()
                    val messages = org.json.JSONArray()
                    if (!filtered) messages.put(JSONObject().put("seq", 1).put("event_id", "event-old")
                        .put("sender", "Ada").put("text", "Hello from app").put("timestamp_ms", 1798014990000L)
                        .put("outgoing", false).put("status", "received"))
                    messages.put(JSONObject().put("seq", 2).put("event_id", "event-target")
                        .put("sender", "Ada").put("text", "Exact reply target fixture").put("timestamp_ms", 1798015000000L)
                        .put("outgoing", false).put("status", "received"))
                    JSONObject().put("messages", messages).put("more", false).put("can_reply", true)
                        .put("event_id", "event-target").put("title", "Android UI")
                }
                "plugin_reply" -> JSONObject().put("status", "queued")
                else -> JSONObject()
            }
        }
        store.load()
        val app = store.apps.single()
        check(app.linked && app.source == "demo.chat")
        val selected = androidx.compose.runtime.mutableStateOf<String?>(null)
        runOnMainSync {
            screen.setContent {
                TelegramTheme {
                    Surface(Modifier.fillMaxSize().safeDrawingPadding().imePadding()) {
                        if (selected.value == null) {
                            PluginFolderScreen(app, store, {}) { selected.value = it }
                        } else {
                            PluginConversationScreen(app, selected.value.orEmpty(), store) { selected.value = null }
                        }
                    }
                }
            }
        }
        waitForIdleSync()
        navigate("Android UI", "Search messages")
        navigate("Search messages", "Search in this conversation")
        setPluginField("Search in this conversation", "target")
        val searchUntil = SystemClock.elapsedRealtime() + 5000
        var searchLoaded = false
        while (!searchLoaded && SystemClock.elapsedRealtime() < searchUntil) {
            if (android.os.Build.VERSION.SDK_INT >= 33) uiAutomation.clearCache()
            val requested = observed.any { it.first == "plugin_history" && it.second.optString("query") == "target" }
            searchLoaded = requested && find("Exact reply target fixture") != null && find("Hello from app") == null
            SystemClock.sleep(30)
        }
        check(searchLoaded) { "In-thread search did not filter messages" }
        navigate("Close search", "Hello from app")
        setPluginField("Message", "Thanks from Android")
        navigate("Send", "Message")
        val until = SystemClock.elapsedRealtime() + 5000
        while (observed.none { it.first == "plugin_reply" } && SystemClock.elapsedRealtime() < until) SystemClock.sleep(20)
        val reply = observed.single { it.first == "plugin_reply" }.second
        check(reply.getString("app_id") == "app-demo")
        check(reply.getString("thread_id") == "thread-ui")
        check(reply.getString("event_id") == "event-target")
        check(reply.getString("text") == "Thanks from Android")
        saveScreen("app-plugin-thread")
    }

    private fun setPluginField(hint: String, text: String) {
        val deadline = SystemClock.elapsedRealtime() + 4000
        var field: AccessibilityNodeInfo? = null
        while (field == null && SystemClock.elapsedRealtime() < deadline) {
            if (android.os.Build.VERSION.SDK_INT >= 33) uiAutomation.clearCache()
            var marker = find(hint)
            repeat(8) {
                val node = marker
                if (node != null && node.isEnabled && node.isVisibleToUser &&
                    node.actionList.any { it.id == AccessibilityNodeInfo.ACTION_SET_TEXT }) {
                    field = node
                    return@repeat
                }
                marker = node?.parent
            }
            if (field == null) SystemClock.sleep(25)
        }
        check(field != null) { "Missing plugin field $hint" }
        val args = Bundle().apply { putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, text) }
        check(field!!.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, args)) { "Could not enter plugin text" }
    }

    private fun checkMessageInfo() = kotlinx.coroutines.runBlocking {
        fun awaitLabel(label: String): AccessibilityNodeInfo {
            val until = SystemClock.elapsedRealtime() + 5500
            do {
                if (android.os.Build.VERSION.SDK_INT >= 33) uiAutomation.clearCache()
                find(label)?.let { return it }
                SystemClock.sleep(30)
            } while (SystemClock.elapsedRealtime() < until)
            error("Missing $label")
        }
        fun longPress(label: String) {
            var node: AccessibilityNodeInfo? = awaitLabel(label)
            while (node?.isLongClickable == false) node = node.parent
            check(node?.performAction(AccessibilityNodeInfo.ACTION_LONG_CLICK) == true)
            awaitLabel("Info")
        }
        val saved = FriendsHost.call("set_mesh")
        check(!saved.getBoolean("debug"))
        try {
            navigate("Settings", "My QR code")
            if (find("Debug mode") == null) {
                fun scroll(node: AccessibilityNodeInfo?): Boolean {
                    node ?: return false
                    if (node.isScrollable && node.performAction(AccessibilityNodeInfo.ACTION_SCROLL_FORWARD)) return true
                    return (0 until node.childCount).any { scroll(node.getChild(it)) }
                }
                scroll(uiAutomation.rootInActiveWindow)
                SystemClock.sleep(350)
            }
            navigate("Debug mode", "Mesh relay")
            check(FriendsHost.call("set_mesh").getBoolean("debug"))
            val item = JSONObject().put("item_id", "m1").put("kind", "message").put("text", "Route sample")
            val file = JSONObject().put("item_id", "f1").put("kind", "transfer")
                .put("file", JSONObject().put("name", "route.pdf"))
            val groupScope = HistoryScope(group = "ad".repeat(16))
            val delivery = JSONObject().put("kind", "message").put("text", "Relayed group message")
                .put("history_id", "h913").put("item_id", "h913")
            // Untrusted historic helper payloads must never reach visible text,
            // accessibility, paging actions or a subsequent helper request.
            fun hostile(route: String) = JSONObject().put("route", route)
                .put("next_offset", 32).put("id", "sensitive-id")
                .put("nodes", org.json.JSONArray().put(JSONObject().put("name", "sensitive-label")
                    .put("address", "198.51.100.7").put("id", "sensitive-peer")
                    .put("info", "sensitive-connection")))
            fun verifyPrivate(showNote: Boolean) {
                if (showNote) awaitLabel(DEBUG_PRIVACY_NOTE)
                if (android.os.Build.VERSION.SDK_INT >= 33) uiAutomation.clearCache()
                val forbidden = listOf("sensitive-", "198.51.100.7", "Wi-Fi Direct", "p2p_wifi",
                    "More nodes", "Previous page", "→")
                fun visit(node: AccessibilityNodeInfo?) {
                    node ?: return
                    for (field in listOf(node.text, node.contentDescription, if (android.os.Build.VERSION.SDK_INT >= 30) node.stateDescription else null)) {
                        check(forbidden.none { field?.contains(it) == true }) { "Unsafe diagnostic in Message info" }
                    }
                    for (i in 0 until node.childCount) visit(node.getChild(i))
                }
                visit(requireNotNull(uiAutomation.rootInActiveWindow))
                check((find(DEBUG_PRIVACY_NOTE) != null) == showNote)
            }
            runOnMainSync {
                screen.setContent {
                    TelegramTheme {
                        Surface(Modifier.fillMaxSize().safeDrawingPadding()) {
                            Column {
                                MessageBubble(item, {}, true, false, {}, {}, {},
                                    onInfo = messageInfoAction(HistoryScope(direct = "peer"), item) {
                                        check(it.string("message_id") == "m1" && it.string("conversation_id") == "peer")
                                        check(it.length() == 2)
                                        hostile("bluetooth").put("hops", 2)
                                    })
                                MessageBubble(file, {}, true, false, {}, {}, {},
                                    onInfo = messageInfoAction(HistoryScope(direct = "peer"), file) {
                                        check(it.string("message_id") == "f1" && it.length() == 2)
                                        hostile("sensitive-label").put("hops", "sensitive-count")
                                    })
                                MessageBubble(delivery, {}, true, false, {}, {}, {},
                                    onInfo = messageInfoAction(groupScope, delivery) {
                                        check(it.string("message_id") == "h913" && it.string("group_id") == groupScope.group)
                                        check(it.length() == 2)
                                        hostile("lan").put("prior_route", "p2p_wifi").put("hops", 3)
                                    })
                            }
                        }
                    }
                }
            }
            waitForIdleSync()
            longPress("Route sample")
            navigate("Info", "Bluetooth")
            awaitLabel("Hops")
            awaitLabel("2")
            verifyPrivate(true)
            navigate("Close", "Route sample")
            longPress("route.pdf")
            navigate("Info", "Unknown")
            check(find("Hops") == null)
            verifyPrivate(true)
            navigate("Close", "Route sample")
            longPress("Relayed group message")
            navigate("Info", "Final link")
            awaitLabel("Local network")
            check(find("Hops") == null)
            verifyPrivate(true)
            navigate("Close", "Route sample")
            FriendsHost.call("set_mesh", JSONObject().put("debug", false))
            longPress("Route sample")
            navigate("Info", "Bluetooth")
            verifyPrivate(false)
            navigate("Close", "Route sample")
            val base = GroupFixture()
            val marks = java.util.concurrent.LinkedBlockingQueue<String>()
            val group = object : GroupSession by base {
                override suspend fun markRead(through: String) { marks.add(through) }
            }
            val message = JSONObject().put("message_id", "m91").put("history_id", "h910")
                .put("sender_conversation_id", "peer").put("text", "Group sample")
            runOnMainSync {
                base.data = JSONObject(base.data.toString()).put("state", "active").put("unread_count", 2)
                    .put("has_later", true).put("latest_history_id", "h910")
                    .put("messages", org.json.JSONArray().put(message))
                screen.setContent {
                    TelegramTheme {
                        Surface(Modifier.fillMaxSize().safeDrawingPadding()) {
                            GroupContent(base.id, group, group.data, base.draft, true) {}
                        }
                    }
                }
            }
            waitForIdleSync()
            awaitLabel("Group sample")
            SystemClock.sleep(350)
            check(marks.isEmpty())
            runOnMainSync { base.data = JSONObject(base.data.toString()).put("has_later", false) }
            check(marks.poll(4, java.util.concurrent.TimeUnit.SECONDS) == "h910")
            longPress("Group sample")
            // The real helper has no route record for this synthetic group.
            navigate("Info", "Unknown")
            check(find("Hops") == null)
            verifyPrivate(false)
            navigate("Close", "Group sample")
        } finally {
            FriendsHost.call("set_mesh", saved)
        }
    }

    // Disposable emulator only. Restore both independent settings after testing.
    private fun checkMessageWake() = kotlinx.coroutines.runBlocking {
        check(Notifications.allowed(targetContext)) { "Grant notification permission to the disposable emulator" }
        val manager = targetContext.getSystemService(NotificationManager::class.java)
        val prefs = targetContext.getSharedPreferences("call_settings", android.content.Context.MODE_PRIVATE)
        val originalCalls = prefs.all["background"] as? Boolean
        val originalMessages = Notifications.preferences(targetContext).getBoolean(Notifications.BACKGROUND_ON, false)
        fun calls(enabled: Boolean?) = runOnMainSync {
            val edit = prefs.edit()
            if (enabled == null) edit.remove("background") else edit.putBoolean("background", enabled)
            edit.apply()
            screen.updateCallService()
        }
        suspend fun messages(enabled: Boolean) {
            FriendsHost.call("set_notifications", JSONObject().put("background", enabled))
        }
        fun verify(title: String?) {
            val end = SystemClock.elapsedRealtime() + 18000
            do {
                val cards = manager.activeNotifications
                val visible = cards.singleOrNull { it.id == IncomingNotifications.SERVICE_ID }
                    ?.notification?.extras?.getCharSequence(Notification.EXTRA_TITLE)?.toString()
                if (visible == title && cards.none { it.tag == "friends.restarted" || it.notification.channelId == "friends.background" }) return
                SystemClock.sleep(75)
            } while (SystemClock.elapsedRealtime() < end)
            error("Wrong listener status for $title")
        }
        val gid = "cf".repeat(16)
        val thread = "group:$gid"
        // Welcome precedes the first list snapshot on a cold start. No
        // account-specific tags or preferences until the actual identity arrives.
        val owner = kotlinx.coroutines.withTimeout(15_000) {
            FriendsHost.list.mapNotNull {
                it?.optJSONObject("footer")?.string("friends_id")?.takeIf(String::isNotBlank)
            }.first()
        }
        val tag = noticeTag(owner, thread)
        fun groupNotice(key: String, history: String?, expected: String) {
            val args = JSONObject().put("key", key).put("thread", thread).put("kind", "group")
                .put("channel", "messages").put("title", "Group probe").put("body", "Test sender: Test message")
                .put("open", JSONObject().put("url", "")).put("silent", true).put("history_id", history)
            val posted = java.util.concurrent.CompletableFuture<Boolean>()
            SZFriends.command("notifyPost", args) { value, err ->
                posted.complete(err == null && value != null && JSONObject(value).optBoolean("done"))
            }
            check(posted.get(5, java.util.concurrent.TimeUnit.SECONDS))
            val end = SystemClock.elapsedRealtime() + 5000
            do {
                val card = manager.activeNotifications.singleOrNull { it.tag == tag }?.notification
                if (card?.extras?.getString(NOTICE_HISTORY) == expected) {
                    check(!card.publicVersion.extras.containsKey(NOTICE_HISTORY))
                    check(card.actions.map { it.title.toString() }.containsAll(listOf("Reply", "Mark as read")))
                    check(card.visibility == Notification.VISIBILITY_PRIVATE)
                    return
                }
                SystemClock.sleep(75)
            } while (SystemClock.elapsedRealtime() < end)
            error("Group history handle missing from posted card")
        }
        try {
            calls(false)
            messages(true)
            verify(null)
            runOnMainSync { BackgroundCalls.setForeground(screen, false) }
            verify("Listening for messages")
            groupNotice("$thread:101:legacy", null, "h101")
            groupNotice("opaque-message-key", "h102", "h102")
            calls(true)
            verify("Listening for messages and calls")
            messages(false)
            verify("Listening for calls")
            runOnMainSync { BackgroundCalls.setForeground(screen, true) }
            verify(null)
            runOnMainSync { BackgroundCalls.setForeground(screen, false) }
            verify("Listening for calls")
            calls(false)
            verify(null)
        } finally {
            runOnMainSync { BackgroundCalls.setForeground(screen, true) }
            Notifications.withdraw(targetContext, thread)
            calls(originalCalls)
            messages(originalMessages)
        }
    }

    private fun checkHistorySearch() {
        // Confirm the bundled helper accepts the new API, then exercise
        // pagination and navigation on isolated deterministic group data.
        check("groups.search" in FriendsHost.helperCapabilities())
        kotlinx.coroutines.runBlocking {
            val page = FriendsHost.call("search_messages", HistoryScope().request("lake", 0, true))
            check(page.has("results") && page.has("more"))
        }
        val base = GroupFixture(ownerDistributed = true)
        val draft = base.draft.value
        val group = object : GroupSession by base {
            override val searchable = true
            override suspend fun search(fields: JSONObject): JSONObject {
                check(fields.string("group_id") == base.id && fields.string("query") == "lake")
                val newest = fields.optInt("offset") == 0
                val hit = JSONObject().put("group_id", base.id).put("conversation_id", "group:" + base.id)
                    .put("message_id", if (newest) "h401" else "h1").put("sender_label", "Alex")
                    .put("excerpt", org.json.JSONArray().put(JSONObject().put("text", if (newest) "Lake today" else "Lake last year")))
                return JSONObject().put("results", org.json.JSONArray().put(hit)).put("more", newest)
                    .apply { if (newest) put("next_offset", 1) }
            }
            override fun seek(historyId: String?) {
                val older = historyId == "h1"
                val id = if (older) 1 else 401
                val rows = org.json.JSONArray()
                for (n in id..id + 16) rows.put(JSONObject().put("history_id", "h$n")
                    .put("sender_conversation_id", "a").put("sender", "Alex")
                    .put("message_id", "m$n").put("text", when (n) {
                        1 -> "Lake last year"
                        401 -> "Lake today"
                        417 -> "Latest post"
                        else -> "Message $n"
                    }))
                base.data = JSONObject(base.data.toString()).put("state", "active").put("can_send", true)
                    .put("messages", rows).put("highlight_item_id", historyId).put("has_later", older)
            }
        }
        runOnMainSync {
            group.seek(null)
            screen.setContent {
                TelegramTheme {
                    Surface(Modifier.fillMaxSize().safeDrawingPadding()) {
                        GroupContent(base.id, group, group.data, base.draft, true) {}
                    }
                }
            }
        }
        waitForIdleSync()
        navigate("Search messages", "Close search")
        fun editor(node: AccessibilityNodeInfo?): AccessibilityNodeInfo? {
            node ?: return null
            if (node.isEditable) return node
            for (i in 0 until node.childCount) editor(node.getChild(i))?.let { return it }
            return null
        }
        val text = Bundle().apply { putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, "lake") }
        check(editor(uiAutomation.rootInActiveWindow)?.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, text) == true)
        val deadline = SystemClock.elapsedRealtime() + 5000
        while (find("1 of 1+") == null || find("Lake today") == null) {
            check(SystemClock.elapsedRealtime() < deadline) { "First search result missing" }
            if (android.os.Build.VERSION.SDK_INT >= 33) uiAutomation.clearCache()
            SystemClock.sleep(50)
        }
        navigate("Older match", "Lake last year")
        check(find("2 of 2") != null)
        saveScreen("group-search-match")
        navigate("Newer match", "Lake today")
        navigate("Show list", "Show in chat")
        saveScreen("group-search-list")
        navigate("Lake last year", "Show list")
        navigate("Close search", "Send to group")
        check(base.draft.value === draft)
        navigate("Newest messages", "Latest post")
        check(base.data.isNull("highlight_item_id") && !base.data.optBoolean("has_later"))
    }

    private fun checkImageRecognitionViewer(activity: MainActivity) {
        val firstPayload = "https://example.com/a?x=1&y=2"
        val secondPayload = "line one\r\nline two"
        val image = android.graphics.Bitmap.createBitmap(760, 520, android.graphics.Bitmap.Config.ARGB_8888)
        val canvas = android.graphics.Canvas(image)
        canvas.drawColor(android.graphics.Color.WHITE)
        val paint = android.graphics.Paint(android.graphics.Paint.ANTI_ALIAS_FLAG).apply {
            color = android.graphics.Color.BLACK
            textSize = 58f
            typeface = android.graphics.Typeface.create("sans-serif", android.graphics.Typeface.BOLD)
        }
        canvas.drawText("Hello local world", 40f, 84f, paint)
        fun code(value: String, left: Int, inverted: Boolean = false) {
            val matrix = com.google.zxing.qrcode.QRCodeWriter().encode(value,
                com.google.zxing.BarcodeFormat.QR_CODE, 280, 280)
            for (y in 0 until matrix.height) for (x in 0 until matrix.width) {
                val black = if (inverted) !matrix[x, y] else matrix[x, y]
                paint.color = if (black) android.graphics.Color.BLACK else android.graphics.Color.WHITE
                canvas.drawRect((left + x).toFloat(), 160f + y, (left + x + 1).toFloat(), 161f + y, paint)
            }
        }
        code(firstPayload, 50)
        code(secondPayload, 400, inverted = true)
        val rotate = android.graphics.Matrix().apply { postRotate(270f) }
        val sideways = android.graphics.Bitmap.createBitmap(image, 0, 0, image.width, image.height, rotate, true)
        image.recycle()
        val file = java.io.File(targetContext.cacheDir, "viewer-synthetic.png")
        file.outputStream().use { check(sideways.compress(android.graphics.Bitmap.CompressFormat.PNG, 100, it)) }
        sideways.recycle()

        runOnMainSync {
            activity.setContent {
                TelegramTheme {
                    Surface(Modifier.fillMaxSize()) { PrivateImageViewer(file) {} }
                }
            }
        }
        waitForIdleSync()
        val viewerDeadline = SystemClock.elapsedRealtime() + 10000
        while (find("Rotate image") == null || find("Text & QR") == null) {
            check(SystemClock.elapsedRealtime() < viewerDeadline) {
                val root = uiAutomation.rootInActiveWindow
                "Image viewer actions missing; root=$root package=${root?.packageName}"
            }
            if (android.os.Build.VERSION.SDK_INT >= 33) uiAutomation.clearCache()
            SystemClock.sleep(40)
        }
        saveVisibleScreen("image-viewer-idle")
        navigate("Rotate image", "Text & QR")
        saveVisibleScreen("image-viewer-rotated")
        navigate("Text & QR", "QR code 1")
        val resultDeadline = SystemClock.elapsedRealtime() + 12000
        while ((find(firstPayload, exact = true) == null || find(secondPayload, exact = true) == null) &&
            SystemClock.elapsedRealtime() < resultDeadline) {
            if (android.os.Build.VERSION.SDK_INT >= 33) uiAutomation.clearCache()
            SystemClock.sleep(40)
        }
        check(find(firstPayload, exact = true) != null) { "First exact QR payload missing after viewer scan" }
        check(find(secondPayload, exact = true) != null) { "Second exact QR payload missing after viewer scan" }
        val ocr = find("Hello local world")?.text?.toString()
        check(ocr?.trim() == "Hello local world") { "QR codes leaked into OCR output: $ocr" }
        saveVisibleScreen("image-viewer-results")

        val remaining = mutableSetOf(firstPayload, secondPayload)
        navigate("Copy QR code 1", "Copied")
        val clipboard = targetContext.getSystemService(android.content.ClipboardManager::class.java)
        val firstCopy = clipboard.primaryClip?.getItemAt(0)?.coerceToText(targetContext)?.toString()
            ?: error("Clipboard did not receive QR code 1")
        check(firstCopy in remaining) { "QR copy changed exact payload: $firstCopy" }
        remaining.remove(firstCopy)
        navigate("Copy QR code 2", "Copied")
        val secondCopy = clipboard.primaryClip?.getItemAt(0)?.coerceToText(targetContext)?.toString()
            ?: error("Clipboard did not receive QR code 2")
        check(secondCopy in remaining) { "Second QR copy changed exact payload: $secondCopy" }
        remaining.remove(secondCopy)
        check(remaining.isEmpty())
        navigate("Copy Recognized text", "Copied")
        val textCopy = clipboard.primaryClip?.getItemAt(0)?.coerceToText(targetContext)?.toString()
        check(textCopy == ocr) { "Recognized text copy was not exact" }
        navigate("Done", "Text & QR")

        val blank = android.graphics.Bitmap.createBitmap(520, 360, android.graphics.Bitmap.Config.ARGB_8888)
        blank.eraseColor(android.graphics.Color.WHITE)
        val blankFile = java.io.File(targetContext.cacheDir, "viewer-blank.png")
        blankFile.outputStream().use { check(blank.compress(android.graphics.Bitmap.CompressFormat.PNG, 100, it)) }
        blank.recycle()
        runOnMainSync {
            activity.setContent { TelegramTheme { Surface(Modifier.fillMaxSize()) { PrivateImageViewer(blankFile) {} } } }
        }
        waitForIdleSync()
        fun click(label: String) {
            val deadline = SystemClock.elapsedRealtime() + 8000
            fun clickable(): AccessibilityNodeInfo? {
                var node = find(label, exact = true) ?: find(label)
                while (node?.isClickable == false) node = node.parent
                return node
            }
            var node = clickable()
            while ((node == null || !node.isEnabled) && SystemClock.elapsedRealtime() < deadline) {
                if (android.os.Build.VERSION.SDK_INT >= 33) uiAutomation.clearCache()
                SystemClock.sleep(40)
                node = clickable()
            }
            check(node?.isEnabled == true && node.performAction(AccessibilityNodeInfo.ACTION_CLICK)) { "Could not click enabled $label" }
        }
        click("Text & QR")
        val noMatchDeadline = SystemClock.elapsedRealtime() + 16000
        while (find("No text or QR code found.") == null && find("Couldn’t read this image. Try again.") == null &&
            SystemClock.elapsedRealtime() < noMatchDeadline) {
            if (android.os.Build.VERSION.SDK_INT >= 33) uiAutomation.clearCache()
            SystemClock.sleep(50)
        }
        val noMatch = find("No text or QR code found.") != null
        val scanFailure = find("Couldn’t read this image. Try again.") != null
        if (!noMatch && !scanFailure) {
            val labels = mutableListOf<String>()
            fun collect(node: AccessibilityNodeInfo?) {
                node ?: return
                node.text?.toString()?.let { labels += it }
                node.contentDescription?.toString()?.let { labels += it }
                for (i in 0 until node.childCount) collect(node.getChild(i))
            }
            collect(uiAutomation.rootInActiveWindow)
            runCatching { saveVisibleScreen("image-viewer-no-match-debug") }
            error("Neither no-match nor retry error appeared; labels=$labels")
        }
        saveVisibleScreen("image-viewer-no-match")
        if (scanFailure) {
            check(find("Retry") != null) { "Scan error has no retry action" }
        }

        val broken = java.io.File(targetContext.cacheDir, "viewer-broken.png").apply { writeText("not an image") }
        runOnMainSync {
            activity.setContent { TelegramTheme { Surface(Modifier.fillMaxSize()) { PrivateImageViewer(broken) {} } } }
        }
        waitForIdleSync()
        val errorDeadline = SystemClock.elapsedRealtime() + 5000
        while (find("Unable to open this image.") == null && SystemClock.elapsedRealtime() < errorDeadline) {
            if (android.os.Build.VERSION.SDK_INT >= 33) uiAutomation.clearCache()
            SystemClock.sleep(40)
        }
        check(find("Unable to open this image.") != null) { "Unreadable image error state missing" }
        saveVisibleScreen("image-viewer-error")
    }

    override fun onStart() {
        if (bluetoothVideoOnly) {
            val result = runCatching {
                check(Settings.Global.getInt(targetContext.contentResolver, Settings.Global.AIRPLANE_MODE_ON) == 1)
                runBluetoothCodecTest()
            }
            finish(if (result.isSuccess) Activity.RESULT_OK else Activity.RESULT_CANCELED, Bundle().apply {
                putString("stream", result.getOrNull() ?: result.exceptionOrNull()?.stackTraceToString())
            })
            return
        }
        val result = runCatching {
            check(Settings.Global.getInt(targetContext.contentResolver, Settings.Global.AIRPLANE_MODE_ON) == 1)
            targetContext.getSharedPreferences("appearance", 0).edit().clear().apply()
            val activity = startActivitySync(Intent(targetContext, MainActivity::class.java)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) as MainActivity
            screen = activity
            runOnMainSync {
                activity.window.addFlags(android.view.WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
            }
            if (routesOnly) {
                checkRoutePixels()
                return@runCatching
            }
            if (composerOnly) {
                runComposerProbe(activity, ::saveScreen)
                return@runCatching
            }
            if (cameraPreviewOnly) {
                checkCameraPreview(activity)
                return@runCatching
            }
            if (callVideoOnly || callGalleryOnly) {
                checkChatControls(incomingVideoOnly = !callGalleryOnly, galleryOnly = callGalleryOnly)
                return@runCatching
            }
            val started = SystemClock.elapsedRealtime()
            while (!FriendsHost.ready.value && SystemClock.elapsedRealtime() - started < 5000) SystemClock.sleep(50)
            check(FriendsHost.ready.value)
            check(FriendsHome.isolated(targetContext))
            check(FriendsHome.role(targetContext) == FriendsHome.Role.Standalone)
            check(SZFriends.role() == "standalone")
            if (wakeOnly) {
                checkMessageWake()
                return@runCatching
            }
            if (imageRecognitionOnly) {
                checkImageRecognitionViewer(activity)
                return@runCatching
            }
            if (foldersOnly) {
                checkAssistantFolders()
                return@runCatching
            }
            if (pluginsOnly) {
                checkPlugins()
                return@runCatching
            }
            if (infoOnly) {
                checkMessageInfo()
                return@runCatching
            }
            if (meshOnly) {
                checkMeshRelay()
                return@runCatching
            }
            if (searchOnly) {
                checkHistorySearch()
                return@runCatching
            }
            if (settingsOnly) {
                navigate("Settings", "My QR code")
                saveScreen("settings")
                navigate("Edit profile", "Display name")
                saveScreen("profile")
                navigate("Devices", "Rename")
                saveScreen("devices")
                navigate("Back", "Display name")
                navigate("Back", "My QR code")
                navigate("Notifications and sounds", "Background calls")
                saveScreen("alerts")
                navigate("Back", "My QR code")
                navigate("Data and storage", "Delete history")
                saveScreen("storage")
                navigate("Back", "My QR code")
                navigate("Back", "New message")
                return@runCatching
            }
            if (!notificationsOnly) verifyOfflineNative()
            if (!notificationsOnly) runVideoFilterTest()
            check(activity.window.attributes.flags and android.view.WindowManager.LayoutParams.FLAG_SECURE != 0)
            val dirs = java.util.concurrent.CompletableFuture<JSONObject>()
            SZFriends.command("dirs", JSONObject()) { data, _ -> dirs.complete(JSONObject(data!!)) }
            val config = dirs.get(5, java.util.concurrent.TimeUnit.SECONDS)
            check(!config.has("logs") && !config.has("sdk"))
            check(config.getString("base") == targetContext.noBackupFilesDir.absolutePath)
            val published = java.util.concurrent.CompletableFuture<String?>()
            SZFriends.command("publishDownload", JSONObject()) { _, error -> published.complete(error) }
            check(published.get(5, java.util.concurrent.TimeUnit.SECONDS) == "Private downloads only")

            for (command in listOf("openFile", "share", "locate")) {
                val denied = java.util.concurrent.CompletableFuture<String?>()
                SZFriends.command(command, JSONObject()) { _, error -> denied.complete(error) }
                check(denied.get(5, java.util.concurrent.TimeUnit.SECONDS) == "Files stay in this app")
            }
            val manager = targetContext.getSystemService(NotificationManager::class.java)
            val secret = "private-test-marker"
            val request = Request(secret, "message", "messages", secret, secret, secret, null, secret,
                ReplyLabels(secret, secret, secret), silent = true)
            check(Notifications.post(targetContext, request)) { "Grant notifications on the disposable emulator first" }
            SystemClock.sleep(600)
            val post = manager.activeNotifications.first { it.notification.channelId == "szchat.messages" }
            check(post.tag != secret && post.notification.group != "szchat.dialogs")
            check(post.notification.extras.toString().contains(secret))
            check(!post.notification.publicVersion.extras.toString().contains(secret))
            check(post.notification.actions.map { it.title.toString() }.containsAll(listOf("Reply", "Mark as read")))
            check(post.notification.visibility == Notification.VISIBILITY_PRIVATE)
            check(post.notification.flags and Notification.FLAG_LOCAL_ONLY != 0)
            Notifications.withdraw(targetContext, secret)
            SystemClock.sleep(350)
            check(manager.activeNotifications.none { it.tag == post.tag })
            checkIncomingNotifications(targetContext)
            if (notificationsOnly) return@runCatching
            val vault = ChatVault(targetContext, "local-test")
            val draft = Draft(secret)
            vault.write(ChatIndex().edit("contact", draft).pin("contact"))
            check(!String(vault.path.readBytes()).contains(secret))
            val restored = ChatVault(targetContext, "local-test").read()
            check(restored.drafts.getValue("contact").token == draft.token)
            check(restored.pins == listOf("contact"))
            val other = ChatVault(targetContext, "local-other")
            vault.path.copyTo(other.path, overwrite = true)
            check(runCatching { other.read() }.isFailure)
            other.path.delete()
            vault.write(ChatIndex())
            check(!vault.path.exists())

            check(find("Friends", exact = true) == null)
            val footer = FriendsHost.list.value?.optJSONObject("footer")
            val ownId = footer?.string("id_label").orEmpty()
            if (ownId.isNotBlank()) check(find(ownId, exact = true) == null)
            navigate("Add friends", "Send request")
            check(find("Their ID") != null && find("Scan ID or QR code") != null)
            check(find("Add by ID") == null && find("Your name") == null)
            navigate("Back", "Nearby")
            navigate("New message", "Add friends")
            navigate("Add friends", "Send request")
            navigate("Back", "Settings")
            navigate("Settings", "Appearance")
            navigate("Appearance", "Color theme")
            navigate("Night", "Night")
            check(Appearance(targetContext).dark)
            saveAppearance("night")
            navigate("Day", "Day")
            check(!Appearance(targetContext).dark)
            saveAppearance("day")
            navigate("Sunset", "Follow the sun in")
            saveAppearance("sunset")
            navigate("Follow the sun in", "Sunset city")
            navigate("Shenzhen", "Color theme")
            check(Appearance(targetContext).selected?.name == "Shenzhen")
            navigate("System", "System")
            navigate("Back", "Appearance")
            navigate("Back", "SZ Chat")
            navigate("Settings", "Appearance")
            navigate("Appearance", "Color theme")
            navigate("Back", "Appearance")
            navigate("Back", "SZ Chat")
            checkChatControls()
            checkNearby()
            checkRoutePixels()
            val rows = listOf(
                "Nearby, on your network" to "lan",
                "Nearby, over direct Wi-Fi" to "p2p_wifi",
                "Nearby, over Bluetooth" to "bluetooth",
                "Online, direct" to "internet",
                "Online, through the Friends relay" to "relay",
                "Not connected right now" to "offline",
            ).mapIndexed { i, (label, method) ->
                val kind = when (method) {
                    "internet", "relay" -> "online"
                    "offline" -> "offline"
                    else -> "local"
                }
                JSONObject().put("title", listOf("Lan", "Mei", "Bo", "Ada", "Alex", "Sam")[i])
                    .put("time_label", "12:30").put("subtitle", label)
                    .put("avatar", JSONObject().put("initials", "ABCDEF"[i].toString()))
                    .put("route", JSONObject().put("kind", kind).put("method", method).put("label", label)
                        .put("vpn", JSONObject().put("ours", method == "internet"))
                        .put("live_routes", org.json.JSONArray().put(JSONObject()
                            .put("method", method).put("state", "carrying"))))
            }
            runOnMainSync {
                activity.setContent {
                    TelegramTheme {
                        Surface(Modifier.fillMaxSize()) {
                            Column(Modifier.safeDrawingPadding()) {
                                Header("Alex", route = connection(rows[4].getJSONObject("route")))
                                rows.forEach { DialogRow(it) {} }
                            }
                        }
                    }
                }
            }
            waitForIdleSync()
            val deadline = SystemClock.elapsedRealtime() + 5000
            var missing: List<String>
            do {
                SystemClock.sleep(150)
                val words = mutableListOf<String>()
                fun read(node: AccessibilityNodeInfo) {
                    node.contentDescription?.let { words.add(it.toString()) }
                    for (index in 0 until node.childCount) node.getChild(index)?.let { read(it) }
                }
                uiAutomation.rootInActiveWindow?.let { read(it) }
                missing = rows.map { it.getString("subtitle") }.filter { label -> words.none { label in it } }
            } while (missing.isNotEmpty() && SystemClock.elapsedRealtime() < deadline)
            check(missing.isEmpty()) { "Route accessibility descriptions missing for $missing" }
            if (hold) SystemClock.sleep(7000)
        }
        finish(if (result.isSuccess) Activity.RESULT_OK else Activity.RESULT_CANCELED, Bundle().apply {
            putString("stream", result.exceptionOrNull()?.stackTraceToString() ?: when {
                wakeOnly -> "Message-only and shared listener transitions, group bridge and private notification bounds verified"
                foldersOnly -> "Local Assistant review, private context, folder and settings changes, persistent Undo and mixed selection verified"
                pluginsOnly -> "Plugin IPC listing, isolated app thread search and event-bound native reply UI verified"
                infoOnly -> "Private message Info, final link, hostile legacy data filtering and newest-only group read verified"
                meshOnly -> "Mesh settings, helper routing to fake links, replay and public filtering verified without Bluetooth grants"
                searchOnly -> "Group search, older and newer jumps, list selection, draft and return to latest verified"
                settingsOnly -> "Native account screens, nested device navigation and Back verified"
                notificationsOnly -> "Private message and call notification checks passed"
                routesOnly -> "LAN, direct internet and Bluetooth glyph pixels verified for carrying, idle and discovered routes"
                composerOnly -> "Composer focus, keyboard, rapid sends and delayed messages verified"
                callGalleryOnly -> "Gallery reconnect returned to call controls and Leave call ended the call"
                callVideoOnly -> "Incoming camera and screen opened in visible calls, honored Hide, and left local capture off"
                cameraPreviewOnly -> "Synthetic Camera2 preview streamed through both lenses and all four display rotations"
                else -> "Private handoffs, notifications, encrypted drafts, theme controls, navigation, Nearby request controls, group and call UI fixtures, AVC decoding, video controls and six routes, native call idle and native groups verified"
            })
        })
    }
}
