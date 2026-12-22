#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/Bridge"
export PATH="$(dirname "$(rustup which rustc)"):$PATH"
export IPHONEOS_DEPLOYMENT_TARGET=17.0
# Keep C and assembly in the Rust archive on the same simulator OS as Swift.
export CFLAGS_aarch64_apple_ios_sim="${CFLAGS_aarch64_apple_ios_sim:-} -target arm64-apple-ios17.0-simulator"
F=../../../stack/apps/pdf/portable/friends
flags=()
if [[ "${LOCAL_ONLY:-0}" == 1 ]]; then flags+=(--no-default-features); fi
cargo build --target "${RUST_TARGET:-aarch64-apple-ios-sim}" --locked --config "$F/core-rs/phone.toml" "${flags[@]+"${flags[@]}"}"
