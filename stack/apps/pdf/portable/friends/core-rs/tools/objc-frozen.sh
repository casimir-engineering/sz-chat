#!/bin/bash
# The Objective-C side of the interop checks after the Mac switched to the Rust helper (ADR 0028 stage 1d): the
# Objective-C helper's code, frozen as it was when service/ was deleted, built in a git worktree of its own, with this
# tree's test peers (tools/objc-vectors, tools/objc-session-peer, tools/objc-dc-peer, tests/nat-emulator/SZFNATPeer.m,
# the dropdown e2e's helper main in tests/e2e) compiled against it. Released Macs still run that helper, so the Rust
# core is checked against it as before; only the peers' own sources change here.
#
#   friends/core-rs/tools/objc-frozen.sh <output directory>
#
# The frozen commit is the parent of the commit that deleted service/helper/main.m (HEAD while it still exists);
# SZFRIENDS_OBJC_REF names another (a release tag such as pdf/26.12.4-1, to check against what people run). The
# worktree is <output>/released/src-<commit>, made once, as tools/released-peers.sh makes its own; the binaries go to
# <output>/objc-frozen/. Builds only; runs and installs nothing. Remove a worktree with
# `git worktree remove <output>/released/src-<commit>`.

set -euo pipefail

out=${1:?usage: objc-frozen.sh <output directory>}
friends=$(cd "$(dirname "$0")/../.." && pwd)
mkdir -p "$out"
out=$(cd "$out" && pwd)

ref=${SZFRIENDS_OBJC_REF:-}
if [ -z "$ref" ]; then
    deleted=$(git -C "$friends" log -1 --format=%H --diff-filter=D -- service/helper/main.m)
    ref=${deleted:+$deleted^}
    ref=${ref:-HEAD}
fi
commit=$(git -C "$friends" rev-parse --verify "$ref^{commit}")
tree=$out/released/src-$commit
if [ ! -d "$tree/apps/pdf/portable" ]; then
    mkdir -p "$out/released"
    git -C "$friends" worktree add --detach "$tree" "$commit" >&2
fi
[ -f "$tree/apps/pdf/portable/friends/service/helper/main.m" ] ||
    { echo "objc-frozen: $ref ($commit) has no Objective-C helper" >&2; exit 2; }

bin=$out/objc-frozen
mkdir -p "$bin"
echo "objc-frozen: the Objective-C helper at ${commit:0:10}, this tree's peers" >&2
# A make of its own: none of this make's command-line variables reach the frozen tree.
env -u MAKEFLAGS -u MFLAGS -u MAKELEVEL make -C "$tree/apps/pdf/portable" -j "$(sysctl -n hw.ncpu)" \
    -f Makefile -f "$friends/core-rs/tools/objc-frozen-export.make" \
    FRIENDS_HELPER_IMPL=objc FRIENDS_OBJC_PEERS="$friends" FRIENDS_OBJC_EXPORT="$bin" \
    FRIENDS_VECTORS_TOOL_DIR="$friends/core-rs/tools/objc-vectors" \
    FRIENDS_SESSION_PEER_DIR="$friends/core-rs/tools/objc-session-peer" \
    friends-objc-export >&2
printf '%s\n' "$commit" > "$bin/commit"
