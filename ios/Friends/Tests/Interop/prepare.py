"""Build the simulator companion. Run ./build.sh beforehand. No physical-device destination."""
import argparse, os, pathlib, shutil, tempfile, subprocess
parser = argparse.ArgumentParser()
parser.add_argument("--loopback", action="store_true")
args = parser.parse_args()
here = pathlib.Path(__file__).resolve().parent
root = here.parents[1]
out = pathlib.Path(tempfile.mkdtemp(prefix="sz-interop-"))
for folder in ["Generated","Sources","UITests"]:
    shutil.copytree(root/folder,out/folder)
for file in ["Simulator.entitlements","project.yml"]:
    (out/file).write_text((root/file).read_text().replace("app.shenzhen.messenger","app.shenzhen.messenger.interop"))
shutil.copy(here/"LocalAlerts.swift",out/"UITests")
(out/'Bridge').symlink_to(root/'Bridge')
def change(name,a,b):
    file=out/"Sources"/name
    code=file.read_text()
    assert code.count(a)==1,a
    file.write_text(code.replace(a,b))
shutil.copy(here/"SimulatedAudio.swift",out/"Sources/CallAudio.swift")
change("DirectCalls.swift","system.register(next)","// Interactive CallKit belongs to the hardware suite.")
change("Messenger.swift","core.sceneChanged(active: phase == .active)","core.sceneChanged(active: phase == .active)\n                if phase == .active { Interop.start() }")
change("CallVideo.swift","self.picture = image","self.picture = image\n                    Interop.pictures += 1")
with (out/"Sources/CallVideo.swift").open("a") as f:
    f.write("\n"+(here/"Interop.swift").read_text())
if args.loopback:
    # The simulator cannot browse an AVD's isolated virtual Wi-Fi network.
    # Resolve only the emulator's own service records via an adb loopback port.
    subprocess.run(["./bridge.sh"], cwd=root, check=True,
                   env={**os.environ, "LOCAL_ONLY":"1", "RUST_TARGET":"aarch64-apple-ios-sim"})
    radio = out / "Generated/NearbyPlugin.swift"
    radio.write_text(radio.read_text().replace("BluetoothRadio.permission", '"denied"'))
    network = out / "Generated/NetworkDiscovery.swift"
    code = network.read_text()
    start = code.index("  func register(")
    end = code.index("  /// A connection to a found", start)
    accepted = code[code.index("  private func accepted("):code.index("  func browse(")]
    code = code[:start] + (here / "Loopback.swiftpart").read_text() + accepted + code[end:]
    code = code.replace("      self.listeners.removeAll()", "      self.listeners.removeAll()\n      self.publishHosts()")
    start = code.index("  init() {", code.index("final class NetworkDiscovery"))
    end = code.index("  private func send(_ event", start)
    code = code[:start] + "  private func parameters() -> NWParameters { .tcp }\n" + code[end:]
    start = code.index("      let endpoint = self.endpoints[name]")
    end = code.index("      let connection = ", start)
    code = code[:start] + """      guard let endpoint = self.endpoints[name] else {
        self.send(NetworkEvent(kind:"opened", dial:dial))
        return
      }
""" + code[end:]
    network.write_text(code)
print(out,flush=True)
with (out/"build.log").open("w") as log:
    subprocess.run(["xcodegen","generate"],cwd=out,check=True,stdout=log)
    subprocess.run(["xcodebuild","-quiet","-project","SZMessenger.xcodeproj","-scheme","SZMessenger",
                    "-configuration","Debug","-derivedDataPath","DerivedData","-destination","generic/platform=iOS Simulator",
                    "ARCHS=arm64","CODE_SIGNING_ALLOWED=NO",
                    *(["SWIFT_ACTIVE_COMPILATION_CONDITIONS=$(inherited) LOCAL_ONLY"] if args.loopback else []),
                    "build"],cwd=out,check=True,stdout=log,stderr=subprocess.STDOUT)
