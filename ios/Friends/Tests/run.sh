#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
binary=$(mktemp -t szchat-tests)
trap 'rm -f "$binary"' EXIT
swiftc Sources/{BitChatBLE,AssistantNetwork,AssistantProfiles,PluginModels,ChatOrganizer,ConversationTools,AlertIdentity,FriendsID,GroupChat,NearbyDirectory,PushEnvelope,Route,Solar,VoiceFrames,CallLifecycle,PrivateMedia,VideoFrames,VideoGallery,VideoTuning}.swift Tests/LocalPair/Delivery.swift Tests/main.swift -o "$binary"
"$binary"
python3 Tests/check-privacy.py
