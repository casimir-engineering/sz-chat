"""Typing into a notification's reply field: SZ Chat's and another program's, in turn.

toast.py <installer> <helper> <folder>"""

import os
import pathlib
import secrets
import subprocess
import sys
import time

import win32api
import win32gui
import win32process
from pywinauto import keyboard

import screen
from peer import Peer
from screen import click, find, shot

home = pathlib.Path(os.environ["LOCALAPPDATA"]) / "Programs" / "SZ Chat"
names = {}


def front():
    window = win32gui.GetForegroundWindow()
    owner = win32process.GetWindowThreadProcessId(window)[1] if window else 0
    if owner not in names:
        names[owner] = subprocess.run(["powershell", "-NoProfile", "-Command", f"(Get-Process -Id {owner}).Name"], capture_output=True, text=True).stdout.strip()
    return f"{names[owner]}/{win32gui.GetWindowText(window) if window else 'none'}"


def answer(who, text, word):
    """Clicks into the field of the notification and types. Up to three times, as a person would."""
    toast = screen.toast(text)
    field = toast.descendants(control_type="Edit")[0]
    took = 0
    for attempt in range(1, 4):
        before = front()
        field.click_input()
        seen = []
        for _ in range(5):
            time.sleep(0.2)
            seen.append(front())
        focus = field.has_keyboard_focus()
        screen.typed(word)
        until = time.monotonic() + 6
        while word not in (field.get_value() or "") and time.monotonic() < until:
            time.sleep(0.2)
        if word in (field.get_value() or ""):
            took = attempt
            break
        held = [k for k in (0x10, 0x11, 0x12, 0x5B, 0x5C) if win32api.GetAsyncKeyState(k) & 0x8000]
        print(f"  {who}, click {attempt}: nothing typed. In front before {before}, then {list(dict.fromkeys(seen))}, "
              f"field has the keyboard: {focus}, keys held: {held}", flush=True)
        shot(f"nothing-{who}")
    return toast, took


def another(text="Milk or sugar?", then="$n.Show($t)"):
    script = """[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null
[Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom, ContentType = WindowsRuntime] | Out-Null
$x = New-Object Windows.Data.Xml.Dom.XmlDocument
$x.LoadXml('<toast><visual><binding template="ToastGeneric"><text>Another program</text><text>Milk or sugar?</text></binding></visual><actions><input id="t" type="text" placeHolderContent="Reply"/><action content="Send" arguments="x" hint-inputId="t"/></actions><audio silent="true"/></toast>')
$id = '{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\\WindowsPowerShell\\v1.0\\powershell.exe'
$n = [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier($id)
$t = New-Object Windows.UI.Notifications.ToastNotification $x
""".replace("Milk or sugar?", text) + then
    subprocess.run(["powershell", "-NoProfile", "-Command", script])


def press(toast, name):
    next(b for b in toast.descendants(control_type="Button") if (b.element_info.name or "").startswith(name)).click_input()


def probe(when):
    """Whether another program's notification takes what is typed."""
    from _ctypes import COMError
    took = 0
    try:
        another()
        toast = screen.toast("Milk or sugar?")
        field = toast.descendants(control_type="Edit")[0]
        for attempt in (1, 2):
            field.click_input()
            time.sleep(1)
            screen.typed("Milk")
            time.sleep(0.6)
            if "Milk" in (field.get_value() or ""):
                took = attempt
                break
        press(toast, "Send" if took else "Move this notification")
        time.sleep(2)
        print(f"RESULT {when}: another program's notification took it: {bool(took)}", flush=True)
    except (COMError, TimeoutError, StopIteration, IndexError) as error:
        print(f"RESULT {when}: another program's notification: {type(error).__name__}", flush=True)
    # A pointer that stays there keeps the next notification on the screen.
    win32api.SetCursorPos((520, 20))
    time.sleep(1)
    return bool(took)


def alone():
    """Only another program's notification, again and again, on a computer without SZ Chat."""
    from _ctypes import COMError
    for turn in range(1, 31):
        text = f"Milk or sugar {turn}?"
        try:
            another(text)
            toast, took = answer("another", text, "Milk")
            press(toast, "Send" if took else "Move this notification")
            print(f"RESULT {turn}: took it at click {took or 'none'}", flush=True)
        except (COMError, TimeoutError, StopIteration, IndexError) as error:
            shot(f"none-{turn}")
            print(f"RESULT {turn}: {type(error).__name__}", flush=True)
        time.sleep(3)


def main():
    new, helper, work = (pathlib.Path(a).resolve() for a in sys.argv[1:4])
    print("installed", subprocess.run([str(new), "/VERYSILENT", "/SUPPRESSMSGBOXES"]).returncode, flush=True)
    subprocess.Popen([str(home / "SZ Chat.exe")])
    screen.window(60)
    time.sleep(12)
    bo = Peer(helper, work, "bo")
    bo.ask("set_name", name="Bo Lindgren")
    box = bo.sub("list")
    click("addFriends")
    click("friendsId")
    subprocess.run(["powershell", "-NoProfile", "-Command", "Set-Clipboard -Value $env:CLIP"], env=dict(os.environ, CLIP=bo.friends_id()), check=True)
    keyboard.send_keys("^v{ENTER}")
    asking = lambda d: [r for r in d.get("rows", []) + d.get("requests", []) for a in r.get("actions", []) if a.get("action") == "accept_request"]
    chat = asking(bo.wait(box, asking, 120))[0]["conversation_id"]
    bo.ask("accept_request", conversation_id=chat)
    view = bo.ask("open_conversation", conversation_id=chat)["subscription"]
    time.sleep(5)
    click("closeAdd")
    for turn in range(1, 7):
        if screen.windows():
            screen.window().close()
        time.sleep(9)
        bo.ask("send_message", conversation_id=chat, client_token=secrets.token_hex(16), text=f"Tea or coffee {turn}?")
        toast, own = answer("ours", f"Tea or coffee {turn}?", f"Tea{turn}")
        arrived = None
        if own:
            press(toast, "Send")
            try:
                bo.wait(view, lambda d: f"Tea{turn}" in str(d), 40)
                arrived = True
            except TimeoutError:
                arrived = False
        else:
            press(toast, "Move this notification")
        time.sleep(3)
        another()
        toast, other = answer("another", "Milk or sugar?", "Milk")
        press(toast, "Send" if other else "Move this notification")
        time.sleep(3)
        print(f"RESULT {turn}: ours took it at click {own or 'none'}, Bo got it: {arrived}; another program's took it at click {other or 'none'}", flush=True)
        if turn % 2:  # and with the window opened in between, as a person does
            subprocess.Popen([str(home / "SZ Chat.exe")])
            screen.window(30)
            time.sleep(2)
    bo.stop()


if __name__ == "__main__":
    alone() if sys.argv[1] == "alone" else probe(sys.argv[2]) if sys.argv[1] == "probe" else main()
