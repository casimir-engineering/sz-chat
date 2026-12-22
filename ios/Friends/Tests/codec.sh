#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT
sources=(Sources/{ConversationTools,GroupChat,VideoFrames,VideoGallery,VideoTuning,VideoCodec}.swift Tests/Codec.swift)
if [[ $# == 0 ]]; then
    swiftc "${sources[@]}" -o "$dir/video-test"
    "$dir/video-test"
else
    xcrun --sdk iphonesimulator swiftc -sdk "$(xcrun --sdk iphonesimulator --show-sdk-path)" \
        -target arm64-apple-ios17.0-simulator "${sources[@]}" Sources/{CallVideo,GalleryPlayer,BroadcastHost,BroadcastWire}.swift -o "$dir/video-test"
    xcrun simctl spawn "$1" "$dir/video-test"
fi
