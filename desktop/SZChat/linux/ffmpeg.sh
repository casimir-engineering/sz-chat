#!/usr/bin/env bash
# FFmpeg 7.1.5 with only what voice messages need: linux/ffmpeg.sh <where to put it>
set -euo pipefail
target=$1
work=$(mktemp -d)
git -C "$work" init -q
git -C "$work" fetch -q --depth 1 https://github.com/FFmpeg/FFmpeg.git 3a0867c2bfda4a4d4309ca1a8cbdc6175e67f587
git -C "$work" checkout -q FETCH_HEAD
cd "$work"
./configure --prefix="$target" --enable-static --disable-shared --enable-pic --disable-autodetect --disable-x86asm \
    --disable-programs --disable-doc --disable-network --disable-everything --disable-avdevice --disable-avfilter --disable-swscale \
    --enable-encoder=aac --enable-decoder=aac,mp3float,opus,vorbis,flac,alac,amrnb,amrwb,pcm_s16le,pcm_s16be,pcm_f32le,pcm_u8 \
    --enable-parser=aac,mpegaudio,opus,vorbis,flac --enable-bsf=aac_adtstoasc \
    --enable-demuxer=mov,ogg,mp3,aac,wav,caf,flac,amr,matroska --enable-muxer=ipod --enable-protocol=file >/dev/null
make -s -j"$(nproc)"
make -s install
