#!/usr/bin/env bash
# One file that runs without installing anything: package.sh <build folder> <helper> <Qt folder> <output folder> <tools folder>
# The tools folder has appimagetool and the runtime that starts the file.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
built=$1 helper=$2 qt=$3 output=$4 tools=$5
app=$output/AppDir
rm -rf -- "$output/AppDir"
mkdir -p "$app/usr/bin" "$app/usr/lib" "$app/usr/plugins" "$app/usr/share/tessdata" "$app/usr/share/licenses/szchat"
cp "$(find "$built" -name szchat -type f -perm -u+x | head -1)" "$app/usr/bin/szchat"
cp "$helper" "$app/usr/bin/szchat-helper"
chmod 755 "$app/usr/bin/"*
printf '[Paths]\nPrefix = ..\nPlugins = plugins\n' > "$app/usr/bin/qt.conf"
for kind in platforms/libqxcb.so platforms/libqwayland-generic.so platforms/libqwayland-egl.so platforms/libqoffscreen.so \
    platformthemes/libqxdgdesktopportal.so platforminputcontexts tls/libqopensslbackend.so imageformats iconengines xcbglintegrations \
    wayland-shell-integration wayland-decoration-client wayland-graphics-integration-client; do
    [ -e "$qt/plugins/$kind" ] || { echo "not in Qt: $kind"; continue; }
    mkdir -p "$app/usr/plugins/$(dirname "$kind")"
    cp -R "$qt/plugins/$kind" "$app/usr/plugins/$kind"
done
rm -f "$app/usr/plugins/imageformats/libqpdf.so" "$app/usr/plugins/platforminputcontexts/libqtvirtualkeyboardplugin.so"
# What every desktop has, and what has to fit the person's graphics driver, stays out.
out='^(ld-linux.*|lib(c|m|dl|rt|pthread|resolv|util|stdc\+\+|gcc_s|z|GL|EGL|GLX|GLdispatch|OpenGL|drm|gbm|glapi|X11|X11-xcb|xcb|Xau|Xdmcp|expat|fontconfig|freetype|dbus-1|glib-2\.0|gthread-2\.0|gobject-2\.0|gio-2\.0|gmodule-2\.0|asound|pulse|systemd|com_err|gpg-error|wayland-client))\.so.*$'
crypto=$(ldconfig -p | awk '/libssl\.so\.3 .*x86-64/ {print $NF; exit}')
cp -L "$crypto" "$(dirname "$crypto")/libcrypto.so.3" "$app/usr/lib/"
export LD_LIBRARY_PATH="$qt/lib"
while :; do
    before=$(ls "$app/usr/lib" | wc -l)
    find "$app/usr" -type f \( -name '*.so*' -o -path '*/bin/szchat*' \) -print0 | xargs -0 -n1 ldd 2>/dev/null \
        | awk '/=> \// {print $1, $3} /not found/ {print "MISSING", $1 > "/dev/stderr"}' | sort -u | while read -r name path; do
        [[ $name =~ $out ]] || [ -e "$app/usr/lib/$name" ] || cp -L "$path" "$app/usr/lib/$name"
    done
    [ "$before" = "$(ls "$app/usr/lib" | wc -l)" ] && break
done
unset LD_LIBRARY_PATH
chmod 755 "$app/usr/lib/"*
for file in "$app/usr/lib/"*.so*; do patchelf --set-rpath '$ORIGIN' "$file"; done
find "$app/usr/plugins" -name '*.so' -exec patchelf --set-rpath '$ORIGIN/../../lib' {} +
patchelf --set-rpath '$ORIGIN/../lib' "$app/usr/bin/szchat"
strip --strip-unneeded "$app/usr/bin/szchat"
for language in eng chi_sim chi_tra jpn fra deu spa rus; do
    cp "$(dpkg -L "tesseract-ocr-${language//_/-}" | grep "/$language.traineddata$")" "$app/usr/share/tessdata/"
done
cp "$here/../../LICENSE" "$here/../../LEGAL" "$here/../licenses-linux.txt" "$app/usr/share/licenses/szchat/"
cp "$here/../../../stack/apps/pdf/portable/friends/core-rs/BITCHAT-NOTICES.txt" "$app/usr/share/licenses/szchat/"
id=app.shenzhen.szchat
cat > "$app/$id.desktop" <<D
[Desktop Entry]
Type=Application
Name=SZ Chat
Comment=Messages and calls with friends
Exec=szchat --open %u
Icon=$id
Terminal=false
Categories=Network;InstantMessaging;Qt;
StartupWMClass=$id
MimeType=x-scheme-handler/szchat;
D
rsvg-convert -w 256 -h 256 "$here/../launcher.svg" -o "$app/$id.png"
cp "$app/$id.png" "$app/.DirIcon"
ln -s usr/bin/szchat "$app/AppRun"
for needed in usr/plugins/platforms/libqxcb.so usr/plugins/platforms/libqwayland-generic.so usr/plugins/tls/libqopensslbackend.so \
    usr/plugins/imageformats/libqwebp.so usr/plugins/iconengines/libqsvgicon.so usr/lib/libicui18n.so.73 usr/lib/libssl.so.3 \
    usr/plugins/platforminputcontexts/libibusplatforminputcontextplugin.so usr/plugins/platformthemes/libqxdgdesktopportal.so; do
    [ -e "$app/$needed" ] || { echo "Missing from the package: $needed" >&2; exit 1; }
done
ARCH=x86_64 "$tools/appimagetool" --appimage-extract-and-run --no-appstream --runtime-file "$tools/runtime" \
    "$app" "$output/SZChat-linux-x64.AppImage"
chmod 755 "$output/SZChat-linux-x64.AppImage"
(cd "$output" && sha256sum SZChat-linux-x64.AppImage | tee SZChat-linux-x64.sums)
ls -la "$output"
du -sh "$app/usr/"* "$app/usr/lib/"* | sort -h | tail -12
