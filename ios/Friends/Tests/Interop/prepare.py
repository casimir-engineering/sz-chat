"""Build the simulator companion. Run ./build.sh beforehand. No physical-device destination."""
import pathlib, shutil, tempfile, subprocess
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
print(out,flush=True)
with (out/"build.log").open("w") as log:
    subprocess.run(["xcodegen","generate"],cwd=out,check=True,stdout=log)
    subprocess.run(["xcodebuild","-quiet","-project","SZMessenger.xcodeproj","-scheme","SZMessenger",
                    "-configuration","Debug","-derivedDataPath","DerivedData","-destination","generic/platform=iOS Simulator",
                    "ARCHS=arm64","CODE_SIGNING_ALLOWED=NO","build"],cwd=out,check=True,stdout=log,stderr=subprocess.STDOUT)
