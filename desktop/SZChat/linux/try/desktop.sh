#!/usr/bin/env bash
# A desktop without a screen, for the tries: desktop.sh <command…>. Everything is in a throwaway home folder.
set -euo pipefail
export DISPLAY=:9 XDG_SESSION_TYPE=x11 XDG_CURRENT_DESKTOP=XFCE QT_ACCESSIBILITY=1 QT_LINUX_ACCESSIBILITY_ALWAYS_ON=1 LANG=en_US.UTF-8
export SHOTS=$PWD/shots NOTICES=$PWD/shots/notices.txt HOME=$PWD/home XDG_RUNTIME_DIR=$PWD/home/run
unset XDG_CONFIG_HOME XDG_DATA_HOME XDG_CACHE_HOME
mkdir -p "$SHOTS" "$HOME/Downloads" "$XDG_RUNTIME_DIR"; chmod 700 "$XDG_RUNTIME_DIR"
Xvfb :9 -screen 0 1360x860x24 >/dev/null 2>&1 &
sleep 2
exec dbus-run-session -- bash -c '
  eval "$(printf pass | gnome-keyring-daemon --unlock --components=secrets)"
  pulseaudio --start --exit-idle-time=-1 -n -L "module-native-protocol-unix" -L "module-null-sink sink_name=quiet" -L "module-always-sink" || echo "no sound server"
  pactl set-default-source quiet.monitor || true
  gsettings set org.gnome.desktop.interface toolkit-accessibility true 2>/dev/null || true
  xfce4-session >/dev/null 2>&1 &
  sleep 8
  dbus-monitor "interface=org.freedesktop.Notifications" > "$NOTICES" 2>/dev/null &
  "$@"' try "$@"
