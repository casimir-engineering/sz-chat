#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
work="$(mktemp -d /tmp/szchat-ipc.XXXXXX)"
work="$(cd "$work" && pwd -P)"
trap 'rm -rf "$work"' EXIT
umask 077
source=FriendsClientIpcTest
scenarios=(normal invalid oversize peer symlink)
if [[ "${1:-}" == "--local" ]]; then
  source=FriendsClientLocalTest
  scenarios=(local local-with-a-long-directory-name-to-cover-fallback-unix-socket-address-selection)
  cp out/szchat-local/szchat-helper "$work/szchat-helper"
  [[ "$("$work/szchat-helper" --version)" == "szchat-helper "*' local-only' ]] || exit 2
fi
moc="$(pkg-config --variable=libexecdir Qt6Core)/moc"
[[ -x "$moc" ]] || moc="$(command -v moc6 || command -v moc)"
python3 .agents/skills/process-inbox/scripts/workspace.py build-wait
"$moc" -f"$PWD/SZChat/FriendsClient.h" SZChat/FriendsClient.h -o "$work/moc.cpp"
python3 .agents/skills/process-inbox/scripts/workspace.py build-wait
"${CXX:-c++}" -g -std=c++20 -Wall -Wextra -Werror -DSZCHAT_LOCAL_ONLY \
  "SZChat/tests/$source.cpp" SZChat/FriendsClient.cpp "$work/moc.cpp" \
  $(pkg-config --cflags --libs Qt6Core Qt6Network) -o "$work/test"
if [[ "$source" == FriendsClientIpcTest ]]; then cp "$work/test" "$work/szchat-helper"; fi
for scenario in "${scenarios[@]}"; do
  mkdir "$work/$scenario"
  CFFIXED_USER_HOME="$work/$scenario" HOME="$work/$scenario" XDG_DATA_HOME="$work/$scenario/data" SZCHAT_IPC_FIXTURE="$scenario" \
    SZCHAT_FIXTURE_ROOT="$work" SZFRIENDS_STATE_DIR=/bogus SZFRIENDS_DOWNLOADS_DIR=/bogus \
    FRIENDS_HOST=bogus "$work/test"
  echo "$scenario passed"
done
