"""Text and QR codes on a picture itself: found, selected, copied, and what a code says.

photo_text.py <new installer> <helper> <folder>"""

import os
import pathlib
import subprocess
import sys

scale = sys.argv[4] if len(sys.argv) > 4 else ""
if scale:
    # Larger letters, on a screen as large as a notebook's.
    subprocess.run(["powershell", "-NoProfile", "-Command", "Set-DisplayResolution -Width 1920 -Height 1080 -Force"])
    os.environ["QT_SCALE_FACTOR"] = scale


sys.argv.insert(1, sys.argv[1])
source = pathlib.Path(__file__).with_name("translate.py").read_text(encoding="utf-8")
exec(compile(source[source.index("import os"):source.index('@step("menu")')], "translate.py", "exec"))
import qrcode
from PIL import ImageDraw, ImageFont

# Windows' files for reading Chinese, on this test machine only.
subprocess.run(["powershell", "-NoProfile", "-Command", "Get-WindowsCapability -Online -Name 'Language.OCR*' | ? { $_.Name -match 'zh-CN|en-US' } | % { $_.Name + ' ' + $_.State; if ($_.State -ne 'Installed') { Add-WindowsCapability -Online -Name $_.Name } }"])
subprocess.run(["powershell", "-NoProfile", "-Command", "Add-Type -AssemblyName System.Runtime.WindowsRuntime; "
                "[Windows.Media.Ocr.OcrEngine,Windows.Foundation,ContentType=WindowsRuntime]::AvailableRecognizerLanguages | % { 'RESULT Windows reads ' + $_.LanguageTag }"])


def clipboard():
    return subprocess.run(["powershell", "-NoProfile", "-Command", "Get-Clipboard -Raw"], capture_output=True, text=True, encoding="utf-8", errors="replace").stdout.strip()


def picture(name, words, code=None, turned=False, font="arial.ttf", tilt=0):
    image = Image.new("RGB", (1400, 900), "white")
    draw = ImageDraw.Draw(image)
    for n, line in enumerate(words):
        draw.text((80, 80 + n * 90), line, fill="black", font=ImageFont.truetype(font, 56))
    if code:
        image.paste(qrcode.make(code).convert("RGB").resize((400, 400)), (900, 450))
    if tilt:
        image = image.rotate(tilt, fillcolor="white")
    path = work / name
    exif = Image.Exif()
    if turned:  # as a phone held upright saves it
        image = image.rotate(90, expand=True)
        exif[274] = 6
    image.save(path, exif=exif, quality=92)
    return path


def look(path):
    bo.ask("send_files", conversation_id=chat, client_token=secrets.token_hex(16), files=[{"path": str(path), "display_name": path.name}])
    time.sleep(8)
    edge = screen.window().element_info.rectangle.left
    found = [w for w in parts(control_type="Button") if w.is_visible() and w.element_info.rectangle.left > edge + 330 * float(scale or 1) and (w.element_info.name or "").startswith("Picture ") and w.element_info.rectangle.height() > 40]
    say("pictures:", [(w.element_info.name, str(w.element_info.rectangle)) for w in found])
    shot(path.stem + "-chat")
    [w for w in found if path.name in (w.element_info.name or "")][-1].click_input()
    time.sleep(2)
    say("window:", [w.window_text() for w in screen.windows()])
    say("button:", [w.element_info.name for w in there("scanImage")])
    click("scanImage")
    time.sleep(6)
    say("says:", [w.element_info.name for w in there("scanStatus")])
    shot(path.stem)
    keyboard.send_keys("^a")
    time.sleep(0.5)
    shot(path.stem + "-selected")
    subprocess.run(["powershell", "-NoProfile", "-Command", "Set-Clipboard -Value none"])
    keyboard.send_keys("^c")
    time.sleep(1)
    say("copied:", repr(clipboard()))


@step("dragging")
def _():
    look(picture("sign.jpg", ["Meet at the harbour at ten", "Bring water and a hat"]))
    view = there("photoView")[0].element_info.rectangle
    by = min(view.width() / 1400, view.height() / 900, float(scale or 1))
    at = lambda x, y: (int(view.mid_point().x + x * by), int(view.mid_point().y + y * by))
    for what, begin, end in (("part of a line", (-612, -336), (-290, -336)), ("both lines", (-612, -336), (-90, -248))):
        screen.mouse.press("left", at(*begin))
        for n in range(1, 11):
            screen.mouse.move(at(begin[0] + (end[0] - begin[0]) * n / 10, begin[1] + (end[1] - begin[1]) * n / 10))
            time.sleep(0.05)
        screen.mouse.release("left", at(*end))
        time.sleep(0.5)
        shot("dragged-" + what.replace(" ", "-"))
        subprocess.run(["powershell", "-NoProfile", "-Command", "Set-Clipboard -Value none"])
        keyboard.send_keys("^c")
        time.sleep(1)
        say(what, "copied:", repr(clipboard()))
    screen.mouse.double_click("left", at(-300, -336))
    time.sleep(0.5)
    subprocess.run(["powershell", "-NoProfile", "-Command", "Set-Clipboard -Value none"])
    keyboard.send_keys("^c")
    time.sleep(1)
    say("a double click copied:", repr(clipboard()))
    keyboard.send_keys("{ESC}")


@step("after a pause")
def _():
    time.sleep(150)
    look(picture("later.jpg", ["The last bus goes at eleven"]))


bo.stop()
say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
