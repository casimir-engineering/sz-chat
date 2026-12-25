"""What came with 65: voice messages as text with one's own key, muting for a time, colored search words, and names with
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
import imageio_ffmpeg

SAID = "The boat leaves at nine tomorrow morning."


def speak(asked):
    """What the service writes down."""
    sound = asked["input_audio"]
    spoken.append({"model": asked.get("model"), "format": sound["format"], "sound": hashlib.sha256(base64.b64decode(sound["data"])).hexdigest(),
                   "language": asked.get("language"), "provider": asked.get("provider"), "fields": sorted(asked)})
    if mood.get("status") == 400 and asked["response_format"] == "json":
        mood["status"] = 200
        return {"text": SAID}
    if mood.get("silent"):
        return {"text": "Thank you.", "language": "english", "segments": [{"no_speech_prob": 0.93, "text": "Thank you."}]}
    if mood.get("status", 200) != 200:
        return {"error": {"message": "no"}}
    return {"text": SAID, "language": "english", "duration": 3, "segments": [{"no_speech_prob": 0.02, "text": SAID}]}

def rows():
    edge = screen.window().element_info.rectangle.left
    return [w.element_info.name for w in parts(control_type="Button") if w.is_visible() and 0 <= w.element_info.rectangle.left - edge < 60 and w.element_info.rectangle.width() > 200]


def menu_of(name):
    edge = screen.window().element_info.rectangle.left
    row = [w for w in parts(control_type="Button") if name in (w.element_info.name or "") and w.is_visible() and 0 <= w.element_info.rectangle.left - edge < 60 and w.element_info.rectangle.width() > 200][0]
    row.click_input(button="right", coords=(90, 20))
    time.sleep(1)


def give(name, data):
    real = work / ("give-" + name)
    real.write_bytes(data)
    bo.ask("send_message", conversation_id=chat, client_token=secrets.token_hex(16), text="", attachments=[{"path": str(real), "display_name": name}])


def right():
    """What is written in the chat itself."""
    edge = screen.window().element_info.rectangle.left
    return [w.element_info.name for w in parts() if w.is_visible() and w.element_info.name and w.element_info.rectangle.left > edge + 345 and w.element_info.rectangle.top > 110]



def sound(name, pitch):
    path = work / name
    subprocess.run([imageio_ffmpeg.get_ffmpeg_exe(), "-v", "error", "-y", "-f", "lavfi", "-i", f"sine=frequency={pitch}:duration=3", "-c:a", "aac", "-b:a", "48k", str(path)], check=True)
    return path.read_bytes()


def last(name, seconds=15):
    """Clicks the lowest of the lines that say so."""
    until_ = time.monotonic() + seconds
    while time.monotonic() < until_:
        found = [w for w in parts() if w.is_visible() and w.element_info.name == name]
        if found:
            low = max(found, key=lambda w: w.element_info.rectangle.top)
            low.click_input()
            time.sleep(0.8)
            return
        time.sleep(0.4)
    say("not there:", name, right())
    raise TimeoutError(name)


def box():
    return [n for n in names() if "OpenRouter" in n or "voice messages" in n or n in ("Show text", "Cancel")]


@step("a voice message as text")
def _():
    stand_in()
    screen.chat("Bo Lindgren")
    data = sound("voice-1.m4a", 440)
    give("Voice-1.m4a", data)
    find(text="Show text", seconds=40)
    shot("offered")
    say("under it:", right())
    last("Show text")
    shot("question")
    say("question:", box(), "sent so far:", len(spoken))
    keyboard.send_keys("{ESC}")
    time.sleep(1)
    say("after No:", len(spoken), right()[-6:])
    last("Show text")
    yes = [w for w in parts(control_type="Button") if w.is_visible() and w.element_info.name == "Show text"]
    yes[-1].click_input()
    time.sleep(1)
    shot("key")
    say("key window:", [n for n in names() if "openrouter" in n.lower()], "sent so far:", len(spoken))
    click("pictureKey")
    typed("not-a-real-key")
    click("saveKey")
    time.sleep(4)
    say("written:", right())
    say("asked:", spoken[-1], "the same sound:", spoken[-1]["sound"] == hashlib.sha256(data).hexdigest())
    shot("written")


@step("another language, hidden, again")
def _():
    last("Other language")
    shot("languages")
    say("languages:", [w.element_info.name for w in parts() if w.is_visible() and w.element_info.name in ("Chinese", "English", "French", "German", "Hindi")])
    last("Chinese")
    time.sleep(3)
    say("asked for:", spoken[-1]["language"], right()[-8:])
    last("Hide text")
    time.sleep(1)
    say("hidden:", right()[-6:])
    before_ = len(spoken)
    last("Show text")
    time.sleep(3)
    say("again without a question:", len(spoken) - before_, right()[-8:])


@step("what can go wrong")
def _():
    give("Voice-2.m4a", sound("voice-2.m4a", 523))
    find(text="Show text", seconds=40)
    mood["silent"] = True
    last("Show text")
    time.sleep(3)
    say("silence:", right()[-6:])
    mood["silent"] = False
    give("Voice-3.m4a", sound("voice-3.m4a", 330))
    find(text="Show text", seconds=40)
    for status in (402, 500, 401):
        mood["status"] = status
        last("Show text" if status == 402 else "Try again")
        time.sleep(1.5)
        say(status, [n for n in names() if "OpenRouter" in n or "credit" in n or "Couldn" in n])
        shot(f"answer-{status}")
        time.sleep(3)
    mood["status"] = 200
    if there("pictureKey"):
        click("pictureKey")
        typed("another-made-up-key")
        click("saveKey")
        time.sleep(4)
    say("after another key:", right()[-6:])
    give("Voice-4.m4a", sound("voice-4.m4a", 262))
    find(text="Show text", seconds=40)
    mood["status"], before_ = 400, len(spoken)
    last("Show text")
    time.sleep(5)
    say("refused in detail, then plain:", len(spoken) - before_, right()[-6:])
    shot("after-another-key")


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
