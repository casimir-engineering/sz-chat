#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../../.."
core="$PWD/../stack/apps/pdf/portable/friends/core-rs"
export PATH="$(rustup run stable rustc --print sysroot)/bin:$HOME/.cargo/bin:$PATH"
export ANDROID_NDK_HOME="${ANDROID_NDK_HOME:-$(ls -d "$HOME"/Library/Android/sdk/ndk/* | sort -V | tail -1)}"
export CARGO_TARGET_DIR="$PWD/out/szchat-device"
opts=(--manifest-path "$PWD/SZChat/tests/device/Cargo.toml" --locked --config "$core/phone.toml")
python3 .agents/skills/process-inbox/scripts/workspace.py build-wait
cargo build "${opts[@]}"
python3 .agents/skills/process-inbox/scripts/workspace.py build-wait
cd SZChat/tests/device
cargo ndk --platform 29 -t arm64-v8a build "${opts[@]}" --bin qa-peer
