"""Compile the same Friends iOS sources as Tauri and Telegram's own bubble renderer."""
import licenses
import re
import shutil
import subprocess
from pathlib import Path

out = Path("Generated")
out.mkdir(exist_ok=True)
plugin = Path("../../stack/apps/pdf/portable/friends/tauri/ios/Sources")
shutil.copyfile(plugin.parents[2] / "service/identity/wordlist/friends-id-words-v1.txt", out / "friends-id-words-v1.txt")
# The licences of what the library is built from: their texts have to come with every copy of the app.
thanks = (plugin.parents[2] / "ACKNOWLEDGEMENTS.txt").read_text().rstrip("\n")
(out / "ACKNOWLEDGEMENTS.txt").write_text(licenses.GAP.join([thanks, *licenses.entries()[0]]) + "\n")
subprocess.run(["xcrun", "swift", "icon.swift"], check=True)
cases = []
for source in sorted(plugin.glob("*.swift")):
    code = source.read_text().replace("import Tauri\n", "").replace("import SwiftRs\n", "")
    if source.name == "NetworkDiscovery.swift":
        assert "DirectTCPPath" in code and "connection.currentPath?.remoteEndpoint" in code
        assert "directTcp: path.tcp" in code and "directTcp: path?.tcp" in code
    elif source.name == "DirectWifi.swift":
        # The library rests more while the app isn't in front, and must know it.
        said = '"lowPower": ProcessInfo.processInfo.isLowPowerModeEnabled,'
        assert code.count(said) == 1 and '"background"' not in code
        code = code.replace(said, said + ' "background": AppPlace.background,')
        tunnels = "    let tunnels = own.filter"
        assert code.count(tunnels) == 1 and '"charging"' not in code
        code = code.replace(tunnels, "    out.merge(AppPlace.power) { $1 }\n" + tunnels)
    elif source.name == "Notifications.swift":
        # Replace the plugin's preview and deep-link behavior only in this native client.
        start = code.index("    let info = response.notification.request.content.userInfo")
        end = code.index("    completionHandler()", start) + len("    completionHandler()")
        code = code[:start] + """    DispatchQueue.main.async { PrivateNotifications.shared.respond(response, completion: completionHandler) }
""" + code[end:]
        # The app shows its own notifications while it is open, never the host's as well.
        shown = "    completionHandler([.banner, .list, .sound])"
        assert code.count(shown) == 1
        code = code.replace(shown, """    completionHandler(PrivateNotifications.isAnnouncement(notification) ? [] : [.banner, .list, .sound])""")
        # Keep notification authorization private. The upstream simulator
        # harness logs both the prompt and the user's decision to the console.
        start = code.index("  @objc public func notifyAsk")
        end = code.index("  @objc public func notifyBackground", start)
        code = code[:start] + """  @objc public func notifyAsk(_ invoke: Invoke) throws {
    UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound, .badge]) { _, _ in
      FriendsNotifications.shared.report()
    }
    invoke.resolve(["done": true])
  }

""" + code[end:]
        cases.extend(['case "notifyPost": try PrivateNotifications.shared.post(invoke)',
                      'case "notifyWithdraw": try PrivateNotifications.shared.withdraw(invoke)'])
    for name, throws in re.findall(r'@objc public func (\w+)\(_ invoke: Invoke\)( throws)?', code):
        if name in {"pickFiles", "share", "openUrl"}:
            continue
        cases.append(f'case "{name}": {"try " if throws else ""}self.{name}(invoke)')
    (out / source.name).write_text(code)
assert any("keychainRead" in case for case in cases)
(out / "Commands.swift").write_text("""
extension FriendsPlugin {
    func dispatch(_ command: String, _ invoke: Invoke) throws {
        switch command {
""" + "\n".join("        " + case for case in cases) + """
        default: invoke.reject("Unknown Friends command")
        }
    }
}
""")
source = Path("../submodules/TelegramPresentationData/Sources/ChatMessageBubbleImages.swift")
code = source.read_text()
start = code.index("public enum MessageBubbleImageNeighbors")
end = code.index("func mediaBubbleCornerImage")
renderer = code.index("public func messageBubbleImage", code.index("public func messageBubbleArguments"))
stop = code.index("public enum MessageBubbleActionButtonPosition")
blob = Path("../submodules/AudioBlob/Sources/BlobView.swift").read_text()
shape = blob[blob.index("    func blob(pointsCount"):blob.index("    override func layout()",blob.index("    func blob(pointsCount"))]
curve = blob[blob.index("private extension UIBezierPath"):]
(out / "TelegramBlob.swift").write_text("import UIKit\n\nenum TelegramBlob {\n" + shape.replace("    func blob","    static func blob",1).rstrip()
                                          + "\n}\n\n" + curve.replace("private extension","extension",1))
(out / "TelegramBubble.swift").write_text("import UIKit\n" + code[start:end] + code[renderer:stop])
