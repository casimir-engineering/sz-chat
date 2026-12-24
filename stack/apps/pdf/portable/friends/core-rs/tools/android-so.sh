#!/bin/bash
# libszfriends_android.so: Shenzhen Friends for an Android app without Tauri (crates/szfriends-android,
# ../docs/android-embedding.md), built as a phone app builds the core: the workspace's phone profile (opt-level z,
# fat LTO, aborting panics) and phone.toml (the bundled SQLite's flags, the ciphers' arm64 backends, packed
# relocations), linked by the NDK's API 24 clang through cargo-ndk.
#
#   android-so.sh [abi ...]   default: arm64-v8a; also x86_64 (the emulator), armeabi-v7a, x86
#
# Writes <out>/<abi>/libszfriends_android.so, out being $SZFRIENDS_ANDROID_OUT or
# apps/pdf/portable/build/friends/android/jniLibs (the jniLibs folder the app's Gradle module points at), and prints
# each library's size in bytes and MB, and after gzip -9 (close to what an APK's deflate stores).
# Test builds only, never a release: SZFRIENDS_TEST_HOMES=1 honours the app's Config.testHome, SZFRIENDS_TEST_NETSIM=1
# compiles in the network-conditions tool (core-rs/README.md § Network conditions).
# SZ Chat's builds only: SZFRIENDS_FEEDBACK=1 compiles in its feedback channel (sz-messenger/feedback/PROTOCOL.md).
# SZFRIENDS_TRANSLATE=1 its translation of messages.

set -euo pipefail

here=$(cd "$(dirname "$0")/.." && pwd)
friends=$(cd "$here/.." && pwd)
build=$(cd "$friends/.." && pwd)/build/friends
out=${SZFRIENDS_ANDROID_OUT:-$build/android/jniLibs}
# rustup's own cargo and rustc: a Homebrew Rust earlier on PATH has no Android standard library.
toolchain=$(rustup run stable rustc --print sysroot)
export PATH="$toolchain/bin:$PATH" RUSTC="$toolchain/bin/rustc"
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$build/core-rs/android-target}
export ANDROID_NDK_HOME=${ANDROID_NDK_HOME:-$(ls -d "$HOME"/Library/Android/sdk/ndk/* 2>/dev/null | sort -V | tail -1)}

features=()
[ "${SZFRIENDS_TEST_HOMES:-}" != 1 ] || features+=(test-homes)
[ "${SZFRIENDS_TEST_NETSIM:-}" != 1 ] || features+=(netsim)
[ "${SZFRIENDS_FEEDBACK:-}" != 1 ] || features+=(feedback)
[ "${SZFRIENDS_TRANSLATE:-}" != 1 ] || features+=(translate)
feature_flags=()
[ ${#features[@]} -eq 0 ] || feature_flags=(--features "$(IFS=,; echo "${features[*]}")")

abis=("${@:-arm64-v8a}")
targets=()
for abi in "${abis[@]}"; do
    case "$abi" in
    arm64-v8a | armeabi-v7a | x86_64 | x86) targets+=(-t "$abi") ;;
    *) echo "unknown ABI: $abi" >&2; exit 2 ;;
    esac
done

# cargo-ndk copies every shared library the build made (iroh's crates make their own): only Friends' goes to the app.
staged="$CARGO_TARGET_DIR/jniLibs"
rm -f "$staged"/*/*.so
# Keep local checkout and Cargo registry paths out of distributed libraries.
# A target-specific flag preserves the CPU and linker settings in phone.toml.
export CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS="${CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS:-} --remap-path-prefix=$HOME=/build"
export CFLAGS_aarch64_linux_android="${CFLAGS_aarch64_linux_android:--fno-asynchronous-unwind-tables -fno-unwind-tables} -ffile-prefix-map=$HOME=/build"
export CXXFLAGS_aarch64_linux_android="${CXXFLAGS_aarch64_linux_android:-} -ffile-prefix-map=$HOME=/build"
cargo ndk --platform 24 "${targets[@]}" -o "$staged" build --profile phone --locked -p szfriends-android \
    --manifest-path "$here/Cargo.toml" --config "$here/phone.toml" ${feature_flags[@]+"${feature_flags[@]}"}

for abi in "${abis[@]}"; do
    mkdir -p "$out/$abi"
    so="$out/$abi/libszfriends_android.so"
    cp "$staged/$abi/libszfriends_android.so" "$so"
    bytes=$(stat -f %z "$so")
    deflated=$(gzip -9 -c "$so" | wc -c | tr -d ' ')
    awk -v a="$abi" -v b="$bytes" -v d="$deflated" \
        'BEGIN { printf "%-12s %10d bytes  %5.2f MB   gzip -9: %9d bytes  %5.2f MB\n", a, b, b / 1e6, d, d / 1e6 }'
done
