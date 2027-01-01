#!/usr/bin/env bash
set -euo pipefail

if [[ $# != 2 || ! -S ${1:-} || ! ${2:-} =~ ^sha256:[0-9a-f]{64}$ ]]; then
    printf '%s\n' 'Usage: bash launch.sh /absolute/path/to/local-docker.sock sha256:<local-image-id>' >&2
    exit 2
fi
if [[ $1 != /* ]]; then
    printf '%s\n' 'Use the absolute path to the authorized local Docker socket.' >&2
    exit 2
fi

here=$(cd "$(dirname "$0")" && pwd -P)
package=$(cd "$here/../../../linux-1/package" && pwd -P)/SZChat-linux-x64.AppImage
if [[ ! -f "$package" || "$here" == *,* || "$package" == *,* ]]; then
    printf '%s\n' 'The archived input and harness must have ordinary local bind-mount paths.' >&2
    exit 2
fi

unset DOCKER_CONTEXT DOCKER_HOST DOCKER_TLS_VERIFY DOCKER_CERT_PATH
docker=(docker --host "unix://$1")
image=$("${docker[@]}" image inspect --format '{{.Os}}/{{.Architecture}}{{if .Config.Volumes}} volumes{{end}}' "$2")
if [[ "$image" != 'linux/amd64' ]]; then
    printf '%s\n' 'Use a local Linux amd64 image with no image-declared volumes.' >&2
    exit 2
fi
exec "${docker[@]}" run --rm --init --pull=never --platform=linux/amd64 --no-healthcheck \
    --network=none --ipc=private --read-only --cap-drop=ALL --security-opt=no-new-privileges \
    --user=1000:1000 --hostname=sz-linux-smoke --pids-limit=128 \
    --tmpfs /tmp:rw,exec,nosuid,nodev,mode=1777,size=1g \
    --mount "type=bind,source=$package,target=/archive.AppImage,readonly" \
    --mount "type=bind,source=$here/smoke.py,target=/smoke.py,readonly" \
    --entrypoint /usr/bin/env "$2" -i PATH=/usr/bin:/bin LC_ALL=C.UTF-8 \
    /usr/bin/timeout --kill-after=10s 180s /usr/bin/python3 -IB /smoke.py
