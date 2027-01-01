"""Compare the preview's transfer controls in a disposable Windows installer upgrade."""

import argparse
import contextlib
from dataclasses import dataclass, replace
import hashlib
import os
import pathlib
import sqlite3
import subprocess
import sys
import time
import winreg
from _ctypes import COMError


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


PAINT = (210, 61, 169)
UI_FLAGS = ("chats", "connector", "search", "filtered", "row", "heading", "other_window", "startup")


@dataclass(frozen=True)
class StickerCase:
    title: str
    seed: str
    seed_id: str
    event_id: str
    media_id: str

    def persisted(self, profile):
        return read_row(
            profile, "SELECT count(DISTINCT event) FROM szp_items WHERE event IN (?, ?)",
            (self.seed_id, self.event_id),
        ) == (2,)

    def state(self, profile):
        # A successful read returns an empty string before the first request.
        # The read_row error sentinel must never count as an idle transfer.
        return read_row(
            profile, "SELECT coalesce((SELECT state FROM szp_media WHERE media=? AND part='original'), '')",
            (self.media_id,),
        )


def select_chat(screen, title):
    from pywinauto import mouse

    def target():
        row = None
        for widget in screen.parts():
            info = widget.element_info
            try:
                if not widget.is_visible():
                    continue
                identifier = (info.automation_id or "").split(".")[-1]
                name = info.name or ""
                bounds = info.rectangle
                if identifier == "title" and name == title and bounds.width() > 0:
                    return bounds, True
                if info.control_type == "Button" and name.startswith(title + ",") and bounds.width() >= 100:
                    row = bounds
            except (COMError, KeyError):
                continue
        return (row, False) if row else None

    row, selected = until(target, "Synthetic chat row or selected heading", 30)
    if not selected:
        mouse.click(coords=(row.left + 70, (row.top + row.bottom) // 2))


def find_retained_chat(screen, title, stages, flags):
    from pywinauto import Desktop, keyboard, mouse

    def surface():
        controls = {}
        for widget in screen.parts():
            info = widget.element_info
            try:
                if not widget.is_visible() or info.rectangle.width() <= 0:
                    continue
                identifier = (info.automation_id or "").split(".")[-1]
                name = info.name or ""
                kind = info.control_type
                if kind == "TabItem" and name == "Chats":
                    controls["chats"] = widget
                if kind == "TabItem" and (name == "Example Chat" or name.startswith("Example Chat,")):
                    controls["connector"] = widget
                if identifier == "search" and kind == "Edit":
                    controls["search"] = widget
                if identifier == "allMessages":
                    controls["filtered"] = widget
                if kind == "Button" and name.startswith(title + ",") and info.rectangle.width() >= 100:
                    controls["row"] = widget
                if identifier == "title" and name == title:
                    controls["heading"] = widget
                if name in ("Starting…", "Reconnecting…"):
                    controls["startup"] = widget
            except (COMError, KeyError):
                continue
        flags.update(controls.keys())
        return controls

    window = screen.window()
    try:
        windows = Desktop(backend="uia").windows(process=window.element_info.process_id)
        if any(item.handle != window.handle and item.is_visible() for item in windows):
            flags.add("other_window")
    except (COMError, KeyError):
        pass
    controls = surface()
    if "heading" in controls:
        return

    # An ordinary linked chat is hidden in the unfiltered Chats view. Global
    # chat search includes it, so there is no need to pair the connector again.
    stages[0] = "C13"
    if "chats" in controls:
        controls["chats"].click_input()
    stages[0] = "C14"
    ui(screen.press, "search", kind="Edit", seconds=20)
    flags.add("search")
    keyboard.send_keys("^a")
    screen.typed(title)

    stages[0] = "C09"
    row = until(lambda: surface().get("row"), "Retained chat matching the search", 30)
    bounds = row.element_info.rectangle
    mouse.click(coords=(bounds.left + 70, (bounds.top + bounds.bottom) // 2))


def prepare(scope, screen, profile, work, build, stages):
    from PIL import Image

    stage = "B" if build == 103 else "A"
    stages[0] = stage + "01"
    title = f"Synthetic preview controls {build}"
    thread = f"preview-controls-{build}"
    seed = f"Synthetic chat ready {build}"
    path = work / f"trial-preview-{build}.png"
    message = f"preview-{build}"
    Image.new("RGB", (360, 240), PAINT).save(path)
    media = replace(scope["Media"].of(path, sticker=True), on_tap=True)
    assert media.preview
    app = scope["Connector"].open(work / "demo")
    media_id = app._media(thread, message, media)["id"]
    app.thread(thread, title=title, can_reply=True, features=("photo",))
    seed_id = app.publish(thread, "seed", thread=title, sender="Synthetic sender", can_reply=True, text=seed,
                          history=True, message_timestamp_ms=int(time.time() * 1000))
    stages[0] = stage + "02"
    if build == 103:
        ui(screen.chat, title)
    else:
        ui(screen.window).set_focus()
        select_chat(screen, title)
        ui(screen.find, "title", text=title, seconds=15)
    ui(screen.find, text=seed, seconds=30)
    ui(screen.window).set_focus()
    # History omits inline preview bytes. Send the sticker into the focused chat.
    stages[0] = stage + "03"
    event_id = app.publish(thread, message, thread=title, sender="Synthetic sender", can_reply=True, media=media,
                           message_timestamp_ms=int(time.time() * 1000))
    case = StickerCase(title, seed, seed_id, event_id, media_id)
    if build == 104:
        until(lambda: case.persisted(profile), "Candidate fixture stored before upgrade", 30)
    return case


def exercise(case, screen, profile, work, build, stages, *, prepare_only=False):
    from PIL import ImageGrab
    from pywinauto import mouse

    stage = "A" if prepare_only else "B" if build == 103 else "C"

    def state():
        return case.state(profile)

    def picture():
        for widget in screen.parts(control_type="Button"):
            info = widget.element_info
            try:
                identifier = (info.automation_id or "").split(".")[-1]
                if identifier == "messagePicture" and info.name == "Sticker" and widget.is_visible():
                    rect = info.rectangle
                    if rect.width() >= 80 and rect.height() >= 55:
                        return rect
            except (COMError, KeyError):
                continue
        return None

    def points(rect):
        center = ((rect.left + rect.right) // 2, (rect.top + rect.bottom) // 2)
        # The fixture is 160 logical pixels wide. The large corner disc's
        # center is 24 logical pixels from either edge.
        inset = round(rect.width() * 24 / 160)
        return center, (rect.right - inset, rect.bottom - inset)

    def sample(point, radius):
        x, y = point
        return ImageGrab.grab(bbox=(x - radius, y - radius, x + radius + 1, y + radius + 1)).convert("RGB")

    def visible_preview(point):
        return all(max(abs(a - b) for a, b in zip(pixel, PAINT)) <= 18 for pixel in sample(point, 2).getdata())

    def light_glyph(patch):
        return any(min(pixel) > 222 for pixel in patch.getdata())

    stages[0] = stage + "04"
    rect = until(picture, f"{build}: visible sticker button", 20)
    # Wait for the inline picture by sampling away from either possible control.
    center, _ = points(rect)
    preview_point = ((rect.left + center[0]) // 2, center[1])
    until(lambda: visible_preview(preview_point), f"{build}: visible inline preview", 20)
    stages[0] = stage + "05"
    assert state() == ("",), f"{build}: original was not confirmed idle before click"
    if prepare_only:
        return
    waiting_sign = sample(center, 6)
    mouse.click(coords=center)
    until(lambda: state() == ("wanted",), f"{build}: original fetch requested", 15)

    # The helper commits the request before Qt paints the next snapshot. Wait
    # for the expected busy rendering before exercising its input target.
    def busy_picture():
        fresh = picture()
        if fresh is None:
            return None
        middle, corner = points(fresh)
        if build == 103:
            sign = sample(middle, 6)
            ready = sign.tobytes() != waiting_sign.tobytes() and light_glyph(sign) and visible_preview(corner)
        else:
            ready = visible_preview(middle) and light_glyph(sample(corner, 6))
        return fresh if ready else None

    stages[0] = stage + "06"
    rect = until(busy_picture, f"{build}: busy Cancel position", 15)
    center, corner = points(rect)
    ImageGrab.grab(bbox=(rect.left, rect.top, rect.right, rect.bottom)).save(work / f"busy-{build}.png")
    stages[0] = stage + "07"
    mouse.click(coords=center)
    if build == 104:
        # A center click must neither cancel nor hide the corner's target.
        deadline = time.monotonic() + 1.5
        while time.monotonic() < deadline:
            assert state() == ("wanted",), "104: center click cancelled the original"
            time.sleep(0.15)
        assert busy_picture(), "104: corner Cancel vanished after center click"
        stages[0] = "C08"
        mouse.click(coords=corner)
    until(lambda: state() == ("",), f"{build}: Cancel cleared the original request", 15)
    print(f"{build}: inline preview visible, Cancel confirmed at {'center' if build == 103 else 'corner'}", flush=True)


def trial(args, stages, ui_flags):
    state_dir = pathlib.Path(os.environ["LOCALAPPDATA"]) / "SZChat"
    profile = state_dir / "Friends" / "friends.sqlite"
    exe = pathlib.Path(os.environ["LOCALAPPDATA"]) / "Programs" / "SZ Chat" / "SZ Chat.exe"
    assert os.name == "nt" and os.getenv("GITHUB_ACTIONS") == "true"
    assert not state_dir.exists() and not exe.parent.exists() and not args.work.exists()
    assert not os.getenv("SZFRIENDS_STATE_DIR")
    assert sha256(args.old) == "6001ee6c99ce69068bee40006b5ed6036aa009e66663c6e56a905480a7795e04"
    assert sha256(args.new) == args.candidate_sha256.lower()
    assert args.helper.is_file()
    stages[0] = "P02"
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
        stages[0] = "P03"
        subprocess.run([str(args.old), *flags], check=True, timeout=300)
        assert installed_build(exe) == 103
        stages[0] = "P04"
        subprocess.Popen([str(exe)], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        ui(screen.click, "addFriends", seconds=60)
        original = until(identity, "Windows 103 identity", 90)
        stages[0] = "P05"
        scope = connect_fixture(args.trial_dir, args.helper, args.work)
        baseline = prepare(scope, screen, profile, args.work, 103, stages)
        exercise(baseline, screen, profile, args.work, 103, stages)
        candidate = prepare(scope, screen, profile, args.work, 104, stages)
        assert candidate.seed_id != baseline.seed_id and candidate.event_id != baseline.event_id
        assert candidate.media_id != baseline.media_id
        exercise(candidate, screen, profile, args.work, 104, stages, prepare_only=True)

        stages[0] = "P06"
        setup = subprocess.Popen([str(args.new), *flags, "/UPDATE=1"])
        subprocess.run([str(exe), "--quit"], timeout=60)
        assert setup.wait(timeout=300) == 0
        assert installed_build(exe) == 104
        assert sha256(args.helper) == sha256(exe.parent / "szchat-helper.exe")
        stages[0] = "P07"
        ui(screen.window, 60)
        assert until(identity, "Windows 104 identity") == original
        print("Existing profile retained after 103 → 104 upgrade", flush=True)
        stages[0] = "C01"
        until(lambda: candidate.persisted(profile), "Candidate fixture retained after upgrade", 20)
        assert candidate.state(profile) == ("",)
        stages[0] = "C02"
        ui(screen.window).set_focus()
        find_retained_chat(screen, candidate.title, stages, ui_flags)
        stages[0] = "C10"
        ui(screen.find, "title", text=candidate.title, seconds=20)
        ui_flags.add("heading")
        stages[0] = "C11"
        ui(screen.find, text=candidate.seed, seconds=30)
        stages[0] = "C12"
        ui(screen.window).set_focus()
        exercise(candidate, screen, profile, args.work, 104, stages)
        stages[0] = "P08"
    finally:
        if setup is not None and setup.poll() is None:
            setup.terminate()
            setup.wait(timeout=15)
        if exe.is_file():
            subprocess.run([str(exe), "--quit"], timeout=60)
        close_fixture(scope)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("old", "new", "helper", "work", "trial_dir"):
        parser.add_argument(name, type=lambda value: pathlib.Path(value).resolve())
    parser.add_argument("--candidate-sha256", required=True)
    parser.add_argument("--failure-code", required=True, type=pathlib.Path)
    args = parser.parse_args()
    stages = ["P01"]
    ui_flags = set()
    try:
        trial(args, stages, ui_flags)
    except Exception:
        seen = "".join("1" if flag in ui_flags else "0" for flag in UI_FLAGS)
        args.failure_code.write_text(stages[0] + ":" + seen, encoding="ascii")
        raise


if __name__ == "__main__":
    main()
