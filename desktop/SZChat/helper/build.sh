#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
output=$1
args=()
case "$2" in
    ON|1|TRUE) args+=(--no-default-features); mode=local-only ;;
    OFF|0|FALSE) mode=online ;;
    *) echo "Unknown SZCHAT_LOCAL_ONLY value" >&2; exit 2 ;;
esac
if command -v rustup >/dev/null; then
    export PATH="$(dirname "$(rustup which rustc)"):$PATH"
fi
export CARGO_TARGET_DIR="${output}-helper"
export SZFRIENDS_HELPER_BUILD="${3:?Missing SZCHAT_BUILD}"
export SZFRIENDS_HELPER_VERSION="${4:?Missing PROJECT_VERSION}"
# Redact checkout and Cargo registry paths embedded in Rust diagnostics and
# native dependencies. A target cfg joins the stack's arm64 crypto flags.
if [[ -n "${HOME:-}" && "$HOME" != / ]]; then
    remap=$(python3 -c 'import json, os; print(json.dumps("--remap-path-prefix=" + os.environ["HOME"] + "=/build", ensure_ascii=False))')
    args+=(--config "target.'cfg(unix)'.rustflags=[$remap]")
    export CFLAGS="${CFLAGS:+$CFLAGS }-ffile-prefix-map=$HOME=/build"
    export CXXFLAGS="${CXXFLAGS:+$CXXFLAGS }-ffile-prefix-map=$HOME=/build"
fi
python3 .agents/skills/process-inbox/scripts/workspace.py build-wait
cargo build --locked --release --manifest-path SZChat/helper/Cargo.toml \
    --config ../stack/apps/pdf/portable/friends/core-rs/.cargo/config.toml "${args[@]+"${args[@]}"}"
binary="$CARGO_TARGET_DIR/release/szchat-helper"
[[ "$("$binary" --version)" == "szchat-helper $SZFRIENDS_HELPER_VERSION $mode" ]]
cmake -E copy_if_different "$binary" "$output/szchat-helper"
