#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
case "${SZCHAT_LOCAL_ONLY:-0}" in
    0) local_only=OFF; output="$PWD/out/szchat" ;;
    1) local_only=ON; output="$PWD/out/szchat-local" ;;
    *) echo "Use SZCHAT_LOCAL_ONLY=0 or 1." >&2; exit 2 ;;
esac
qmake="$(command -v qmake6 || command -v qmake)"
args=(-DSZCHAT_DESKTOP=ON -DSZCHAT_LOCAL_ONLY="$local_only" -DCMAKE_BUILD_TYPE=Release
    -DCMAKE_PREFIX_PATH="$("$qmake" -query QT_INSTALL_PREFIX)")
if [[ "$(uname -s)" = Darwin ]]; then
    qtlib="$("$qmake" -query QT_INSTALL_LIBS)"
    minos=$(xcrun vtool -show-build "$qtlib/QtSvg.framework/QtSvg" | awk '/minos/ { print $2; exit }')
    args+=(-DCMAKE_OSX_ARCHITECTURES="$(uname -m)" -DCMAKE_OSX_DEPLOYMENT_TARGET="${minos:-14.0}")
fi
python3 .agents/skills/process-inbox/scripts/workspace.py build-wait
cmake -S . -B "$output" -G Ninja "${args[@]}"
python3 .agents/skills/process-inbox/scripts/workspace.py build-wait
cmake --build "$output" --parallel "${CMAKE_BUILD_PARALLEL_LEVEL:-6}"
if [[ "$(uname -s)" = Darwin ]]; then
    python3 SZChat/deploy-mac.py "$output" "$("$qmake" -query QT_INSTALL_BINS)/macdeployqt"
    python3 SZChat/helper/verify-bundle.py "$output" "$output/SZ Chat.app"
else
    printf 'Built %s\n' "$output/szchat"
fi
