#!/usr/bin/env python3
"""Run a lower-to-higher updater test on a fresh, isolated ARM64 Android emulator."""

import argparse
import base64
import json
import os
import queue
from pathlib import Path
import re
import shlex
import shutil
import threading
import socket
import subprocess
import sys
import tempfile
import time
from xml.etree import ElementTree

APP = "app.shenzhen.messenger.updatertest"
ACTIVITY = APP + "/org.telegram.friends.MainActivity"
PLATFORM = "android-arm64"
LATEST = "/casimir-engineering/sz-chat/releases/latest/download/"
APK_ASSET = "SZChat-android-arm64.apk"
MANIFEST_ASSET = "SZChat-android-arm64.json"
DAILY_JOB = 87124
INSTALLERS = {"com.google.android.packageinstaller", "com.android.packageinstaller"}
UPDATES = Path(__file__).resolve().parents[3] / "updates"


def require(condition, problem):
    if not condition:
        raise AssertionError(problem)


def wait_for(condition, description, timeout=35):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        value = condition()
        if value or isinstance(value, ElementTree.Element):
            return value
        time.sleep(.35)
    raise AssertionError("Timed out waiting for " + description)


def run(*command, check=True, env=None, timeout=45, input=None):
    proc = subprocess.run(command, check=False, capture_output=True, text=True,
                          env=env, timeout=timeout, input=input)
    if check and proc.returncode:
        raise RuntimeError(f"{shlex.join(map(str, command))}: {proc.stdout}{proc.stderr}")
    return proc.stdout.strip()


def free_port(port):
    with socket.socket() as sock:
        sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        try:
            sock.bind(("127.0.0.1", port))
        except OSError:
            return False
    return True


class Phone:
    def __init__(self, args):
        self.args = args
        self.adb = args.sdk / "platform-tools/adb"
        self.serial = f"emulator-{args.console_port}"
        self.name = f"szupdater_api{args.api}_{args.console_port}"
        self.env = os.environ.copy()
        self.env.pop("ADB_SERVER_SOCKET", None)
        self.env.pop("ANDROID_ADB_SERVER_ADDRESS", None)
        self.env.update(ANDROID_ADB_SERVER_PORT=str(args.adb_port), ADB_LIBUSB="0",
                        ANDROID_HOME=str(args.sdk), ANDROID_AVD_HOME=str(args.avd_dir))
        self.process = None

    def command(self, *args, **kwargs):
        return run(self.adb, "-P", str(self.args.adb_port), "-s", self.serial,
                   *args, env=self.env, **kwargs)

    def shell(self, *args, **kwargs):
        # ADB passes one command line to the guest shell.
        return self.command("shell", shlex.join([str(arg) for arg in args]), **kwargs)

    def boot(self):
        args = self.args
        if args.verify_running:
            self.name = args.verify_running
        else:
            require(free_port(args.console_port) and free_port(args.console_port + 1),
                    "The requested emulator console/ADB pair is already in use")
            image = f"system-images/android-{args.api}/google_apis/arm64-v8a"
            require((args.sdk / image / "system.img").is_file(), f"Missing SDK image {image}")
            if free_port(args.adb_port):
                run(self.adb, "-P", str(args.adb_port), "--one-device",
                    "szupdater-no-usb-device", "start-server", env=self.env)
            avd = args.avd_dir / (self.name + ".avd")
            avd.mkdir()
            (args.avd_dir / (self.name + ".ini")).write_text(
                f"avd.ini.encoding=UTF-8\npath={avd}\ntarget=android-{args.api}\n")
            width, height, density = (1600, 2560, 320) if args.tablet else (1080, 2400, 440)
            (avd / "config.ini").write_text(
                "avd.ini.encoding=UTF-8\nPlayStore.enabled=no\nabi.type=arm64-v8a\n"
                "hw.cpu.arch=arm64\nhw.cpu.ncore=4\nhw.ramSize=3072\nhw.keyboard=yes\n"
                f"hw.lcd.width={width}\nhw.lcd.height={height}\nhw.lcd.density={density}\n"
                f"image.sysdir.1={image}/\ntag.id=google_apis\n"
                f"tag.display=Google APIs\ntarget=android-{args.api}\n")
            with (args.avd_dir / "emulator.log").open("w") as log:
                self.process = subprocess.Popen([
                    str(args.sdk / "emulator/emulator"), "-avd", self.name, "-ports",
                    f"{args.console_port},{args.console_port + 1}", "-no-window",
                    "-no-audio", "-no-metrics", "-no-snapshot", "-no-boot-anim", "-gpu",
                    "swiftshader_indirect", "-wifi-user-mode-options", "restrict=on,ipv6=off",
                    "-network-user-mode-options", "restrict=on,ipv6=off", "-verbose",
                ], env=self.env, stdout=log, stderr=subprocess.STDOUT)
        wait_for(lambda: self.command("get-state", check=False) == "device",
                 "private ADB transport", 120)
        actual = self.command("emu", "avd", "name").splitlines()[0]
        require(actual == self.name, f"Unexpected AVD {actual}")
        network_log = (args.avd_dir / "emulator.log").read_text(errors="replace")
        require(all(option in network_log for option in (
            "user,id=mynet,restrict=on,ipv6=off",
            "user,id=virtio-wifi,restrict=on,ipv6=off",
            "-no-audio",
        )), "QEMU did not confirm both isolated interfaces and audio disabled")
        wait_for(lambda: self.shell("getprop", "sys.boot_completed") == "1",
                 "Android to boot", 180)
        require(self.shell("getprop", "ro.kernel.qemu") == "1", "Device is not an emulator")
        require(self.shell("getprop", "ro.build.version.sdk") == str(args.api),
                f"Expected Android API {args.api}")
        self.shell("wm", "dismiss-keyguard")
        self.shell("settings", "put", "system", "screen_off_timeout", "900000")
        require(not self.shell("pm", "path", APP, check=False), "QA APK is already installed")

    def close(self):
        if self.process and self.process.poll() is None:
            self.process.terminate()
            self.process.wait(timeout=30)

    def version(self):
        info = self.shell("dumpsys", "package", APP)
        version = re.search(r"\bversionCode=(\d+)", info)
        return int(version.group(1)) if version else None

    def screen(self):
        self.shell("uiautomator", "dump", "/data/local/tmp/sz-updater-ui.xml")
        xml = self.shell("cat", "/data/local/tmp/sz-updater-ui.xml")
        return ElementTree.fromstring(xml)

    def has_text(self, label):
        return next((node for node in self.screen().iter("node")
                     if node.get("text") == label or node.get("content-desc") == label), None)

    def tap(self, label):
        node = wait_for(lambda: self.has_text(label), repr(label))
        left, top, right, bottom = map(int, re.findall(r"\d+", node.attrib["bounds"]))
        self.shell("input", "tap", (left + right) // 2, (top + bottom) // 2)

    def start(self):
        output = self.shell("am", "start", "-W", "-n", ACTIVITY)
        require("Status: ok" in output, output)
        wait_for(lambda: self.has_text("App updates"), "App updates screen")

    def focus(self):
        output = self.shell("dumpsys", "window")
        match = re.search(r"mCurrentFocus=Window\{[^}]*\s(\S+)\}", output)
        return match.group(1) if match else None

    def home(self):
        self.shell("input", "keyevent", "KEYCODE_HOME")
        return wait_for(lambda: (focus if (focus := self.focus()) and APP not in focus else None),
                        "Home focus")

    def check_scheduled(self):
        result = self.shell("cmd", "jobscheduler", "run", "-f", "-u", 0, APP, DAILY_JOB)
        require("Running job" in result, result)

    def push_release(self, build):
        result = self.shell("am", "broadcast", "-n", APP + "/org.telegram.friends.TestUpdateHint",
                            "--ei", "build", build)
        require("Broadcast completed" in result, result)

    def preference(self, element, name):
        prefs = self.shell("run-as", APP, "cat", "shared_prefs/updates.xml", check=False)
        if not prefs:
            return None
        entry = ElementTree.fromstring(prefs).find(f"./{element}[@name='{name}']")
        return entry.get("value") if entry is not None else None

    def checked(self):
        return int(self.preference("long", "checked") or 0)

    def process_id(self):
        return self.shell("pidof", APP, check=False)

    def cached(self, build):
        return self.shell("run-as", APP, "sha256sum",
                          f"files/updates/{build}.apk", check=False).split()[:1]

    def assert_quiet(self, previous_focus, start_at, channel):
        require(self.focus() == previous_focus, "An update interrupted Home")
        events = self.command("logcat", "-b", "events", "-d", "-T", start_at,
                              "-s", "wm_create_activity", "wm_resume_activity",
                              "wm_set_resumed_activity")
        disruptions = [line for line in events.splitlines()
                       if APP in line or "packageinstaller" in line.lower()]
        require(not disruptions, f"Activity started in background: {disruptions}")
        dump = self.shell("dumpsys", "notification", "--noredact")
        require(not re.search(r"(?m)m(?:Sound|Vibrate)NotificationKey=.*" + re.escape(APP), dump),
                "Android played or vibrated an update notification")
        if channel:
            records = re.findall(r"(?ms)^\s*NotificationRecord\([^\n]*" + re.escape(APP)
                                 + r".*?(?=^\s*NotificationRecord\(|\Z)", dump)
            record = next((record for record in records if f"mId='{channel}'" in record), "")
            require(record, f"Missing posted notification on {channel}")
            require(re.search(r"mImportance=[012]\b[^\n]*mSound=null[^\n]*mVibrationEnabled=false",
                              record), "Update notification channel isn't silent and low importance")
            require(re.search(r"(?m)^\s*fullscreenIntent=null\s*$", record)
                    and "headsUpContentView=null" in record,
                    "Update notification requested full-screen or heads-up presentation")

    def installer_focused(self):
        return (self.focus() or "").split("/", 1)[0] in INSTALLERS

    def launch_installed(self):
        if self.installer_focused():
            self.tap("Open")
            wait_for(lambda: self.has_text("App updates"), "installed app launched by Android")
        else:
            self.start()

    def confirm_if_requested(self):
        deadline = time.monotonic() + 25
        while time.monotonic() < deadline:
            if self.installer_focused():
                for label in ("Update", "Install"):
                    if self.has_text(label) is not None:
                        self.tap(label)
                        return "Android confirmation"
            if self.version() == self.args.higher_build:
                return "in-app install action"
            time.sleep(.4)
        raise AssertionError("Android didn't install or offer confirmation")


class Fixture:
    def __init__(self, args, directory):
        self.args = args
        self.directory = directory
        self.root = directory / "feed"
        self.selector = self.root / "latest-tag"
        self.low = self.root / f"qa-{args.lower_build}"
        self.valid = self.root / f"qa-{args.higher_build}"
        self.invalid = self.root / "qa-negative"
        self.requests = queue.Queue()
        self.cut_transfer = threading.Event()

        sys.path.insert(0, str(UPDATES))
        from github_emulator import GitHubHandler, GitHubServer

        fixture = self

        class Handler(GitHubHandler):
            def log_request(self, code="-", size="-"):
                fixture.requests.put((self.path, code))

            def send_artifact(self, stream, size, platform, filename, head_only):
                if not head_only and filename == APK_ASSET and fixture.cut_transfer.is_set():
                    fixture.cut_transfer.clear()
                    self.send_head(200, {"Content-Length": size})
                    self.wfile.write(stream.read(min(1024 * 1024, size // 2)))
                    return
                return super().send_artifact(stream, size, platform, filename, head_only)

        self.server = GitHubServer(("127.0.0.1", args.feed_port), self.root, handler=Handler)
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)

    def stage(self, directory, apk, build):
        run(sys.executable, "-B", UPDATES / "package_release.py", "--stage", directory, "--key",
            self.args.key, "--platform", PLATFORM, "--build", str(build),
            "--version", "QA", "--artifact", apk, "--notes", "Updater emulator test")

    def __enter__(self):
        args = self.args
        self.root.mkdir()
        self.stage(self.low, args.lower, args.lower_build)
        self.select(self.low)
        self.stage(self.valid, args.higher, args.higher_build)
        self.higher_manifest = (self.valid / MANIFEST_ASSET).read_bytes()
        if not args.skip_negative:
            self.invalid.mkdir()
            self.wrong_version = self.directory / "wrong-version"
            self.stage(self.wrong_version, args.lower, args.higher_build)
            self.wrong_signer = self.directory / "wrong-signer"
            self.stage(self.wrong_signer, self.resign(), args.higher_build)
        self.thread.start()
        return self

    def __exit__(self, *_):
        self.server.shutdown()
        self.server.server_close()
        self.thread.join()

    def resign(self):
        args = self.args
        signer = sorted((args.sdk / "build-tools").glob("*/apksigner"))[-1]
        homebrew_keytool = Path("/opt/homebrew/opt/openjdk@17/bin/keytool")
        if "JAVA_HOME" in os.environ:
            keytool = Path(os.environ["JAVA_HOME"]) / "bin/keytool"
        else:
            keytool = homebrew_keytool if homebrew_keytool.is_file() else shutil.which("keytool")
        require(keytool, "Set JAVA_HOME to generate the disposable alternate APK signer")
        keystore = self.directory / "alternate.p12"
        apk = self.directory / "alternate.apk"
        run(keytool, "-genkeypair", "-storetype", "PKCS12", "-keystore", keystore,
            "-storepass", "test-pass", "-keypass", "test-pass", "-alias", "alternate",
            "-keyalg", "EC", "-groupname", "secp256r1", "-validity", "3",
            "-dname", "CN=SZ Chat Updater QA")
        signer_env = os.environ.copy()
        if Path(keytool).is_absolute():
            signer_env.setdefault("JAVA_HOME", str(Path(keytool).resolve().parent.parent))
        run(signer, "sign", "--ks", keystore, "--ks-pass", "pass:test-pass",
            "--out", apk, args.higher, env=signer_env)
        return apk

    def select(self, release):
        pending = self.selector.with_suffix(".tmp")
        pending.write_text(release.name + "\n")
        pending.replace(self.selector)

    def inject_failure(self, variant, envelope, corrupt=False):
        target = self.invalid / APK_ASSET
        pending = target.with_suffix(".tmp")
        shutil.copyfile(variant / APK_ASSET, pending)
        if corrupt:
            with pending.open("r+b") as artifact:
                first = artifact.read(1)[0]
                artifact.seek(0)
                artifact.write(bytes([first ^ 1]))
        pending.replace(target)
        (self.invalid / MANIFEST_ASSET).write_bytes(envelope)
        self.select(self.invalid)

    def reset_requests(self):
        while not self.requests.empty():
            self.requests.get_nowait()

    def request(self, name, status=200):
        deadline = time.monotonic() + 30
        while time.monotonic() < deadline:
            try:
                path, response = self.requests.get(timeout=1)
                if response == status and path.partition("?")[0].endswith("/" + name):
                    return path.partition("?")[0]
            except queue.Empty:
                pass
        raise AssertionError(f"No device request for {name} returned HTTP {status}")

    def pinned_apk_request(self, status):
        tagged_path = LATEST.replace("/latest/download/", f"/download/{self.valid.name}/")
        redirect = self.request(APK_ASSET, status=302)
        require(redirect == tagged_path + APK_ASSET, f"APK request wasn't pinned to release tag: {redirect}")
        cdn = self.request(APK_ASSET, status=status)
        require(cdn == f"/_github_asset/{self.valid.name}/{APK_ASSET}", f"Unexpected APK URL: {cdn}")

    def cases(self):
        invalid = json.loads(self.higher_manifest)
        signature = bytearray(base64.b64decode(invalid["signature"]))
        signature[-1] ^= 1
        invalid["signature"] = base64.b64encode(signature).decode()
        yield "corrupt manifest signature", self.valid, json.dumps(invalid).encode(), False, False
        yield "corrupt APK digest", self.valid, self.higher_manifest, True, True
        for label, variant in (("different APK signer", self.wrong_signer),
                               ("wrong APK version", self.wrong_version)):
            yield label, variant, (variant / MANIFEST_ASSET).read_bytes(), False, True


def result(message):
    print("PASS " + message, flush=True)


def verify(phone, fixture):
    args = phone.args
    phone.command("reverse", f"tcp:{args.guest_feed_port}", f"tcp:{args.feed_port}")
    print(phone.command("install", args.lower, timeout=180), flush=True)
    def launch_baseline():
        phone.shell("pm", "grant", APP, "android.permission.POST_NOTIFICATIONS")
        phone.shell("appops", "set", APP, "REQUEST_INSTALL_PACKAGES", "allow")
        require(phone.version() == args.lower_build, "The baseline APK has the wrong versionCode")
        phone.start()
        wait_for(lambda: phone.has_text(f"Build {args.lower_build}") is not None, "baseline build UI")
        phone.tap("Check for updates")
        wait_for(lambda: phone.has_text("Up to date") is not None, "same build ignored")

    launch_baseline()
    result(f"baseline build {args.lower_build} launched and ignored the same release")

    for label, variant, envelope, corrupt, downloads in (() if args.skip_negative else fixture.cases()):
        fixture.reset_requests()
        fixture.inject_failure(variant, envelope, corrupt=corrupt)
        phone.tap("Check for updates")
        fixture.request(MANIFEST_ASSET)
        if downloads:
            fixture.request(APK_ASSET)
        wait_for(lambda: phone.has_text("Couldn’t verify update") is not None, label)
        require(not phone.cached(args.higher_build), f"{label} reached the verified cache")
        require(phone.version() == args.lower_build, f"{label} changed the installed package")
        result(label + " rejected before install")
        # Each bad fixture uses the same synthetic version. Keep the app's persisted
        # anti-rollback behavior intact by isolating these independent releases.
        fixture.select(fixture.low)
        require(phone.shell("pm", "clear", APP) == "Success", "Couldn't reset isolated case data")
        launch_baseline()

    marker = f"persistent-updater-fixture-{time.time_ns()}"
    phone.shell("run-as", APP, "sh", "-c", f"mkdir -p files && echo {marker} > files/qa-profile")
    if args.interrupt_transfer:
        phone.tap("Auto-download")
        wait_for(lambda: phone.preference("boolean", "auto") == "false", "auto-download off")
    before = phone.checked()
    focus = phone.home()
    phone.check_scheduled()
    wait_for(lambda: phone.checked() > before, "periodic check in the background")
    require(phone.focus() == focus, "Scheduled check interrupted Home")
    result("24-hour job ran in the background against the installed release")

    timestamp = phone.shell("date", "+%m-%d %H:%M:%S.%3N")
    fixture.reset_requests()
    fixture.select(fixture.valid)
    if args.trigger == "scheduled":
        phone.check_scheduled()
    else:
        phone.push_release(args.higher_build)
    fixture.request(MANIFEST_ASSET, status=302)
    fixture.request(MANIFEST_ASSET, status=302)
    fixture.request(MANIFEST_ASSET)
    result("GitHub latest manifest followed both release asset redirects")
    if args.interrupt_transfer:
        phone.start()
        wait_for(lambda: phone.has_text("Update available") is not None, "available update")
        with fixture.requests.mutex:
            apk_requested = any(path.endswith("/" + APK_ASSET) for path, _ in fixture.requests.queue)
        require(not apk_requested, "Automatic APK request while auto-download is disabled")
        require(not phone.cached(args.higher_build), "Automatic APK cache while disabled")
        result("auto-download off withheld APK until the user tapped Download update")
        fixture.cut_transfer.set()
        phone.tap("Download update")
        fixture.pinned_apk_request(200)
        wait_for(lambda: phone.has_text("Download paused") is not None, "interrupted response")
        part = phone.shell("run-as", APP, "stat", "-c", "%s", f"files/updates/{args.higher_build}.part")
        require(0 < int(part) <= 1024 * 1024, f"Unexpected size of interrupted download: {part}")
        original_pid = phone.process_id()
        require(original_pid, "The interrupted download process has already exited")
        fixture.reset_requests()
        phone.shell("am", "force-stop", APP)
        wait_for(lambda: not phone.process_id(), "the interrupted download process to stop")
        phone.start()
        require(phone.process_id() and phone.process_id() != original_pid,
                "Relaunch did not create a fresh app process")
        fixture.pinned_apk_request(206)
        require(phone.preference("boolean", "auto") == "false",
                "Resuming an approved manual download enabled automatic downloads")
        result("approved manual download resumed via HTTP 206 after restart without a second tap")
        result("resuming a manual download preserved the auto-download opt-out")
    else:
        fixture.pinned_apk_request(200)
    result("APK fetched from the release tag selected by the signed manifest request")
    payload = json.loads(base64.b64decode(json.loads(fixture.higher_manifest)["payload"]))
    wait_for(lambda: phone.cached(args.higher_build) == [payload["sha256"]],
             "verified update cache", 100)
    wait_for(lambda: any("Update ready" in line for line in
                         phone.shell("dumpsys", "notification", "--noredact").splitlines()),
             "Update ready notification")
    require(phone.version() == args.lower_build, "The update installed without approval")
    if args.interrupt_transfer:
        result("manual resumed download produced the verified APK and Update ready notification")
    else:
        phone.assert_quiet(focus, timestamp, "app_updates")
        result(f"{args.trigger} downloaded and verified build {args.higher_build} in the background")
        result("Home remained focused and Android posted a silent Update ready notification")

    phone.start()
    phone.tap("Install update")
    confirmation = phone.confirm_if_requested()
    wait_for(lambda: phone.version() == args.higher_build, "higher installed versionCode", 90)
    phone.launch_installed()
    wait_for(lambda: phone.has_text(f"Build {args.higher_build}") is not None, "higher build UI")
    require(phone.shell("run-as", APP, "cat", "files/qa-profile") == marker,
            "In-place update lost the baseline app data")
    if args.interrupt_transfer:
        require(phone.preference("boolean", "auto") == "false",
                "Installing the upgrade reset the auto-download opt-out")
    result(f"build {args.higher_build} installed via {confirmation}, launched, and retained local app data")

    fixture.select(fixture.low)
    fixture.reset_requests()
    phone.tap("Check for updates")
    fixture.request(MANIFEST_ASSET)
    wait_for(lambda: phone.has_text("Up to date") is not None, "signed rollback ignored")
    require(phone.version() == args.higher_build and phone.has_text("Install update") is None,
            "An older release was offered")
    result("signed older release ignored after the upgrade")


def parse_args():
    parser = argparse.ArgumentParser(description=__doc__, epilog=(
        "Build two :assembleUpdaterTest APKs with increasing -PszUpdateTestBuild, "
        "the P-256 key's base64 DER public key as -PszUpdateTestKey, and "
        f"-PszUpdateTestBase=http://127.0.0.1:8086{LATEST} "
        "Copy each output APK before building the next one. Use only a disposable signing key."))
    parser.add_argument("--lower", type=Path, required=True)
    parser.add_argument("--higher", type=Path, required=True)
    parser.add_argument("--key", type=Path, required=True, help="disposable P-256 private PEM")
    parser.add_argument("--lower-build", type=int, default=1000)
    parser.add_argument("--higher-build", type=int, default=1001)
    parser.add_argument("--api", type=int, choices=(35, 36), default=35)
    parser.add_argument("--tablet", action="store_true")
    parser.add_argument("--console-port", type=int, default=5684)
    parser.add_argument("--adb-port", type=int, default=55037)
    parser.add_argument("--feed-port", type=int, default=8086, help="host fixture server port")
    parser.add_argument("--guest-feed-port", type=int, default=8086, help="loopback port embedded in the APKs")
    parser.add_argument("--skip-negative", action="store_true", help="run the upgrade and rollback checks only")
    parser.add_argument("--interrupt-transfer", action="store_true",
                        help="disable auto-download and verify a manual download resumes after restart")
    parser.add_argument("--trigger", choices=("push", "scheduled"), default="push")
    parser.add_argument("--avd-dir", type=Path, help="directory with prepared emulator files and log")
    parser.add_argument("--verify-running", help="attach only to the named disposable restricted AVD")
    parser.add_argument("--sdk", type=Path, default=Path(os.environ.get(
        "ANDROID_HOME", str(Path.home() / "Library/Android/sdk"))))
    args = parser.parse_args()
    if args.console_port % 2 or not 5554 <= args.console_port < 5686:
        parser.error("--console-port must be even and between 5554 and 5684")
    if args.adb_port <= 1024 or args.adb_port == 5037:
        parser.error("--adb-port must be an unprivileged private ADB server port")
    if args.higher_build <= args.lower_build:
        parser.error("--higher-build must exceed --lower-build")
    if args.verify_running and (not args.avd_dir or not args.verify_running.startswith("szupdater_")):
        parser.error("--verify-running requires --avd-dir and a szupdater_ AVD name")
    if not free_port(args.feed_port):
        parser.error("--feed-port must be available on host loopback")
    for path in (args.lower, args.higher, args.key):
        if not path.is_file():
            parser.error(f"File does not exist: {path}")
    return args


def main():
    args = parse_args()
    with tempfile.TemporaryDirectory(prefix="sz-updater-fixtures-") as fixture_dir:
        if args.avd_dir is None:
            args.avd_dir = Path(fixture_dir) / "avd"
            args.avd_dir.mkdir()
        phone = Phone(args)
        try:
            phone.boot()
            with Fixture(args, Path(fixture_dir)) as fixture:
                verify(phone, fixture)
        except Exception:
            if phone.command("get-state", check=False) == "device":
                print("Current focus:", phone.focus(), file=sys.stderr)
                try:
                    ui = phone.screen()
                    print("Current text:", [node.get("text") for node in ui.iter("node")
                                            if node.get("text")], file=sys.stderr)
                except (RuntimeError, ElementTree.ParseError):
                    pass
            raise
        finally:
            phone.close()


if __name__ == "__main__":
    main()
