#!/usr/bin/env bash
set -euo pipefail

if [[ $# != 4 || ${1:-} != /* || ! -S ${1:-} || ! ${2:-} =~ ^sha256:[0-9a-f]{64}$ ||
      ! ${4:-} =~ ^[0-9a-f]{64}$ ]]; then
    printf '%s\n' 'Usage: launch.sh /absolute/local/docker.sock sha256:image-id private-stage pin-hash' >&2
    exit 2
fi
stage=$(cd -- "$3" && pwd -P)
if [[ "$stage" == *,* || $(stat -c %a -- "$stage") != 700 ]]; then
    printf '%s\n' 'Expected mode 0700 on the private stage.' >&2
    exit 2
fi

inputs=(archive.AppImage candidate.AppImage smoke.py upgrade.py cancel-fixture trial-pins.json)
for input in "${inputs[@]}"; do
    if [[ ! -f "$stage/$input" || -L "$stage/$input" || $(stat -c %a -- "$stage/$input") != 444 ]]; then
        printf '%s\n' 'A read-only trial input is missing or has the wrong permissions.' >&2
        exit 2
    fi
done
if [[ $(sha256sum "$stage/trial-pins.json" | cut -d ' ' -f 1) != "$4" ]]; then
    printf '%s\n' 'The approved artifact pin changed.' >&2
    exit 2
fi
if [[ $(sha256sum "$stage/upgrade.py" | cut -d ' ' -f 1) != 345345a5aae30ef17c3579f4ee116c672b8288319f4347b59bdadc183134b26f ]]; then
    printf '%s\n' 'The reviewed upgrade trial source changed.' >&2
    exit 2
fi

unset DOCKER_CONTEXT DOCKER_HOST DOCKER_TLS_VERIFY DOCKER_CERT_PATH
docker=(docker --host "unix://$1")
image=$("${docker[@]}" image inspect --format '{{.Os}}/{{.Architecture}}{{if .Config.Volumes}} volumes{{end}}' "$2")
[[ "$image" == linux/amd64 ]]
mounts=()
for input in "${inputs[@]}"; do
    mounts+=(--mount "type=bind,source=$stage/$input,target=/$input,readonly")
done
exec "${docker[@]}" run --rm --init --pull=never --platform=linux/amd64 --no-healthcheck \
    --network=none --ipc=private --read-only --cap-drop=ALL --security-opt=no-new-privileges \
    --user=1000:1000 --hostname=sz-linux-parity --pids-limit=128 \
    --tmpfs /tmp:rw,exec,nosuid,nodev,mode=1777,size=2g "${mounts[@]}" \
    --entrypoint /usr/bin/env "$2" -i PATH=/usr/bin:/bin LC_ALL=C.UTF-8 "SZCHAT_TRIAL_PIN_SHA=$4" \
    /usr/bin/timeout --kill-after=10s 270s /usr/bin/python3 -IB /upgrade.py
