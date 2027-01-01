"""Compare the preview's transfer controls in a disposable Windows installer upgrade."""

import argparse
import contextlib
from dataclasses import replace
import hashlib
import os
import pathlib
import sqlite3
import subprocess
import sys
import time
import winreg


def until(check, label, timeout=60):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if result := check():
            return result
        time.sleep(0.25)
    raise TimeoutError(label)


def sha256(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def ui(action, *args, **kwargs):
    with open(os.devnull, "w") as silent, contextlib.redirect_stdout(silent):
        return action(*args, **kwargs)


def read_row(profile, sql, args=()):
    try:
        with contextlib.closing(sqlite3.connect(profile.as_uri() + "?mode=ro", uri=True, timeout=1)) as db:
            return db.execute(sql, args).fetchone()
    except sqlite3.OperationalError:
        return None


def quiet_preferences():
    app_key = r"Software\Shenzhen\SZ Chat"
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, app_key):
            raise RuntimeError("Existing SZ Chat app preferences")
    except FileNotFoundError:
        pass
    with winreg.CreateKey(winreg.HKEY_CURRENT_USER, app_key + r"\alerts") as alerts:
        for setting in ("enabled", "sound", "calls"):
            winreg.SetValueEx(alerts, setting, 0, winreg.REG_SZ, "false")


def connect_fixture(trial_dir, helper, work):
    # Use the same connector setup and QR pairing as the signed 102 → 103 test.
    script = trial_dir / "linked.py"
    source = script.read_text(encoding="utf-8")
    previous_argv = sys.argv
    scope = {"__file__": str(script)}
    try:
        sys.argv = [str(script), str(helper), str(work)]
        ui(exec, compile(source[:source.index('app = Connector.open(work / "demo")')], str(script), "exec"), scope)
        if scope["running"].code(scope["shown"]["id"])["state"] != "connected":
            raise RuntimeError("Synthetic connector did not pair")
    except BaseException:
        close_fixture(scope)
        raise
    finally:
        sys.argv = previous_argv
    return scope


def close_fixture(scope):
    if "running" in scope:
        scope["running"].close()
    if "server" in scope:
        scope["server"].server_close()


def installed_build(exe):
    result = subprocess.run(
        ["powershell", "-NoProfile", "-NonInteractive", "-Command",
         "(Get-Item -LiteralPath $env:SZCHAT_TRIAL_EXE).VersionInfo.FilePrivatePart"],
        env=dict(os.environ, SZCHAT_TRIAL_EXE=str(exe)), check=True, capture_output=True, text=True, timeout=15,
    )
    return int(result.stdout.strip())


def exercise(scope, screen, profile, work, build):
    from PIL import Image, ImageGrab
    from pywinauto import mouse

    title = "Synthetic preview controls"
    thread = "preview-controls"
    file_name = f"trial-preview-{build}.png"
    message = f"preview-{build}"
    path = work / file_name
    paint = (210, 61, 169)
    Image.new("RGB", (360, 240), paint).save(path)
    media = replace(scope["Media"].of(path), on_tap=True)
    assert media.preview
    app = scope["Connector"].open(work / "demo")
    media_id = app._media(thread, message, media)["id"]
    app.thread(thread, title=title)
    # Hold the original by leaving the fetch request pending. The published preview is inline.
    app.publish(thread, message, thread=title, sender="Synthetic sender", media=media,
                history=True, message_timestamp_ms=int(time.time() * 1000))

    def state():
        return read_row(profile, "SELECT state FROM szp_media WHERE media=? AND part='original'", (media_id,))

    def picture():
        return ui(screen.find, text=f"Picture {file_name}", kind="Button").element_info.rectangle

    def points(rect):
        center = ((rect.left + rect.right) // 2, (rect.top + rect.bottom) // 2)
        # Test a large default-scale photo. The 38 px corner disc is inset 5 px.
        # Relative placement tolerates the desktop's logical-to-physical scale.
        inset = max(6, round(rect.width() * 0.09))
        return center, (rect.right - inset, rect.bottom - inset)

    def sample(point, radius):
        x, y = point
        return ImageGrab.grab(bbox=(x - radius, y - radius, x + radius + 1, y + radius + 1)).convert("RGB")

    def visible_preview(point):
        return all(max(abs(a - b) for a, b in zip(pixel, paint)) <= 18 for pixel in sample(point, 2).getdata())

    def light_glyph(patch):
        return any(min(pixel) > 222 for pixel in patch.getdata())

    ui(screen.chat, title)
    ui(screen.window).set_focus()
    rect = picture()
    center, _ = points(rect)
    # Wait for the inline picture by sampling away from either possible control.
    preview_point = ((rect.left + center[0]) // 2, center[1])
    until(lambda: visible_preview(preview_point), f"{build}: visible inline preview", 20)
    assert state() in (None, ("",)), f"{build}: original requested before click"
    waiting_sign = sample(center, 6)
    mouse.click(coords=center)
    until(lambda: state() == ("wanted",), f"{build}: original fetch requested", 15)

    # The helper commits the request before Qt paints the next snapshot. Wait
    # for the expected busy rendering before exercising its input target.
    def busy_picture():
        fresh = picture()
        middle, corner = points(fresh)
        if build == 103:
            sign = sample(middle, 6)
            ready = sign.tobytes() != waiting_sign.tobytes() and light_glyph(sign) and visible_preview(corner)
        else:
            ready = visible_preview(middle) and light_glyph(sample(corner, 6))
        return fresh if ready else None

    rect = until(busy_picture, f"{build}: busy Cancel position", 15)
    center, corner = points(rect)
    ImageGrab.grab(bbox=(rect.left, rect.top, rect.right, rect.bottom)).save(work / f"busy-{build}.png")
    mouse.click(coords=center)
    if build == 104:
        # A center click must neither cancel nor hide the corner's target.
        deadline = time.monotonic() + 1.5
        while time.monotonic() < deadline:
            assert state() == ("wanted",), "104: center click cancelled the original"
            time.sleep(0.15)
        assert busy_picture(), "104: corner Cancel vanished after center click"
        mouse.click(coords=corner)
    until(lambda: state() == ("",), f"{build}: Cancel cleared the original request", 15)
    print(f"{build}: inline preview visible, Cancel confirmed at {'center' if build == 103 else 'corner'}", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("old", "new", "helper", "work", "trial_dir"):
        parser.add_argument(name, type=lambda value: pathlib.Path(value).resolve())
    parser.add_argument("--candidate-sha256", required=True)
    args = parser.parse_args()

    state_dir = pathlib.Path(os.environ["LOCALAPPDATA"]) / "SZChat"
    profile = state_dir / "Friends" / "friends.sqlite"
    exe = pathlib.Path(os.environ["LOCALAPPDATA"]) / "Programs" / "SZ Chat" / "SZ Chat.exe"
    assert os.name == "nt" and os.getenv("GITHUB_ACTIONS") == "true"
    assert not state_dir.exists() and not exe.parent.exists() and not args.work.exists()
    assert not os.getenv("SZFRIENDS_STATE_DIR")
    assert sha256(args.old) == "6001ee6c99ce69068bee40006b5ed6036aa009e66663c6e56a905480a7795e04"
    assert sha256(args.new) == args.candidate_sha256.lower()
    assert args.helper.is_file()
    quiet_preferences()

    args.work.mkdir(parents=True)
    os.chdir(args.work)
    sys.dont_write_bytecode = True
    sys.path.insert(0, str(args.trial_dir))
    import screen

    def identity():
        row = read_row(profile, "SELECT friends_id FROM profile WHERE friends_id_state > 0")
        return row and row[0]

    flags = ["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"]
    scope = {}
    setup = None
    try:
        subprocess.run([str(args.old), *flags], check=True, timeout=300)
        assert installed_build(exe) == 103
        subprocess.Popen([str(exe)], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        ui(screen.click, "addFriends", seconds=60)
        original = until(identity, "Windows 103 identity", 90)
        scope = connect_fixture(args.trial_dir, args.helper, args.work)
        exercise(scope, screen, profile, args.work, 103)

        setup = subprocess.Popen([str(args.new), *flags, "/UPDATE=1"])
        subprocess.run([str(exe), "--quit"], timeout=60)
        assert setup.wait(timeout=300) == 0
        assert installed_build(exe) == 104
        assert sha256(args.helper) == sha256(exe.parent / "szchat-helper.exe")
        ui(screen.window, 60)
        assert until(identity, "Windows 104 identity") == original
        print("Existing profile retained after 103 → 104 upgrade", flush=True)
        exercise(scope, screen, profile, args.work, 104)
    finally:
        if setup is not None and setup.poll() is None:
            setup.terminate()
            setup.wait(timeout=15)
        if exe.is_file():
            subprocess.run([str(exe), "--quit"], timeout=60)
        close_fixture(scope)


if __name__ == "__main__":
    main()
