#!/usr/bin/env bash
set -euo pipefail
umask 077

here=$(cd -- "$(dirname -- "$0")" && pwd -P)
work=$1
source=$work/source
archive=$work/archive/SZChat-linux-x64.AppImage
version=0.5.0

printf '%s\n' 'Linux updater preparation phase: input verification.' >&3
[[ $(git -C "$source" rev-parse HEAD) == 20a974ac3dad1f85399ed7c4d2a17747754e2cb0 ]]
[[ -z $(git -C "$source" status --porcelain) && -f "$archive" && ! -L "$archive" ]]
cd "$here"
sha256sum --strict --check --status <<'PINS'
d6624c6a8353af7ff0be25fa939ea9331b22aaddce1fc83312cab60cebf02f7c  package.patch
fb56bbd356e53c5e3f1787a4d394c0f5d627b7846500e62acbd515377032b334  extract.patch
a6a68015d432a89d7d24490f9fd3cc55ba1e54269f5ffed30f84e1e67fba1f40  feed-tools.patch
PINS
printf '%s  %s\n' 3802d722f28d05a8108f939beab187d0d19a9bfe032c94c74d5eea9d42305ce6 "$archive" |
    sha256sum --strict --check --status
for patch in package.patch extract.patch feed-tools.patch; do
    git -C "$source" apply --whitespace=error-all "$here/$patch"
done

key=$(mktemp "$work/signing-key.XXXXXXXX")
trap 'rm -f -- "$key"' EXIT
public=$work/public.pem
openssl ecparam -name prime256v1 -genkey -noout -out "$key"
openssl pkey -in "$key" -pubout -out "$public"
public_der=$(openssl pkey -pubin -in "$public" -outform DER | openssl base64 -A)

desktop=$source/desktop
mkdir -m 700 "$work/helper" "$work/build" "$work/packages" "$work/package-output"
"$desktop/SZChat/linux/notices.sh" >> "$desktop/SZChat/licenses-linux.txt"
for build in 99 100; do
    printf 'Linux updater preparation phase: build %s helper.\n' "$build" >&3
    "$desktop/SZChat/helper/build.sh" "$work/helper" OFF "$build" "$version"
    strip --strip-unneeded "$work/helper/szchat-helper"
    printf 'Linux updater preparation phase: build %s configure.\n' "$build" >&3
    CC=clang-18 CXX=clang++-18 cmake -S "$desktop" -B "$work/build" -G Ninja \
        -DSZCHAT_DESKTOP=ON -DCMAKE_BUILD_TYPE=Release -DSZCHAT_HELPER_READY=ON \
        -DCMAKE_CXX_SCAN_FOR_MODULES=OFF -DSZCHAT_FFMPEG="$GITHUB_WORKSPACE/ffmpeg" \
        -DSZCHAT_LINUX_UPDATE_TRIAL=ON "-DSZCHAT_TEST_BUILD=$build" \
        "-DSZCHAT_LINUX_UPDATE_TRIAL_KEY=$public_der"
    printf 'Linux updater preparation phase: build %s compile.\n' "$build" >&3
    cmake --build "$work/build" --target SZChat --parallel 3
    printf 'Linux updater preparation phase: build %s AppImage.\n' "$build" >&3
    output=$work/packages/$build
    mkdir -m 700 "$output"
    "$desktop/SZChat/linux/package.sh" "$work/build" "$work/helper/szchat-helper" \
        "$QT_ROOT_DIR" "$work/package-output" "$work/tools" --updater-trial
    mv -- "$work/package-output/"SZChat-linux-x64-updater-trial.{AppImage,sums} "$output/"
    (cd "$output" && sha256sum --strict --check --status SZChat-linux-x64-updater-trial.sums)
done

candidate=$work/packages/100/SZChat-linux-x64-updater-trial.AppImage
packager=$source/updates/package_release.py
printf '%s\n' 'Linux updater preparation phase: sign and verify feeds.' >&3
for outcome in replacement recovery; do
    artifact=$candidate
    if [[ "$outcome" == recovery ]]; then artifact=$archive; fi
    feed=$work/$outcome/appimage-trial
    python3 -EsB "$packager" --stage "$feed" --key "$key" --platform linux-x64 \
        --build 100 --version "$version" --artifact "$artifact" --notes 'Offline updater trial.'
    python3 -EsB "$packager" --stage "$feed" --verify --public-key "$public" --platform linux-x64
done
