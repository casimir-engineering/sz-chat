// window.shenzhenFriends for an Android app (the library, ../plugin): the FriendsBridge Friends' panel calls (apps/3d/src/friends/bridge.ts),
// answered by the library's Kotlin (PanelBridge.kt) through its JavaScript interface
// `SZFriendsAndroid`. Every call carries a number; Kotlin answers with window.__szf.done(number, ok, json).
// Events (status, snapshots, badge, open) come through window.__szf.event(json).
import type { FriendsBridge, FriendsEvent } from "@friends/bridge";

type Native = {
  call(id: number, method: string, args: string): void;
  settingsJoin?(open: boolean): void;
};
declare global {
  interface Window {
    SZFriendsAndroid?: Native;
    __szf?: {
      done(id: number, ok: boolean, json: string): void;
      event(json: string): void;
    };
  }
}

const native = window.SZFriendsAndroid;
const listeners = new Set<(event: FriendsEvent) => void>();
const waiting = new Map<number, { resolve(v: unknown): void; reject(e: unknown): void }>();
let next = 1;

export function call<T>(method: string, args: unknown = {}): Promise<T> {
  if (!native) return Promise.reject(new Error("Friends isn't available"));
  const id = next++;
  return new Promise<T>((resolve, reject) => {
    waiting.set(id, { resolve: resolve as (v: unknown) => void, reject });
    native.call(id, method, JSON.stringify(args ?? {}));
  });
}

export function dispatch(event: FriendsEvent) {
  for (const listener of listeners) {
    try {
      listener(event);
    } catch {
      /* One listener's error must not stop another. */
    }
  }
}

window.__szf = {
  done(id, ok, json) {
    const entry = waiting.get(id);
    if (!entry) return;
    waiting.delete(id);
    let value: unknown = null;
    try {
      value = JSON.parse(json);
    } catch {
      value = null;
    }
    if (ok) entry.resolve(value);
    else entry.reject(new Error(typeof value === "string" ? value : "failed"));
  },
  event(json) {
    try {
      dispatch(JSON.parse(json));
    } catch {
      /* Not an event. */
    }
  },
};

function bytesOf(base64: string): Uint8Array {
  const text = atob(base64);
  const bytes = new Uint8Array(text.length);
  for (let i = 0; i < text.length; i++) bytes[i] = text.charCodeAt(i);
  return bytes;
}

function base64Of(bytes: Uint8Array): string {
  let text = "";
  for (let i = 0; i < bytes.length; i += 0x8000)
    text += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(text);
}

if (native) {
  const bridge: FriendsBridge = {
    ...(document.documentElement.dataset.szfScanner === "true"
      ? { scanId: () => call<string | null>("scanId") }
      : {}),
    ...(document.documentElement.dataset.szfQr === "true"
      ? { qrImage: (value: string) => call<string>("qrImage", { value }) }
      : {}),
    join: () => call("join"),
    status: () => call("status"),
    subscribe(listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    send: (type, fields) => call("send", { kind: type, fields: fields ?? null }),
    setEnabled: (enabled) => call("setEnabled", { enabled }),
    async image(kind, path, width, height) {
      const image = await call<{ type: string; width: number; height: number; data: string } | null>("image", {
        kind,
        path,
        width: width ?? null,
        height: height ?? null,
      });
      return image ? { type: image.type, width: image.width, height: image.height, bytes: bytesOf(image.data) } : null;
    },
    animal: (set, index) => call("animal", { set, index }),
    animals: () => call("animals"),
    // A phone: dropped files come without paths and are staged (stage below).
    pathsForFiles: (files) => Array.from(files ?? []).map(() => null),
    stagedDropLimit: 250 * 1000 * 1000,
    chooseFiles: () => call("chooseFiles"),
    clipboardFiles: async () => [],
    sharedFiles: () => call("sharedFiles"),
    classify: (paths) => call("classify", { paths }),
    stage: (name, bytes) => call("stage", { name, data: base64Of(bytes) }),
    token: () => call("token"),
    openFile: (path) => call("openFile", { path }),
    showFile: (path) => call("showFile", { path }),
    locateFile: (path) => call("locateFile", { path }),
    openSettings: (target) => call("openSettings", { target }),
    openURL: (url) => call("openURL", { url }),
    shareable: async () => {},
  };
  Object.defineProperty(window, "shenzhenFriends", {
    value: Object.freeze(bridge),
    enumerable: false,
    configurable: false,
    writable: false,
  });
}
