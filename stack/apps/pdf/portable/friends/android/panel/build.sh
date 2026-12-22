#!/bin/bash
# Builds Friends' panel page for Android apps into apps/pdf/portable/build/friends/android/panel (or $1): index.html,
# panel.js and panel.css, which the Android library ships as its assets (../tools/vendor.sh copies them into an app).
# Needs node and apps/3d's dependencies (npm ci in apps/3d of this checkout or of the repository's main checkout).
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
mono=$(cd "$here/../../../../../.." && pwd)
out=${1:-$mono/apps/pdf/portable/build/friends/android/panel}
modules=$mono/apps/3d/node_modules
if [ ! -d "$modules/vite" ]; then
    main=$(cd "$(git -C "$mono" rev-parse --git-common-dir)/.." && pwd)
    modules=$main/apps/3d/node_modules
fi
[ -d "$modules/vite" ] || { echo "install apps/3d's dependencies (npm ci) in $mono or its main checkout" >&2; exit 1; }
SZF_PANEL_SRC="$mono/apps/3d/src/friends" SZF_NODE_MODULES="$modules" SZF_PANEL_OUT="$out" \
    node "$modules/vite/bin/vite.js" build --config "$here/vite.config.mjs" --logLevel warn
ls -l "$out"
