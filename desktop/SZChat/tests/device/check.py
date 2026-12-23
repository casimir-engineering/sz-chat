"""Silent direct-link checks with disposable identities. ADB carries only test setup
and synthetic test control, never forwards the Friends session or its media."""
import base64
import ipaddress
import json
import math
import os
from pathlib import Path
import queue
import re
import shutil
import socket
import struct
import subprocess as sp
import tempfile
import threading
import time
import uuid

OUT = Path(__file__).resolve().parents[3] / "out/szchat-device"
BIN = OUT / "debug"
ADB = [shutil.which("adb") or str(Path.home()/"Library/Android/sdk/platform-tools/adb"),
       "-s", os.environ["ANDROID_SERIAL"]]
AVC = "AAAAAWdCwArZBHsBEAAAAwAQAAADACjxImSAAAAAAWjLg8sgAAABZYiEBLxGKAAMxMcAAX1o4AAiQycnJ111111114A="
HEVC = "AAAAAUABDAH//wFgAAADAJAAAAMAAAMAHroCQAAAAAFCAQEBYAAAAwCQAAADAAADAB6gECBhZbpKTC8BaAgAAAMACAAAAwB4QAAAAAFEAcBzwIkAAAEoAaxmIEv/py0/bTD0VXFOLrF8wweaAw=="
def adb(*args):
    return sp.check_output(ADB+list(args), timeout=30).decode().strip()

def uid():
    return uuid.uuid4().hex

def pair(a, b, label):
    return sp.check_output([BIN/"qa-pair", a, b, "Mac", label], text=True).split()

def environment(root):
    env = {k:v for k,v in os.environ.items() if not k.startswith(("SZFRIENDS_", "FRIENDS_"))}
    return dict(env, HOME=str(root), CFFIXED_USER_HOME=str(root), XDG_DATA_HOME=str(root/"data"))

class Peer:
    def __init__(self, test, name, cmd, env, profile=None, notifications=False):
        self.name = name
        self.count = 0
        self.views = {}
        self.frames = queue.Queue()
        self.alerts = []
        self.process = sp.Popen(cmd, env=env, stdin=sp.PIPE, stdout=sp.PIPE, stderr=test.log)
        test.peers.append(self)
        self.conn = None
        if profile:
            path = profile/"ipc/helper.sock"
            until = time.monotonic()+8
            while not path.exists():
                assert time.monotonic()<until and self.process.poll() is None, "Mac IPC"
                time.sleep(.03)
            self.conn = socket.socket(socket.AF_UNIX)
            self.conn.connect(str(path))
            reader = self.conn.makefile("rb")
            self.send(dict(type="hello", id="0", protocol=dict(major=1,minor=0,min_major=1),
                client=dict(app_id="app.shenzhen.szchat", app_name="SZ Chat", app_version="0.5.0",
                            toolkit="qt6",reveal_in="Files", pid=os.getpid()),
                embedded_helper=None, capabilities=["drop.files","files.private","groups","calls.direct"]
                    + (["notifications.focus","szchat.notifications"] if notifications else []),
                open_formats=["txt"], locale="en"))
        else:
            reader = self.process.stdout
        def read():
            try:
                for line in reader:
                    self.frames.put(json.loads(line))
            finally:
                self.frames.put(None)
        threading.Thread(target=read,daemon=True).start()
        first = self.next(time.monotonic()+10)
        assert first["type"] in ("welcome","ready"), first.get("type")
        self.ask("activate")

    def send(self, payload):
        line = json.dumps(payload,separators=(',',':')).encode()+b"\n"
        if self.conn:
            self.conn.sendall(line)
        else:
            self.process.stdin.write(line)
            self.process.stdin.flush()

    def next(self, deadline):
        try:
            item = self.frames.get(timeout=max(0,deadline-time.monotonic()))
        except queue.Empty:
            raise TimeoutError(self.name + " frame")
        if item is None:
            raise RuntimeError(self.name + " exited")
        if item["type"].startswith("szchat."):
            self.alerts.append(item)
        if item["type"] == "snapshot":
            self.views[item["subscription"]] = item["data"]
        return item

    def ask(self, kind, **args):
        self.count += 1
        key = "p"+str(self.count)
        self.send(dict(args,type=kind,id=key))
        until = time.monotonic()+8
        while True:
            reply = self.next(until)
            if reply.get("re") == key:
                assert reply["ok"], (self.name,kind,reply.get("error"))
                return reply.get("result") or {}

    def sub(self, view, **params):
        return self.ask("subscribe",view=view,params=params)["subscription"]

    def wait(self, key, predicate):
        until = time.monotonic()+13
        while key not in self.views or not predicate(self.views[key]):
            self.next(until)
        return self.views[key]

    def stop(self):
        if self.conn:
            try:
                self.conn.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass
            self.conn.close()
        self.process.stdin.close()
        try:
            self.process.wait(3)
        except sp.TimeoutExpired:
            self.process.terminate()
            self.process.wait(3)

class Test:
    def __init__(self, temp, qt=False, tcp=False, qt_binary="QtDeviceCall"):
        self.temp = temp
        self.peers = []
        self.remote = None
        self.log = (temp/"logs").open("w+b")
        self.env = environment(temp)
        self.a = temp/"SZChat-Local/Friends"
        if qt:
            path = sp.check_output([BIN/qt_binary,"path"],env=self.env,text=True).strip()
            assert Path(path).resolve().is_relative_to(temp)
            self.a = Path(path)/"SZChat-Local/Friends"
        self.b = temp/"phone"
        self.c = temp/"guest"
        self.net = self.a/"qa-network"
        self.net.mkdir(parents=True)
        for folder in [self.a,self.a.parent,self.net]:
            folder.chmod(0o700)
        self.ab,self.ba = pair(self.a,self.b,"Phone")
        self.ac,_ = pair(self.a,self.c,"Guest")
        self.tcp = tcp

    def start(self):
        addr = re.search(r"inet ([0-9.]+)/", adb("shell","ip -4 addr show wlan0")).group(1)
        assert ipaddress.IPv4Address(addr).is_private
        r = adb("shell","mktemp -d /data/local/tmp/szchat-qa.XXXXXXXX")
        assert re.fullmatch(r"/data/local/tmp/szchat-qa\.[a-zA-Z0-9]{8}",r)
        self.remote = r
        adb("push",str(OUT/"aarch64-linux-android/debug/qa-peer"),r+"/peer")
        adb("push",str(self.b),r+"/phone")
        adb("shell",f"cd {r} && chmod 700 peer phone phone/keys && chmod 600 phone/keys/* && mkdir net")
        block = "SZFRIENDS_TEST_BLOCK_AUDIO_UDP=1" if self.tcp else ""
        apk = adb("shell","pm path app.shenzhen.messenger").removeprefix("package:")
        assert re.fullmatch(r"/data/app/[a-zA-Z0-9=~_./+-]+/base.apk", apk)
        adb("push",str(OUT/"phone.jar"),r+"/phone.jar")
        adb("shell",f"chmod 444 {r}/phone.jar")
        self.phone = Peer(self,"phone",ADB+["shell","-T",
            f"cd {r} && SZFRIENDS_STATE_DIR={r}/phone SZFRIENDS_TEST_LOOPBACK={r}/net "
            f"SZFRIENDS_TEST_DEVICE_LISTEN=1 {block} CLASSPATH={r}/phone.jar:{apk} app_process /system/bin PhoneClient {r}/phone"],self.env)
        end = time.monotonic()+7
        while True:
            names = adb("shell",f"ls {r}/net").splitlines()
            if names:
                break
            assert time.monotonic()<end, "Phone did not advertise"
            time.sleep(.15)
        for name in names:
            if re.fullmatch(r"[a-zA-Z0-9-]+\.entry",name):
                (self.net/name).with_suffix(".device").write_text(addr)
                adb("pull",r+"/net/"+name,str(self.net/name))
        assert list(self.net.glob("*.device"))
        print("Phone ready. Disposable identity on private Wi-Fi.",flush=True)

    def desktop(self):
        mac = Peer(self,"mac",[BIN/"szchat-helper"],dict(self.env,SZFRIENDS_STATE_DIR=str(self.a)),self.a)
        guest = Peer(self,"guest",[BIN/"qa-peer",self.c],
            dict(self.env,SZFRIENDS_STATE_DIR=str(self.c),SZFRIENDS_TEST_LOOPBACK=str(self.net)))
        return mac, self.phone, guest

    def cleanup(self):
        for p in self.peers:
            try:
                p.stop()
            except Exception as exc:
                print(exc)
        if self.remote:
            adb("shell","rm -rf "+self.remote)
        self.log.close()

def messaging(t,a,b,c):
    chats = [p.ask("open_conversation",conversation_id=k)["subscription"] for p,k in [(a,t.ab),(b,t.ba)]]
    for sender,receiver,conv,s in [(a,b,t.ab,chats[1]),(b,a,t.ba,chats[0])]:
        body = "Test "+uid()
        fields = dict(conversation_id=conv,text=body,client_token=uid())
        sender.ask("send_message",**fields)
        sender.ask("send_message",**fields)
        receiver.wait(s,lambda d: sum(m.get("text")==body for m in d["items"])==1)
        print(sender.name,"→",receiver.name,"private text received",flush=True)
    lists = [p.sub("groups") for p in (b,c)]
    gid=a.ask("create_group",distribution="owner",title="Test group",
              conversation_ids=[t.ab,t.ac],client_token=uid())["group_id"]
    for p,k in zip([b,c],lists):
        p.wait(k,lambda d:any(x["group_id"]==gid and x["state"]=="invited" for x in d["groups"]))
        p.ask("accept_group",group_id=gid)
    subs = {p:p.sub("group_conversation",group_id=gid) for p in (a,b,c)}
    for p,s in subs.items():
        p.wait(s,lambda d:d.get("can_send") and (p!=a or d["joined_count"]==3))
    for p in [a,b,c]:
        text="Post "+uid()
        fields=dict(group_id=gid,text=text,client_token=uid())
        first=p.ask("send_group_message",**fields)
        assert p.ask("send_group_message",**fields)["message_id"] == first["message_id"]
        for dest,s in subs.items():
            dest.wait(s,lambda d:sum(x.get("text")==text for x in d["messages"])==1)
    print("Group invitations, joins and posts from all three members passed",flush=True)

def audio(freq):
    return base64.b64encode(struct.pack("<960h",*(int(7000*math.sin(i*math.tau*freq/48000)) for i in range(960)))).decode()

def count(out):
    return sum(max(struct.unpack("<960h",base64.b64decode(f)))>200 for f in out.get("audio",[]))

def poll(p,call,tick,side,codec="hevc"):
    fields=dict(call_id=call,audio=audio(450+side*250),video_ready=True,video_encoders=[codec],video_decoders=[codec])
    if tick%6==2:
        fields.update(video=HEVC if codec=="hevc" else AVC,video_key=True,video_codec=codec,
            video_kind="screen" if (tick//52+side)%2 else "camera",
            video_width=128 if codec=="hevc" else 64,video_height=96 if codec=="hevc" else 48)
    return p.ask("call_poll",**fields)

def voice(a,b,conv,back,tcp=False):
    assert b.ask("call_poll")["state"]=="idle"
    call=a.ask("call_start",conversation_id=conv)["call_id"]
    for _ in range(100):
        a.ask("call_poll",call_id=call)
        inc=b.ask("call_poll")
        if inc["state"]=="incoming":
            break
        time.sleep(.04)
    assert inc.get("call_id")==call and inc["conversation_id"]==back
    assert b.ask("call_accept",call_id=call)["state"]=="active"
    got=[0,0]
    frames=[set(),set()]
    transports=[set(),set()]
    for tick in range(115):
        start=time.monotonic()
        for i,p in enumerate([a,b]):
            v=poll(p,call,tick,i)
            if v["state"]=="outgoing" and tick<6:
                continue
            assert v["state"]=="active" and v["route"]=="lan"
            if tick>45:
                transports[i].add(v["transport"])
            got[i]+=count(v)
            if v.get("video"):
                assert v["video"]==HEVC and v["video_codec"]=="hevc"
                frames[i].add(v["video_kind"])
        time.sleep(max(.02-(time.monotonic()-start),0))
    assert a.ask("call_end",call_id=call)["state"]=="idle"
    for _ in range(50):
        if b.ask("call_poll")["state"]=="idle":
            break
        time.sleep(.03)
    else:
        raise AssertionError("hangup")
    print(a.name,"→",b.name,"transport",transports,"non-silent PCM blocks",got,"HEVC",frames,flush=True)
    assert min(got)>25 and frames==[{"camera","screen"}]*2
    assert all(("tcp" if tcp else "udp") in s for s in transports)

def qt_call(t):
    b=t.phone
    assert b.ask("call_poll")["state"]=="idle"
    fmt = "hevc" if "--native" in sys.argv else "avc"
    mode = "answer" if "--answer" in sys.argv else "dial"
    proc = sp.Popen([BIN/"QtDeviceCall",mode,t.ab,"5","av"],env=t.env,stdout=sp.PIPE,stderr=t.log,text=True)
    call=None
    frames=audio_blocks=rendered=0
    transport=set()
    kinds=set()
    try:
        until=time.monotonic()+19
        def reader():
            for line in proc.stdout:
                print("Qt",line.strip(),flush=True)
        threading.Thread(target=reader, daemon=True).start()
        if mode=="answer":
            time.sleep(1.5)
            call=b.ask("call_start",conversation_id=t.ba)["call_id"]
        while time.monotonic()<until:
            data=b.ask("call_poll",**({"call_id":call} if call else {}))
            if data["state"]=="incoming" and mode=="dial":
                assert data["conversation_id"]==t.ba
                call=data["call_id"]
                b.ask("call_accept",call_id=call)
                break
            if data["state"]=="active":
                break
            assert proc.poll() is None
            time.sleep(.04)
        assert call
        while time.monotonic()<until:
            start=time.monotonic()
            data=b.ask("call_poll",call_id=call,audio=audio(550),video_ready=True,
                       video_encoders=[fmt],video_decoders=[fmt],encode_test=fmt)
            if data["state"]=="idle":
                break
            assert data["state"]=="active" and data["route"]=="lan"
            transport.add(data["transport"])
            if data.get("video"):
                kinds.add(data["video_kind"])
                frames += 1
            rendered=max(rendered,data.get("qa_rendered",0))
            audio_blocks+=data.get("qa_audio",0)
            time.sleep(max(0,.020-(time.monotonic()-start)))
        print("Phone",transport,fmt,kinds,"received",frames,"rendered",rendered,"PCM blocks",audio_blocks,flush=True)
        assert proc.wait(3)==0
        assert fmt != "hevc" or kinds == {"screen","camera"}
        assert audio_blocks>40 and frames>1 and rendered>1
        assert ("tcp" if t.tcp else "udp") in transport
    finally:
        if proc.poll() is None:
            proc.terminate()
            proc.wait(3)

def qt_chats(t):
    b = t.phone
    c = Peer(t,"guest",[BIN/"qa-peer",t.c],
             dict(t.env,SZFRIENDS_STATE_DIR=str(t.c),SZFRIENDS_TEST_LOOPBACK=str(t.net)))
    chats = b.ask("open_conversation",conversation_id=t.ba)["subscription"]
    groups = {p:p.sub("groups") for p in [b,c]}
    proc = sp.Popen([BIN/"QtDeviceChats",t.ab],env=dict(t.env,QT_QPA_PLATFORM="offscreen"),stderr=t.log)
    try:
        b.wait(chats,lambda d:any(m.get("text")=="Mac direct" for m in d["items"]))
        b.ask("send_message",conversation_id=t.ba,text="Phone direct",client_token=uid())
        threads = {}
        for p,s in groups.items():
            invited = p.wait(s,lambda d:any(g.get("state")=="invited" for g in d["groups"]))
            invite = next(g for g in invited["groups"] if g["state"]=="invited")
            assert invite["title"] == "Devices"
            gid=invite["group_id"]
            threads[p]=p.sub("group_conversation",group_id=gid)
            p.ask("accept_group",group_id=gid)
        for p,s in threads.items():
            p.wait(s,lambda d:any(m.get("text")=="Mac group" for m in d["messages"]))
            p.ask("send_group_message",group_id=gid,text=p.name.title()+" group",client_token=uid())
        for p,s in threads.items():
            p.wait(s,lambda d:{"Mac group","Phone group","Guest group"}.issubset({m.get("text") for m in d["messages"]}))
        assert proc.wait(10)==0
        print("Qt desktop and Android private chat, group creation and three members passed")
    finally:
        if proc.poll() is None:
            proc.terminate()
            proc.wait(3)

def run(qt=False,tcp=False):
    with tempfile.TemporaryDirectory(dir="/tmp",prefix="szqa.") as tmp:
        temp=Path(tmp).resolve()
        t=Test(temp,qt,tcp)
        try:
            t.start()
            if "--chats" in sys.argv:
                qt_chats(t)
            elif qt:
                qt_call(t)
            else:
                a,b,c=t.desktop()
                messaging(t,a,b,c)
                voice(a,b,t.ab,t.ba,tcp)
                voice(b,a,t.ba,t.ab,tcp)
        except Exception:
            print((temp/"logs").read_text(errors="replace")[-1500:])
            raise
        finally:
            t.cleanup()

if __name__=="__main__":
    import sys
    if not __debug__:
        raise SystemExit("Checks require assertions")
    run("--qt" in sys.argv or "--chats" in sys.argv,"--tcp" in sys.argv)
