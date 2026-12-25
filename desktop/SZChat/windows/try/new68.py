"""Files for the Assistant: what the person is told about each, and what goes to the model's service.

new68.py <published installer> <new installer> <helper> <folder>"""

import base64
import io
import json
import pathlib
import zipfile

here = pathlib.Path(__file__)
source = here.with_name("agent.py").read_text(encoding="utf-8")
source = source[:source.index('def speak(asked)')]
MODELS = json.dumps({"data": [{"id": "openai/gpt-4.1-mini", "name": "Example model", "created": 1, "context_length": 200000,
    "pricing": {"prompt": "0.000001", "completion": "0.000002"}, "supported_parameters": ["tools"],
    "architecture": {"input_modalities": ["text", "image"], "output_modalities": ["text"]}}]})
GET = """        def do_GET(self):
            data = MODELS.encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

"""
put = "exec(compile(place.replace("
assert put in source
source = source.replace(put, 'place = place.replace("        def log_message", GET + "        def log_message")\n' + put)
exec(compile(source, str(here.with_name("agent.py")), "exec"))

got = []


def speak(asked):
    talk = asked["messages"]
    since = next(n for n in range(len(talk) - 1, -1, -1) if talk[n]["role"] == "user")
    said = talk[since]["content"]
    got.append(said if isinstance(said, list) else [{"type": "text", "text": said}])
    done = sum(m["role"] == "assistant" for m in talk[since + 1:])
    results = [str(m["content"]) for m in talk[since + 1:] if m["role"] == "tool"]
    if "new version" in str(said) and done == 0:
        names_ = [t["function"]["name"] for t in asked.get("tools", [])]
        say("tools for it:", [n for n in names_ if "ver" in n or "app" in n or "update" in n or n == "more_tools"])
        return use((next((n for n in names_ if "version" in n or "update" in n), "app_version"), {}))
    if results:
        say("told:", results[-1][:400])
    return {"choices": [{"finish_reason": "stop", "message": {"role": "assistant", "content": "That is done."}}]}


def make():
    """The files, made here."""
    import docx
    import openpyxl
    import pptx
    from pypdf import PdfReader, PdfWriter
    from reportlab.pdfgen import canvas
    box_ = work / "files"
    box_.mkdir()
    one = docx.Document()
    one.add_heading("Trip plan")
    one.add_paragraph("We meet at the Blue Heron at nine. 我们九点见。")
    table = one.add_table(2, 2)
    for n, words in enumerate(("Day", "Place", "Monday", "Harbor East")):
        table.cell(n // 2, n % 2).text = words
    one.save(box_ / "plan.docx")
    book = openpyxl.Workbook()
    book.active.title = "Costs"
    for line in (("Thing", "Price"), ("Ferry", 12.5), ("Hotel", 310)):
        book.active.append(line)
    book.save(box_ / "costs.xlsx")
    show = pptx.Presentation()
    slide = show.slides.add_slide(show.slide_layouts[1])
    slide.shapes.title.text = "Boats in summer"
    slide.placeholders[1].text = "Two of them are red"
    show.save(box_ / "talk.pptx")
    paper = canvas.Canvas(str(box_ / "three.pdf"))
    for n in range(3):
        paper.setFont("Helvetica", 60)
        paper.drawString(80, 600, f"Page {n + 1}")
        paper.showPage()
    paper.save()
    locked = PdfWriter(PdfReader(str(box_ / "three.pdf")))
    locked.encrypt("made-up", algorithm="RC4-128")
    locked.write(str(box_ / "locked.pdf"))
    (box_ / "damaged.pdf").write_bytes((box_ / "three.pdf").read_bytes()[:500])
    (box_ / "chinese.csv").write_bytes("名字,价格\n螺丝,五元\n".encode("gb18030"))
    (box_ / "french.txt").write_bytes("Café à Genève, déjà vu".encode("cp1252"))
    (box_ / "old.doc").write_bytes(bytes.fromhex("d0cf11e0a1b11ae1") + bytes(600))
    (box_ / "stuff.zip").write_bytes(b"PK\x05\x06" + bytes(18))
    (box_ / "damaged.docx").write_bytes((box_ / "plan.docx").read_bytes()[:9000])
    return box_


def paste(*files):
    listed = ",".join("'" + str(f) + "'" for f in files)
    subprocess.run(["powershell", "-STA", "-NoProfile", "-Command", f"Set-Clipboard -LiteralPath {listed}"], check=True)
    field()[0].click_input()
    keyboard.send_keys("^v")
    time.sleep(3)


def field():
    return [w for w in parts() if w.element_info.name == "Message the assistant" and w.is_visible()]


def ask(text, seconds=25):
    field()[0].click_input()
    typed(text)
    before_ = len([n for n in names() if n == "That is done."])
    keyboard.send_keys("{ENTER}")
    until_ = time.monotonic() + seconds
    while time.monotonic() < until_ and not there("assistantQuestion") and len([n for n in names() if n == "That is done."]) == before_:
        time.sleep(0.3)
    time.sleep(1)


def notes(name="assistantPendingFile"):
    return [(card.element_info.name, [c.element_info.name for c in card.descendants() if c.element_info.name]) for card in there(name)]


def sent():
    """What the last question carried, short."""
    out = []
    for part in got[-1]:
        if part["type"] == "text":
            out.append(part["text"][:700])
        else:
            url = (part.get("image_url") or {}).get("url") or part.get("file", {}).get("file_data", "")
            data = base64.b64decode(url.split(",", 1)[1])
            if part["type"] == "image_url":
                from PIL import Image
                picture = Image.open(io.BytesIO(data))
                out.append(("picture", picture.size, len(data)))
                picture.save(pathlib.Path("shots") / f"page-{len(got)}-{len(out)}.png")
            else:
                out.append((part["type"], len(data)))
    return out


@step("the assistant opens")
def _():
    stand_in()
    keyboard.send_keys("{ESC}")
    time.sleep(1)
    click("assistant")
    time.sleep(1.5)
    if not there("assistantAgentName"):
        click("assistantSettings")
    find("assistantAgentName")
    click("assistantEnterKey")
    time.sleep(1)
    find("pictureKey")
    typed("not-a-real-key")
    click("saveKey")
    time.sleep(1.5)
    click("assistantSettingsSave")
    time.sleep(1.5)


for names_of in (("plan.docx", "costs.xlsx", "talk.pptx"), ("three.pdf",), ("locked.pdf", "damaged.pdf", "old.doc"), ("chinese.csv", "french.txt"), ("stuff.zip", "damaged.docx")):
    @step("files " + " ".join(names_of))
    def _():
        global kept
        if "kept" not in globals():
            kept = make()
        paste(*[kept / n for n in names_of])
        say("told about them:", notes())
        shot("files-" + names_of[0].replace(".", "-"))
        ask("What is in these files?")
        for piece in sent():
            say("went along:", piece)
        shot("sent-" + names_of[0].replace(".", "-"))


@step("is there a new version")
def _():
    ask("Is there a new version?")
    if there("assistantQuestion"):
        say("asks:", [w.element_info.name for w in there("assistantQuestion")])
        click("assistantYes")
        time.sleep(4)
    shot("version")
    say("in the window:", [n for n in names() if "pdate" in n or "ersion" in n])


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
