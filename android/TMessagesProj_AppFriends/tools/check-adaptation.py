#!/usr/bin/env python3
"""Drive both cameras across changing links on two paired, disposable szlan AVDs.

Start with check-lan.py --video-metrics and leave the two peer chats open. Boot each AVD
with -no-audio -camera-front emulated -camera-back emulated and use adb root
on each emulator. Only runs on disposable, locally verified emulator processes.
Use --asymmetric for unequal uplinks, or --steady for rate caps alone.
"""
import hashlib
import re
import runpy
import subprocess
import sys
import time
import threading
from pathlib import Path

lan = runpy.run_path(str(Path(__file__).with_name("check-lan.py")))
Phone, both, find, app = (lan[k] for k in ("Phone", "both", "find", "APP"))
# Duration, outbound kbit/s on each device, one-way delay and variation in ms, percent loss.
output = threading.Lock()
profiles = [
    ("fast", 32, 20000, 3, 0, 0),
    ("limited", 20, 650, 32, 8, 0.5),
    ("jitter", 22, 360, 80, 42, 3),
    ("speech", 14, 96, 100, 28, 1),
    ("recovery", 45, 20000, 3, 0, 0),
]

def paired(serial):
    assert re.fullmatch("emulator-[0-9]+", serial)
    d = object.__new__(Phone)
    d.serial = d.name = serial
    avd = d.adb("emu", "avd", "name").splitlines()[0]
    assert avd.startswith("szlan") and d.shell("getprop ro.kernel.qemu") == "1"
    assert d.shell("id -u") == "0" and "noqueue" in d.shell("tc qdisc show dev wlan0")
    cmd = subprocess.check_output(["ps", "-axo", "command"], text=True)
    assert any("qemu-system" in line and all(arg in line for arg in (
        "-avd " + avd + " ", "-port " + serial.split("-")[1] + " ", "-no-audio",
        "-camera-front emulated", "-camera-back emulated")) for line in cmd.splitlines())
    d.ip, = d.wifi_ips()
    return d

def log(d):
    return d.adb("logcat", "-d", "-v", "epoch", "-s", "SZChat.Calls:I").splitlines()

def apply(d, rate, delay, jitter, loss):
    # Isolate peer traffic. Play Services and Android's connectivity checks
    # cannot consume the entire test link or inflate measured throughput.
    size = max(6, min(150, int(rate * .25 / 4)))
    d.shell("tc qdisc del dev wlan0 root 2>/dev/null || true")
    d.shell("tc qdisc add dev wlan0 root handle 1: prio bands 2 priomap" + " 1" * 16)
    d.shell(f"tc filter add dev wlan0 protocol ip parent 1: prio 1 u32 match ip dst {d.peer}/32 flowid 1:1")
    d.shell(f"tc qdisc add dev wlan0 parent 1:1 handle 10: netem delay {delay}ms {jitter}ms loss {loss}% rate {rate}kbit limit {size}")
    assert "netem" in d.shell("tc qdisc show dev wlan0")

def collect(d, tag, since, before, elapsed):
    state = d.shell("tc -s qdisc show dev wlan0")
    packets = re.search(r"qdisc netem[^\n]*\s+Sent (\d+) bytes (\d+) pkt \(dropped (\d+)", state)
    assert packets and int(packets[2]) > 0
    events = [line for line in map(str.strip, log(d)) if re.match(r"^[0-9]+\.", line) and float(line.split()[0]) >= since]
    sends = [m.groups() for line in events if (m := re.search(
        r"video tx source=camera frames=(\d+).*?size=(\S+) bytes=(\d+).*?stream=(\w+) targetKbps=(\d+) paused=(\w+)", line))]
    paints = [(float(line.split()[0]), int(m[1])) for line in events
              if (m := re.search(r"video source=camera rendered=(\d+)", line))]
    after = audio(d)
    ticks = [round((y-x)/48000, 1) for x,y in zip(before,after)] if before and after else [0.,0.]

    gaps = [round(y-x,1) for x,y in zip([since]+[t for t,_ in paints], [t for t,_ in paints]+[since+elapsed])]
    with output:
        print(f"{d.name} {tag} capture/play={ticks} netem bytes/packets/drops={packets.groups()} "
          f"max render report gap={max(gaps)} renders={[n for _,n in paints]} "
          f"tx frames,size,bytes,stream,target,paused={sends}", flush=True)
    return sends, paints, ticks, since + elapsed

def audio(d):
    try:
        return d.audio()
    except AssertionError as exc:
        print(exc,flush=True)  # Fail the phase, still test the recovery.
        return None

def main(serials):
    if serials[:1] == ["--steady"]:
        serials = serials[1:]
        # This control run separates a sustained rate cap from jitter and loss.
        profiles[:] = [
            ("128k", 35, 128, 12, 0, 0),
            ("384k", 30, 384, 12, 0, 0),
            ("1500k", 30, 1500, 12, 0, 0),
            ("recovery", 45, 20000, 3, 0, 0),
        ]
    elif serials[:1] == ["--asymmetric"]:
        serials = serials[1:]
        profiles.insert(1, ("asymmetric", 30, (256,10000), 18, 3, 0))
    assert __debug__ and len(serials) == len(set(serials)) == 2
    a,b = peers = list(map(paired,serials))
    assert a.ip != b.ip
    a.peer,b.peer = b.ip,a.ip
    for d in peers:
        remote = d.shell("pm path " + app).splitlines()[0].removeprefix("package:")
        digest = d.shell("sha256sum " + remote).split()[0]
        assert digest == hashlib.sha256(lan["DEBUG_APK"].read_bytes()).hexdigest(), (
            "Video counters require the debug APK. Start with check-lan.py --video-metrics."
        )
        print(d.name, "APK", digest, flush=True)
        d.begin = float(d.shell("date +%s.%N"))
    views = both(lambda d:d.wait("Direct voice call"),*peers)
    assert any(re.fullmatch("Bravo[0-9a-f]{4}",n["text"]) for n in views[0])
    assert any(re.fullmatch("Alpha[0-9a-f]{4}",n["text"]) for n in views[1])
    for d in peers:
        d.shell("pm grant " + app + " android.permission.CAMERA")
    results = {}
    try:
        a.press("Direct voice call")
        a.press("Call")
        b.press("Answer",18)
        for nodes in both(lambda d:d.wait("Mute"),*peers):
            assert find(nodes,"Direct · Local network")
        both(lambda d:d.press("Start video"),*peers)
        both(lambda d:d.wait("Stop video"),*peers)
        for tag,seconds,rate,delay,jitter,loss in profiles:
            rates = rate if isinstance(rate,tuple) else (rate,rate)
            both(lambda d:apply(d,rates[peers.index(d)],delay,jitter,loss),*peers)
            start = time.monotonic()
            for d in peers:
                d.since = float(d.shell("date +%s.%N"))
                d.before = audio(d)
            print("start",tag,rate,delay,jitter,loss,flush=True)
            print(a.shell("ping -c 6 -i 0.25 -W 2 " + b.ip + " | tail -2"),flush=True)
            time.sleep(max(0,seconds-(time.monotonic()-start)))
            results[tag] = both(lambda d:collect(d,tag,d.since,d.before,time.monotonic()-start),*peers)
    finally:
        for d in peers:
            d.shell("tc qdisc del dev wlan0 root 2>/dev/null || true")
        for d in peers:
            nodes=d.screen()
            if find(nodes,"End call"):
                d.press("End call")
                break
    both(lambda d:d.wait("Direct voice call"),*peers)
    for d in peers:
        totals = [line.strip() for line in log(d)
                  if "audio captured=" in line and float(line.split()[0]) >= d.begin]
        assert len(totals) == 1, (d.name, "expected a single uninterrupted call", totals)
        print(d.name,totals[0],flush=True)
        assert "noqueue" in d.shell("tc qdisc show dev wlan0")
    for tag,seconds,*_ in profiles:
        for d,(sends, paints, ticks, end) in zip(peers,results[tag]):
            high = tag in ("fast","recovery")
            minimum = .95 if high else .85 if tag == "limited" else .75
            assert min(ticks) >= seconds * minimum, (d.name,tag,ticks)
            assert sends, (d.name,tag,"sender stopped reporting")
            if high:
                # Cumulative frame counts can reset after pausing. Check a
                # contiguous tail of the restored link, including its cadence.
                tail = [(t,n) for t,n in paints if t >= end - 10]
                assert len(tail) >= 7 and end-tail[-1][0] < 2, (d.name,tag,tail)
                assert all(y > x for (_,x),(_,y) in zip(tail,tail[1:])), (d.name,tag,tail)
                fps = (tail[-1][1]-tail[0][1])/(tail[-1][0]-tail[0][0])
                hd = [s for s in sends[-5:] if int(s[4]) >= 720 and s[-1] == "false"
                      and int(s[0]) >= 35 and min(map(int,s[1].split("x"))) >= 720]
                print(d.name,tag,"last 10 s render rate",round(fps,1),"fps",flush=True)
                assert fps >= 18 and len(hd) >= 3, (d.name,tag,fps,sends[-5:])
            elif tag.endswith("k"):
                assert min(ticks) >= seconds * .90, (d.name,tag,ticks)
                assert len(paints) >= 8 and any(t >= end-5 for t,_ in paints), (d.name,tag,paints)
            elif tag == "asymmetric":
                assert len(paints) >= 4, (d.name,tag,paints)
                if d == a:
                    assert any(int(s[4]) <= 256 for s in sends[2:]), (d.name,tag,sends)
            elif tag == "limited":
                assert len(paints) >= 4 and any(int(s[4]) <= 480 for s in sends), (d.name,tag,sends)
            else:
                assert any(int(s[4]) <= 96 or s[-1]=="true" for s in sends), (d.name,tag,sends)
    print("PASS audio progress, congestion response and sustained two-way HD after recovery")

if __name__ == "__main__":
    main(sys.argv[1:])
