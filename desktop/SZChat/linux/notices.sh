#!/usr/bin/env bash
# The licenses of the libraries from the build machine that go into the package, for the end of licenses-linux.txt.
set -euo pipefail
for package in libssl3 libtesseract4 liblept5 libwebrtc-audio-processing1 libarchive13 libpng16-16 libjpeg-turbo8 libgif7 libtiff5 \
    libwebp7 libopenjp2-7 libzstd1 liblzma5 libjbig0 libdeflate0 libxcb-cursor0 libxkbcommon0 libxml2 libnettle8 tesseract-ocr-eng; do
    file=/usr/share/doc/$package/copyright
    [ -f "$file" ] && printf '\n\n\n%s\n\n' "$package" && cat "$file"
done
printf '\n\n\nFFmpeg (libavformat, libavcodec, libswresample, libavutil), version 7.1.5\nhttps://ffmpeg.org\n\n'
cat /usr/share/common-licenses/LGPL-2.1
printf '\n\n\nminiaudio, version 0.11.25\nhttps://github.com/mackron/miniaudio\nLicense: public domain or MIT No Attribution. Copyright 2025 David Reid\n'
