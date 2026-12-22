#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
swiftc Sources/{ConversationTools,GroupChat,VideoFrames,VideoTuning,VideoCodec,BroadcastWire,BroadcastHost}.swift Tests/Broadcast.swift -o "$work/test"
"$work/test"
python3 -B Tests/broadcast-profiles.py
