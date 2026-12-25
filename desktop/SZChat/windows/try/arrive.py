"""What came with 59: in a translated chat a message is there translated, also in the list and in the notification.

arrive.py <published installer> <new installer> <helper> <folder>"""

import pathlib

source = pathlib.Path(__file__).with_name("translate.py").read_text(encoding="utf-8")
part = lambda a, b: source[source.index(f'@step("{a}")'):source.index(f'@step("{b}")')]
exec(compile(source[:source.index('@step("menu")')] + part("one message", "a long message, and the chat meanwhile")
             + part("whole chat", "settings of translation"), "translate.py", "exec"))


def watch(look, seconds=14):
    """What stands there from the first moment on, with the time of each change."""
    began, last, story = time.monotonic(), None, []
    while time.monotonic() - began < seconds:
        now = look()
        if now != last:
            story.append((round(time.monotonic() - began, 1), now))
            last = now
        time.sleep(0.15)
    return story


def row():
    edge = screen.window().element_info.rectangle.left
    return [w.element_info.name for w in parts(control_type="Button")
            if "Bo Lindgren" in (w.element_info.name or "") and 0 <= w.element_info.rectangle.left - edge < 60 and w.element_info.rectangle.width() > 200]


def last():
    edge = screen.window().element_info.rectangle.left
    lines = [w for w in parts(control_type="Text") if w.is_visible() and w.element_info.rectangle.left > edge + 330]
    lines = [w for w in lines if any(k in (w.element_info.name or "") for k in ("Schlüssel", "key", "Translat", "message", "Schiff", "ship", "boat"))]
    return [w.element_info.name for w in lines][-3:]


@step("in the open chat")
def _():
    write("Der Schlüssel liegt unter der blauen Matte.")
    time.sleep(0.8)
    shot("just-came")
    say("in the chat:", watch(last))
    shot("in-chat")


@step("in the list and in the notification")
def _():
    keyboard.send_keys("{ESC}")
    time.sleep(1)
    say("before:", row(), screen.notices())
    screen.window().minimize()
    time.sleep(1.5)
    write("Das Schiff kommt am Freitag im Hafen an.")
    began = time.monotonic()
    kept = []
    while time.monotonic() - began < 14:
        now = [n.strip() for n in screen.notices()]
        if now and now != kept:
            kept = now
            say("notification after", round(time.monotonic() - began, 1), "s:", kept)
    shot("notification")
    screen.window().restore()
    time.sleep(1.5)
    say("in the list:", row())
    write("Bitte bring auch den zweiten Schlüssel mit.")
    say("in the list, from the first moment:", watch(row))
    shot("in-list")


def stand_in():
    """The place an own key talks to, on this throwaway machine only: every text comes back as "EN: …"."""
    import datetime
    import json
    import ssl
    from cryptography import x509
    from cryptography.hazmat.primitives import hashes, serialization
    from cryptography.hazmat.primitives.asymmetric import rsa
    from cryptography.x509.oid import NameOID
    key = rsa.generate_private_key(public_exponent=65537, key_size=2048)
    name = x509.Name([x509.NameAttribute(NameOID.COMMON_NAME, "openrouter.ai")])
    now = datetime.datetime.now(datetime.timezone.utc)
    paper = (x509.CertificateBuilder().subject_name(name).issuer_name(name).public_key(key.public_key()).serial_number(7)
             .not_valid_before(now - datetime.timedelta(days=1)).not_valid_after(now + datetime.timedelta(days=2))
             .add_extension(x509.SubjectAlternativeName([x509.DNSName("openrouter.ai")]), False)
             .add_extension(x509.BasicConstraints(ca=True, path_length=None), True).sign(key, hashes.SHA256()))
    pem = work / "stand-in.pem"
    pem.write_bytes(key.private_bytes(serialization.Encoding.PEM, serialization.PrivateFormat.PKCS8, serialization.NoEncryption())
                    + paper.public_bytes(serialization.Encoding.PEM))
    only = work / "stand-in.crt"
    only.write_bytes(paper.public_bytes(serialization.Encoding.PEM))
    subprocess.run(["certutil", "-addstore", "Root", str(only)], check=True, stdout=subprocess.DEVNULL)

    class Answer(BaseHTTPRequestHandler):
        def do_POST(self):
            asked = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            texts = json.loads(asked["messages"][-1]["content"])["texts"]
            calls.append(texts)
            if mood["slow"]:
                time.sleep(mood["slow"])
            told = json.dumps({"translations": ["EN: " + t for t in texts]})
            data = json.dumps({"choices": [{"message": {"content": told}}]}).encode()
            try:
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)
            except OSError:
                pass

        def log_message(self, *_):
            pass

    from http.server import ThreadingHTTPServer
    server = ThreadingHTTPServer(("127.0.0.1", 443), Answer)
    inside = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    inside.load_cert_chain(str(pem))
    server.socket = inside.wrap_socket(server.socket, server_side=True)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    HOSTS.write_text(HOSTS.read_text() + "\n127.0.0.1 openrouter.ai\n")
    subprocess.run(["ipconfig", "/flushdns"], stdout=subprocess.DEVNULL)


calls, mood = [], {"slow": 0}


def heard(text, seconds=16):
    """The notification of a message, from the moment it is sent, with the window closed."""
    screen.window().close()
    time.sleep(2)
    write(text)
    began, kept = time.monotonic(), []
    while time.monotonic() - began < seconds:
        now = [n.strip() for n in screen.notices()]
        if now and now != kept:
            kept = now
            say("notification after", round(time.monotonic() - began, 1), "s:", kept)
    shot("own-key-notification")
    start()


@step("own key")
def _():
    stand_in()
    click("menu")
    click("translationSettings")
    time.sleep(1)
    find("translateEngine").select("OpenRouter")
    time.sleep(0.6)
    click("translateKey")
    typed("not-a-real-key")
    click("translateModel")
    keyboard.send_keys("^a")
    typed("openai/gpt-4.1-mini")
    click("saveTranslation")
    time.sleep(1)
    shot("own-key-question")
    [b for b in parts(control_type="Button") if b.element_info.name == "Use OpenRouter"][0].click_input()
    time.sleep(2)
    screen.chat("Bo Lindgren")
    time.sleep(1)
    # Another service has the chat ask again who may have its messages.
    click("translateTurn")
    time.sleep(1)
    shot("own-key-bar-menu")
    click(text="All messages", kind="MenuItem")
    time.sleep(3)
    say("bar:", [n for n in names() if n.startswith(("Translate to", "Show original", "Translating", "Translated"))], "asked for:", len(calls))
    write("Der Schlüssel zum Lager ist wieder da.")
    say("own key, in the chat:", watch(last))
    say("work asked for:", calls)
    shot("own-key")


@step("own key, window closed")
def _():
    heard("Das Schiff ist heute schon um vier Uhr da.")
    say("work asked for:", calls[-1:])


@step("own key, slow, window closed")
def _():
    mood["slow"] = 20
    heard("Das Schiff kommt doch erst morgen Abend an.", 24)
    mood["slow"] = 0


@step("own key, app quit and started again")
def _():
    leave()
    write("Das Schiff liegt jetzt im Hafen.")
    time.sleep(3)
    start()
    say("in the list:", watch(row, 10))
    screen.chat("Bo Lindgren")
    say("in the chat:", watch(last, 10))
    shot("own-key-again")


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
