#!/usr/bin/env bash
set -euo pipefail

if [[ $# != 5 ]]; then
    printf '%s\n' 'Linux trial needs the local Docker socket, image ID, stage, pin hash and candidate run metadata.' >&2
    exit 2
fi
here=$(cd -- "$(dirname -- "$0")" && pwd -P)
if ! python3 -IB - "$3/trial-pins.json" "$4" "$5" >/dev/null 2>&1 <<'PY'
import hashlib
import json
from pathlib import Path
import sys

pin_file, pin_hash, run_file = sys.argv[1:]
source = Path(pin_file).read_bytes()
if hashlib.sha256(source).hexdigest() != pin_hash:
    raise SystemExit(1)
pin = json.loads(source)
run = json.loads(Path(run_file).read_bytes())
if (run["databaseId"], run["headSha"], run["headBranch"], run["workflowName"],
        run["status"], run["conclusion"], run["event"]) != (
        pin["candidate_run"], pin["candidate_commit"], "linux-port", "Linux",
        "completed", "success", "push"):
    raise SystemExit(1)
PY
then
    printf '%s\n' 'Linux packaging run and reviewed artifact pin did not match.' >&2
    exit 1
fi
if ! output=$(bash "$here/launch.sh" "$1" "$2" "$3" "$4" 2>/dev/null); then
    printf '%s\n' 'Linux offline parity trial failed.' >&2
    exit 1
fi
expected=$(printf '%s\n' \
    'Both pinned Linux AppImage digests verified.' \
    'Candidate started, connected to its helper, and retained build 99 geometry and identity.' \
    'Linux Qt Cancel center, corner, RTL and keyboard passed.')
if [[ "$output" != "$expected" ]]; then
    printf '%s\n' 'Linux offline parity trial milestones did not match.' >&2
    exit 1
fi
printf '%s\n' "$expected"
