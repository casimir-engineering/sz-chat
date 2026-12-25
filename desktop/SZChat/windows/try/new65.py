"""What came with 65: muting for a time, colored search words, and names with
signs that a font doesn't have.

new65.py <published installer> <new installer> <helper> <folder>"""

import base64
import hashlib
import json
import pathlib

here = pathlib.Path(__file__)
source = here.with_name("agent.py").read_text(encoding="utf-8")
source = source[:source.index('def speak(asked)')].replace(
    """source[:source.index('@step("menu")')]""", """source[:source.index('@step("menu")')].replace('Peer(helper, work, "bo")', 'Peer(helper, work, "bo", ["files.auto"])')""").replace(
    'place.replace(old, "            data = json.dumps(speak(asked)).encode()\\n")',
    'place.replace(old, "            data = json.dumps(speak(asked)).encode()\\n").replace("send_response(200)", "send_response(mood.get(\'status\', 200))")')
assert "mood.get" in source
exec(compile(source, str(here.with_name("agent.py")), "exec"))

def write(text):
    """Bo writes."""
    bo.ask("send_message", conversation_id=chat, client_token=secrets.token_hex(16), text=text)


def rows():
    edge = screen.window().element_info.rectangle.left
    return [w.element_info.name for w in parts(control_type="Button") if w.is_visible() and 0 <= w.element_info.rectangle.left - edge < 60 and w.element_info.rectangle.width() > 200]


def menu_of(name):
    edge = screen.window().element_info.rectangle.left
    row = [w for w in parts(control_type="Button") if name in (w.element_info.name or "") and w.is_visible() and 0 <= w.element_info.rectangle.left - edge < 60 and w.element_info.rectangle.width() > 200][0]
    row.click_input(button="right", coords=(90, 20))
    time.sleep(1)


@step("muted for a time")
def _():
    menu_of("Bo Lindgren")
    click(text="Mute", kind="MenuItem")
    time.sleep(0.8)
    shot("mute")
    say("choices:", [w.element_info.name for w in parts(control_type="MenuItem") if w.is_visible()])
    click(text="For 1 hour", kind="MenuItem")
    time.sleep(1.5)
    click(text="contact info") if [n for n in names() if "contact info" in n] else None
    time.sleep(1.5)
    say("info page:", [n for n in names() if "uted" in n])
    shot("muted")
    keyboard.send_keys("{ESC}")
    time.sleep(1)
    screen.window().close()
    time.sleep(9)
    write("Nobody hears this")
    time.sleep(6)
    say("notifications while muted:", [n for n in screen.notices() if "Nobody" in n])
    start()


@step("searched words")
def _():
    screen.chat("Bo Lindgren")
    write("The harbour is quiet, the harbour master sleeps")
    time.sleep(2)
    click(text="Search this chat")
    time.sleep(0.8)
    typed("harbour")
    time.sleep(2)
    shot("search")
    keyboard.send_keys("{ENTER}")
    time.sleep(1)
    shot("search-found")
    keyboard.send_keys("{ESC}")
    time.sleep(1)


@step("names with signs a font does not have")
def _():
    for number, name in enumerate(("Mira \uf8ff", "Theo \U0001fac8", "Ines \ue415")):
        bo.ask("set_name", name=name)
        time.sleep(5)
        say(ascii(name), ascii(rows()))
        shot(f"name-{number}")


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
