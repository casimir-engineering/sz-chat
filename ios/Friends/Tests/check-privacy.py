"""Regression guard for the generated native dispatch table and outgoing notification boundary."""
from pathlib import Path
import plistlib
import re

source = Path("Sources/Privacy.swift").read_text()
commands = Path("Generated/Commands.swift").read_text()
notifier = Path("Generated/Notifications.swift").read_text()
info = plistlib.loads(Path("Generated/Info.plist").read_bytes())
for key in ("UIFileSharingEnabled", "LSSupportsOpeningDocumentsInPlace"):
    assert not info.get(key), key
# Only szchat:// links, which ask before anything happens (Sources/Messenger.swift).
assert [t["CFBundleURLSchemes"] for t in info["CFBundleURLTypes"]] == [["szchat"]]
for command in ("openUrl", "share", "pickFiles"):
    assert f'case "{command}"' not in commands
assert 'case "notifyPost": try PrivateNotifications.shared.post(invoke)' in commands
assert 'case "notifyWithdraw": try PrivateNotifications.shared.withdraw(invoke)' in commands
assert "UNNotificationRequest(" not in notifier
assert "UIApplication.shared.open(" not in notifier
assert 'content.title = "SZ Chat"' in source
assert 'content.body = Self.summary(post)' in source
for token in ("content.userInfo", "content.attachments", "content.threadIdentifier", "args.title", "args.body"):
    assert token not in source, token
assert 'state.join("received")' in Path("Bridge/src/lib.rs").read_text()
for swift in Path("Sources").glob("*.swift"):
    code = swift.read_text()
    if swift.name == "ImageScan.swift":
        # The only allowed clipboard access is a manual local write with an expiry.
        write = "UIPasteboard.general.setItems([item],options:[.localOnly:true,.expirationDate:Date().addingTimeInterval(60)])"
        assert code.count(write) == 1
        code = code.replace(write, "")
        assert "UTType.utf8PlainText.identifier:Data(string.utf8)" in code
        assert "view.dataDetectorTypes = []" in code and "view.textDragInteraction?.isEnabled = false" in code
        for api in ("URLSession", "UIApplication", "FileManager", "UserDefaults", "print("):
            assert api not in code, api
    if swift.name == "MessageMenu.swift":
        # Copy in a message's menu: the picture, or the words; Copy in a profile. Nothing reads the clipboard.
        for write in ("UIPasteboard.general.image = image", "UIPasteboard.general.string = messages.map(",
                      "UIPasteboard.general.string = text"):
            assert code.count(write) == 1
            code = code.replace(write, "")
        # Share in a message's menu or under a large picture: only that file or that picture.
        share = "UIActivityViewController(activityItems:[item],applicationActivities:nil)"
        assert code.count(share) == 1 and "guard PrivateMedia.directory(of:path) != nil" in code
        code = code.replace(share, "")
    if swift.name == "FriendsIDScanner.swift":
        # The person's own code, by its Share button.
        share = "ShareLink(item:picture,"
        assert code.count(share) == 1
        code = code.replace(share, "")
    if swift.name == "TabCode.swift":
        # The person's own code in a linked app, by its Share button.
        share = "ShareLink(item:Image(uiImage:code),"
        assert code.count(share) == 1
        code = code.replace(share, "")
    if swift.name == "InviteLink.swift":
        # The person's own invite link, by its Share button.
        share = "ShareLink(item:link)"
        assert code.count(share) == 1
        code = code.replace(share, "")
    if swift.name == "PastedPictures.swift":
        # Whether there is a picture to paste, for the text menu. What is in it comes from the system after Paste.
        look = "UIPasteboard.general.hasImages"
        assert code.count(look) == 1
        code = code.replace(look, "")
    # Sharing is only by the Share button of a photo or file.
    if swift.name != "Media.swift":
        assert "ShareLink(" not in code, swift
    for api in ("UIActivityViewController(", "UIPasteboard.", "UIApplication.shared.open("):
        assert api not in code, (swift, api)
client = Path("Sources/Friends.swift").read_text()
for capability in ("files.private", "notifications.focus", "notifications.ask", "szchat.notifications"):
    assert f'"{capability}"' in client
assert 'core.sceneChanged(active: seen)' in Path("Sources/Messenger.swift").read_text()
assert 'let next = sceneActive ? selected : nil' in client
assert 'call("set_focus", ["conversation_id": NSNull()]' in client
assert 'options: [.authenticationRequired, .foreground]' in source
assert info["CFBundleDisplayName"] == "SZ Chat"
assert not any(k.startswith("NSLocation") for k in info)
assert "kSecAttrAccessibleWhenUnlockedThisDeviceOnly" in Path("Sources/ConversationTools.swift").read_text()
viewer = Path("Sources/Media.swift").read_text() + Path("Sources/FilmPlayer.swift").read_text()
calls = Path("Sources/DirectCalls.swift").read_text()
assert "AVAudioPlayer(data:" in viewer
assert "AVAssetReferenceRestrictions.forbidAll" in viewer
assert "allowsExternalPlayback = false" in viewer
# The latest photos behind the paper clip. Asked for only by its button, never by itself.
assert info["NSPhotoLibraryUsageDescription"] and info["PHPhotoLibraryPreventAutomaticLimitedAccessAlert"] is True
assert "NSMicrophoneUsageDescription" in info
if "SZPushEnvironment" in info:
    assert info["SZPushEnvironment"] in ("development", "production")
    assert set(info.get("UIBackgroundModes", [])) == {"audio", "voip", "remote-notification"}
else:
    assert info.get("UIBackgroundModes") == ["audio"]
system_calls = Path("Sources/CallSystem.swift").read_text()
assert "config.includesCallsInRecents = false" in system_calls
assert "provider.reportNewIncomingCall" in system_calls
assert 'CXHandle(type:.generic,value:"SZ Chat")' in system_calls
for token in ("phone.current.name", "phone.current.hostName", ".conversation", "PKPushRegistry"):
    assert token not in system_calls
push = Path("Sources/PushWake.swift").read_text()
assert 'kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly' in push
assert 'kind: .call' in push and 'kind: .message' in push
assert "metadata.mustReport" in push
assert 'PushEnvelope.validate(payload' in push
assert 'payload.count == 2' in Path("Sources/PushEnvelope.swift").read_text()
assert 'guard saved.save() else { return nil }' in push
assert "HMAC<SHA256>.isValidAuthenticationCode" in Path("Sources/PushEnvelope.swift").read_text()
assert "if background && (!video.entireScreen || !UIApplication.shared.isProtectedDataAvailable)" in calls
assert "protectedDataWillBecomeUnavailableNotification" in calls and "video.suspend(&fields)" in calls
picker = Path("Sources/BroadcastPicker.swift").read_text()
extension = Path("Broadcast/SampleHandler.swift").read_text()
assert "RPSystemBroadcastPickerView" in picker and "button.showsMicrophoneButton = false" in picker
assert "button.preferredExtension = BroadcastWire.bundle" in picker and "sendActions(" not in picker
assert "guard sampleBufferType == .video" in extension
assert "sender.encode(image,rotation:angle,screen:true" in extension
for token in ("AVAudioSession", "audioMic", "audioApp", "AVAssetWriter", "URLSession", "UserDefaults"):
    assert token not in extension
assert "self.callID == callID" in Path("Sources/BroadcastHost.swift").read_text()
assert "AES.GCM.seal" in Path("Sources/BroadcastWire.swift").read_text()
assert "if !managed {" in Path("Sources/CallAudio.swift").read_text()
assert "AVAudioApplication.requestRecordPermission" in calls
assert "AVAudioApplication.requestRecordPermission" in Path("Sources/VoiceInput.swift").read_text()
assert "next.state != .active || next.allowed" in calls
assert "authorized?.person == next.conversation, authorized?.id == next.id" in calls
assert "AVAudioRecorder" not in Path("Sources/CallAudio.swift").read_text()
assert all(cap in Path("Sources/Friends.swift").read_text() for cap in ["calls.direct","calls.group","calls.group.media"])
assert "authorized?.group == next.group, authorized?.host == next.host" in calls
assert "GroupChat.canHost(self.core.chat,id:id)" in calls
assert "if canPublish" in Path("Sources/VideoPanel.swift").read_text()
assert "selection.current == expected" in Path("Sources/CallVideo.swift").read_text()
assert "self.decoder === decoder && self.viewing" in Path("Sources/CallVideo.swift").read_text()
assert "CISharpen" not in Path("Sources/VideoCodec.swift").read_text()
video = Path("Sources/CallVideo.swift").read_text()
panel = Path("Sources/VideoPanel.swift").read_text()
assert info.get("NSCameraUsageDescription")
assert "AVCaptureDevice.requestAccess(for:.video)" in video
assert "recorder.isMicrophoneEnabled = false" in video
assert "recorder.isCameraEnabled = false" in video
assert "if type == .video" in video
assert "guard viewing" in video
gallery = Path("Sources/GalleryPlayer.swift").read_text()
assert "self.decoder === decoder" in gallery and "tile.invalidate()" in gallery
assert "gallery.attach(to:&fields,viewing:viewing)" in video
assert "View group video" in panel
assert 'video.capabilities(&fields,sending:current.canPublish,receiving:current.canReceive)' in calls
for field in ("video_ready", "video_encoders", "video_decoders"):
    assert field in Path("Sources/VideoFrames.swift").read_text()
assert "metadataObjectTypes = [.face]" in video
assert "RequireHardwareAcceleratedVideoEncoder" in Path("Sources/VideoCodec.swift").read_text()
assert 'response.flag("video_ready") && !response.flag("reconnecting")' in video
assert "Share SZ Chat" in panel and "Stop sharing" in panel
assert '@AppStorage("screenTextPriority")' in panel and 'video.setTextPriority(enabled)' in panel
assert 'input.setTextPriority(textPriority)' in video and 'screen:true,textPriority:textPriority' in video
assert 'clean && video.viewing && phone.current.state == .active' in calls
assert 'Button { clean = false }' in calls and 'Button { clean = true }' in calls
assert '.allowsHitTesting(false).accessibilityHidden(true)' in calls
assert 'GalleryStage(video:video,player:video.player,clean:clean)' in panel
assert 'if !clean && video.viewing && !video.gallery.supported' in panel
assert "self.current.state == .active && self.current.allowed && self.canShowVideo" in calls
assert "!covered && UIApplication.shared.isProtectedDataAvailable && panel?.windowScene?.activationState == .foregroundActive" in calls
assert "if covered && video.viewing { video.resetView() }" in calls
for api in ("startRecording(", "RPSystemBroadcastPickerView", "RPBroadcastActivityViewController",
            "AVAssetWriter", "AVCaptureMovieFileOutput", "AVMediaType.audio", "FileManager.", "UserDefaults."):
    assert api not in video and api not in panel and api not in gallery, api
network = Path("Generated/NetworkDiscovery.swift").read_text()
assert network.count("directTcp: path") == 2
assert "connection.currentPath?.remoteEndpoint" in network
assert "transportProtocol is NWProtocolTCP.Options" in network
for plugin in Path("Generated").glob("*.swift"):
    if plugin.name != "NetworkDiscovery.swift":
        assert "directTcp" not in plugin.read_text(), plugin
details = Path("Sources/Route.swift").read_text().split("struct MessageInfo:", 1)[1]
sheet = Path("Sources/ConversationSheets.swift").read_text().split("struct MessageInfoSheet:", 1)[1]
for token in ('"nodes"', 'next_offset', 'node.address', 'node.name', 'More nodes', 'Previous page',
              'text("prior_route")', '["prior_route"]', '["offset"]'):
    assert token not in details and token not in sheet, token
assert 'call("message_info", request.fields, showResultMessage: false' in sheet
assert 'details = MessageInfo($0)' in sheet
bridge = Path("Bridge/src/lib.rs").read_text()
start = bridge.split('pub extern "C" fn friends_start() {', 1)[1]
assert start.index("szfriends_helper::log::disable_diagnostics();") < start.index("std::thread::spawn")
assert not re.search(r"\b(?:e?print(?:ln)?!|dbg!|stderr\(|stdout\(|log::(?:open|keep_on_phone))", bridge)
for directory in ("Sources", "Generated", "Broadcast"):
    for swift in Path(directory).rglob("*.swift"):
        assert not re.search(r"\b(?:NSLog|os_log|os_signpost|Logger|print|debugPrint|dump|fprintf)\s*\(",
                             swift.read_text()), swift
assert "requestAuthorization(options: [.alert, .sound, .badge])" in notifier
assert "FriendsNotifications.shared.report()" in notifier
network = Path("Sources/AssistantNetwork.swift").read_text()
for token in ("URLSessionConfiguration.ephemeral", "config.urlCache = nil", "config.urlCredentialStorage = nil",
              "config.httpCookieStorage = nil", "completionHandler(nil)", "http.url == request.url",
              '"https://openrouter.ai/api/v1/chat/completions"', 'first.text("finish_reason") == "stop"'):
    assert token in network, token
session = Path("Sources/AssistantSession.swift").read_text()
agent = "".join(Path("Sources", name).read_text() for name in ("AgentHands.swift", "AgentTask.swift", "AgentRights.swift")) + session
assert "send_message" not in agent and "send_group_message" not in agent
task = Path("Sources/AgentTask.swift").read_text()
assert '"data_collection":"deny","zdr":true' in task
assert "completeFileProtection" in Path("Sources/AgentRights.swift").read_text()
assert "UserDefaults" not in session and "AppStorage" not in session
assert "SecureField(" in Path("Sources/Translation.swift").read_text()
print("Privacy regression checks passed")
