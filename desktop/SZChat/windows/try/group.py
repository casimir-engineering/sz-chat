"""Does an invitation to a group arrive? Bo invites Ada and Cy. Ada has one device, or a second one that is on or off.

group.py <helper> <folder> none|off|on"""

import json
import pathlib
import secrets
import sys
import time

from peer import Peer

helper, work, second = pathlib.Path(sys.argv[1]).resolve(), pathlib.Path(sys.argv[2]).resolve(), sys.argv[3]
began = time.monotonic()
TITLE = "Weekend"


def say(*words):
    print(f"[{time.monotonic() - began:6.1f}]", *words, flush=True)


def pump(peers, seconds, done=lambda: False):
    until = time.monotonic() + seconds
    while time.monotonic() < until and not done():
        for p in peers:
            try:
                p.next(time.monotonic() + 0.1)
            except TimeoutError:
                pass
    return done()


def offered(data, command):
    return [r for r in data.get("rows", []) + data.get("requests", []) + data.get("join_requests", [])
            for a in r.get("actions", []) if a.get("action") == command]


def person(name):
    p = Peer(helper, work, name.lower())
    p.ask("set_name", name=name)
    p.box, p.groups = p.sub("list"), p.sub("groups")
    return p


def friends(a, b):
    a.ask("add_by_id", friends_id=b.friends_id())
    b.ask("accept_request", conversation_id=offered(b.wait(b.box, lambda d: offered(d, "accept_request"), 90), "accept_request")[0]["conversation_id"])
    rows = lambda p, other: [r["conversation_id"] for r in p.views[p.box].get("rows", []) if json.dumps(other)[1:-1] in json.dumps(r) and not offered({"rows": [r]}, "accept_request")]
    ok = pump([a, b], 60, lambda: rows(a, b.title) and rows(b, a.title))
    say(a.title, "and", b.title, "are friends:", ok)
    return rows(a, b.title)[0], rows(b, a.title)[0]


people = {}
for name in ("Ada", "Bo", "Cy"):
    people[name] = person(name)
    people[name].title = name
ada, bo, cy = people.values()
if second != "none":
    laptop = Peer(helper, work, "laptop")
    laptop.box, laptop.groups, join = laptop.sub("list"), laptop.sub("groups"), laptop.sub("join")
    laptop.ask("join_profile", friends_id=ada.friends_id())
    asked = offered(ada.wait(ada.box, lambda d: offered(d, "approve_join"), 90), "approve_join")[0]["join_id"]
    ada.ask("approve_join", join_id=asked)
    row = [r for r in ada.wait(ada.box, lambda d: any(r.get("code") for r in d.get("join_requests", [])), 30)["join_requests"] if r.get("code")][0]
    laptop.wait(join, lambda d: (d.get("code_field") or {}).get("enabled"), 60)
    laptop.ask("enter_join_code", code="".join(c for c in row["code"] if c.isdigit()))
    laptop.wait(join, lambda d: d.get("state") == "joined", 60)
    say("the laptop uses Ada's profile")
to_ada, from_bo = friends(bo, ada)
to_cy, _ = friends(bo, cy)
if second != "none":
    pump([ada, bo, laptop], 10)
    if second == "off":
        laptop.stop()
        say("the laptop is off")
pump([ada, bo, cy], 6)
view = ada.ask("open_conversation", conversation_id=from_bo)["subscription"]
bo.ask("send_message", conversation_id=to_ada, client_token=secrets.token_hex(16), text="Ready?")
say("Ada reads Bo's message:", pump([ada, bo], 30, lambda: "Ready?" in json.dumps(ada.views.get(view, {}))))
group = bo.ask("create_group", distribution="owner", title=TITLE, conversation_ids=[to_ada, to_cy], client_token=secrets.token_hex(16))["group_id"]
made = time.monotonic()
seen = bo.sub("group_conversation", group_id=group)
there, watched = {}, {"Ada": ada, "Cy": cy, **({"laptop": laptop} if second == "on" else {})}


def look():
    for name, p in watched.items():
        found = [g for g in p.views.get(p.groups, {}).get("groups", []) if g.get("title") == TITLE]
        if name not in there and found:
            there[name] = round(time.monotonic() - made, 1)
            say(name, "has the group:", {k: found[0].get(k) for k in ("state", "can_send", "unavailable_reason", "member_count")})
    return len(there) == len(watched)


pump([*watched.values(), bo], 90, look)
if "Ada" not in there and second == "off":
    laptop = Peer(helper, work, "laptop")
    laptop.box, laptop.groups = laptop.sub("list"), laptop.sub("groups")
    watched["laptop"] = laptop
    say("the laptop is on again")
    pump([*watched.values(), bo], 60, look)
print("RESULT second device", second, "seconds until the invitation:", there or "never", flush=True)
if second == "none" and "Ada" in there:
    ada.ask("accept_group", group_id=group)
    joined = pump([ada, bo, cy], 60, lambda: bo.views.get(seen, {}).get("can_send"))
    room = ada.sub("group_conversation", group_id=group)
    bo.ask("send_group_message", group_id=group, text="Who is in?", client_token=secrets.token_hex(16))
    got = pump([ada, bo], 60, lambda: "Who is in?" in json.dumps(ada.views.get(room, {})) and ada.views[room].get("can_send"))
    ada.ask("send_group_message", group_id=group, text="Me", client_token=secrets.token_hex(16))
    back = pump([ada, bo], 60, lambda: any(m.get("text") == "Me" for m in bo.views[seen].get("messages", [])))
    print("RESULT joined", joined, "Bo to Ada", got, "Ada to Bo", back)
pump([bo], 1)
state = bo.views.get(seen, {})
print("Bo's group:", state.get("state"), state.get("unavailable_reason"), [(m.get("name"), m.get("joined")) for m in state.get("members", [])])
