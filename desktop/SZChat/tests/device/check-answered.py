#!/usr/bin/env python3
"""Check one answered call on a Mac and the selected physical phone.

Start with both clients idle. Run with ANDROID_SERIAL set, then manually
call the other device, answer, stay connected for 6–10 seconds and end.
This script never places a call, grants a permission or saves media.
Run once for each direction, without other calls during either check.
"""
import argparse
import datetime
import os
import re
import subprocess
import sys
import time


def run(*command):
    return subprocess.check_output(command, text=True, timeout=10)


def video_check(log, kind, receiver):
    pattern = (rf'Remote video kind={kind} decoded=\d+ painted=(\d+)' if receiver == "Mac"
               else rf'video source={kind} rendered=(\d+) recentTiles=0')
    end = None
    samples = []
    for line in log.splitlines():
        timestamp = re.search(r'(\d\d:\d\d:\d\d\.\d+)', line)
        if not timestamp:
            continue
        at = datetime.datetime.strptime(timestamp[1], "%H:%M:%S.%f")
        if "audio captured=" in line or "Audio stopped" in line:
            end = at
        frame = re.search(pattern, line)
        # Decoder progress can log the same paint count while the window
        # is frozen. Only count a new image reaching the remote display.
        if frame and int(frame[1]) > (samples[-1][1] if samples else 0):
            samples.append((at, int(frame[1])))
    if not samples or not end:
        raise ValueError(f"{receiver} missing remote {kind} frames or end timestamp")
    elapsed = (samples[-1][0] - samples[0][0]).total_seconds()
    gaps = [(b[0] - a[0]).total_seconds() for a, b in zip(samples, samples[1:])]
    gaps.append((end - samples[-1][0]).total_seconds())
    if elapsed < 4 or samples[-1][1] < 30 or max(gaps) > 4:
        raise ValueError(f"{receiver} remote {kind} playback too short or stalled")
    print(f"{receiver} displayed at least {samples[-1][1]} remote {kind} frames over {elapsed:.1f}s")


def validate(mac, phone, video=None):
    starts = re.findall(r'Audio started mode=(voice|standard)', mac)
    stops = re.findall(r'Audio stopped mode=(\w+) captured=(\d+) scheduled=(\d+) nonSilent=(\d+) restarts=(\d+)', mac)
    totals = re.findall(r'SZChat.Calls: audio captured=(\d+) played=(\d+) nonSilent=(\d+)', phone)
    if len(starts) != 1 or len(stops) != 1 or len(totals) != 1:
        raise ValueError("Require exactly one audio start and one complete summary per device")
    mode, captured, scheduled, nonzero, retries = stops[0]
    if starts != [mode] or mode != 'voice' or int(retries):
        raise ValueError("Mac audio used fallback or restarted. Inspect microphone startup.")
    if min(map(int, [captured, scheduled, *totals[0][:2]])) < 200:
        raise ValueError("Fewer than four seconds of 20 ms audio frames in at least one path")
    if min(int(nonzero), int(totals[0][2])) < 1:
        raise ValueError("One side received only zero samples")
    print("Mac captured, scheduled, nonzero", captured, scheduled, nonzero)
    print("Phone captured, written, nonzero", *totals[0])
    if video in ("cameras", "phone-screen"):
        video_check(mac, "camera" if video == "cameras" else "screen", "Mac")
    if video in ("cameras", "mac-screen"):
        video_check(phone, "camera" if video == "cameras" else "screen", "Android")
    print("Frame checks passed for", video or "audio only", "without assessing perceptual quality.")


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--video", choices=["cameras", "mac-screen", "phone-screen"],
                        help="View the requested sources for at least 10 seconds, ending while video is live")
    args = parser.parse_args()
    adb = ['adb', '-s', os.environ['ANDROID_SERIAL']]
    if run(*adb, 'shell', 'getprop', 'ro.kernel.qemu').strip() == '1':
        sys.exit('Select a physical phone')
    start = datetime.datetime.now().strftime('%Y-%m-%d %H:%M:%S')
    phone_start = run(*adb, 'shell', 'date "+%m-%d %H:%M:%S.000"').strip()
    print("Ready. Answer one call and keep the selected media active for ten seconds, then hang up.", flush=True)
    deadline = time.monotonic() + 90
    while time.monotonic() < deadline:
        phone = run(*adb, 'logcat', '-d', '-T', phone_start, '-s', 'SZChat.Calls:I')
        if 'audio captured=' in phone:
            time.sleep(1)
            mac = run('/usr/bin/log', 'show', '--style', 'compact', '--start', start,
                      '--predicate', 'process == "SZ Chat" AND subsystem == "app.shenzhen.szchat" AND category BEGINSWITH "call-"')
            if 'Audio stopped' in mac:
                validate(mac, phone, args.video)
                break
        time.sleep(1)
    else:
        sys.exit('Missing completed call metrics. Ringing alone cannot pass this check.')
