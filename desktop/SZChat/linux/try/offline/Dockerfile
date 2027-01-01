ARG BASE_IMAGE=ubuntu:22.04
FROM ${BASE_IMAGE}

RUN apt-get -qq update \
    && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
        ca-certificates coreutils dbus fonts-dejavu-core libasound2 libegl1 libfontconfig1 \
        libgl1 libglib2.0-0 libopengl0 libpulse0 libwayland-client0 libx11-xcb1 \
        libxcb-cursor0 libxcb-icccm4 libxcb-image0 libxcb-keysyms1 libxcb-randr0 \
        libxcb-render-util0 libxcb-shape0 libxcb-xinerama0 libxcb-xkb1 libxkbcommon-x11-0 \
        python3 xauth xdotool xvfb \
    && rm -rf /var/lib/apt/lists/*
