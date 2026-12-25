"""Typing Chinese with Windows' own Pinyin keyboard around styled words. Only for a computer that is thrown away afterwards.

pinyin.py <published installer> <new installer> <helper> <folder>"""

import pathlib
import subprocess
import sys

here = pathlib.Path(__file__)


def shell(script):
    done = subprocess.run(["powershell", "-NoProfile", "-Command", script], capture_output=True, text=True, errors="replace")
    print("RESULT", script[:60], "->", (done.stdout + done.stderr).strip()[-700:], flush=True)


shell("Get-WindowsCapability -Online | Where-Object Name -like 'Language.Basic*zh-CN*' | Add-WindowsCapability -Online | Out-String")
shell("$l = New-WinUserLanguageList en-US; $l.Add('zh-Hans-CN'); Set-WinUserLanguageList $l -Force; (Get-WinUserLanguageList | ForEach-Object { $_.LanguageTag + ' ' + $_.InputMethodTips }) -join ', '")
shell("Set-WinDefaultInputMethodOverride -InputTip '0804:{81D4E9C9-1D3B-41BC-9E6C-4B40BF79E35E}{FA550B04-5AD7-411F-A5AC-CA038EC515D7}'")
source = here.with_name("agent.py").read_text(encoding="utf-8")
source = source[:source.index('def speak(asked)')]
exec(compile(source, str(here.with_name("agent.py")), "exec"))


def field():
    return value("composer")


def keys(text):
    """One real key after the other, as a keyboard sends them: composed letters need that."""
    import win32api
    for letter in text:
        code = {" ": 0x20, "\b": 0x08}.get(letter) or ord(letter.upper())
        win32api.keybd_event(code, 0, 0, 0)
        win32api.keybd_event(code, 0, 2, 0)
        time.sleep(0.08)


@step("the keyboard writes Chinese")
def _():
    screen.chat("Bo Lindgren")
    click("composer")
    time.sleep(1)
    keyboard.send_keys("{VK_LWIN down}{SPACE}{VK_LWIN up}")  # the next keyboard, as a person switches it
    time.sleep(4)
    shot("switched")
    import win32api, win32gui, win32process
    say("keyboard:", hex(win32api.GetKeyboardLayout(win32process.GetWindowThreadProcessId(win32gui.GetForegroundWindow())[0]) & 0xffffffff))
    keys("nihao")
    time.sleep(1.5)
    shot("composing")
    say("while composing:", repr(field()))
    keys(" ")
    time.sleep(1)
    shot("composed")
    say("after the space:", repr(field()))
    keyboard.send_keys("^a{DEL}")


@step("around a bold word")
def _():
    import win32api
    for name, text, steps in (("before", "**big** x", 0), ("inside its start", "**big** x", 2), ("in the middle", "**big** x", 4), ("at its end", "**big** x", 5),
                              ("right behind", "**big** x", 7), ("behind code", "`run`", 5), ("at the very end", "**big** x", 9)):
        click("composer")
        keyboard.send_keys("^a{DEL}")
        paste(text)
        keyboard.send_keys("^{HOME}" + "{RIGHT}" * steps)
        time.sleep(0.3)
        keys("nihao")
        time.sleep(0.8)
        during = field()
        shot("around-" + name.replace(" ", "-"))
        keys(" ")
        time.sleep(0.8)
        got = field()
        want = text[:steps] + "你好" + text[steps:]
        keys("\b")
        time.sleep(0.4)
        say(name, "good" if got == want else "BAD", repr(got), "while composing:", repr(during), "one deleted:", repr(field()))
    keyboard.send_keys("^a{DEL}")


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
