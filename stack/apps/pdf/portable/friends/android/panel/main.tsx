// The Friends page an Android app shows through the library (../plugin): Friends' panel (apps/3d/src/friends,
// unchanged) on the whole page, or Friends' part of Settings when <html data-szf-mode="settings"> (or #settings).
// The app drives it through window.szfHost: open a conversation (a notification's tap), hold files for a friend chosen
// next (Send to a friend), what `#` offers in a conversation when the app has documents of its own, and the system
// Back button. Its look comes from the theme tokens (apps/3d/src/friends/theme.css) the library writes into the page,
// and so does the back arrow before the list's title, which asks the app to close Friends.
import { call } from "./bridge-android";
import { lazy, StrictMode, Suspense, useEffect, useState } from "react";
import { createRoot } from "react-dom/client";
import { friendsBridge } from "@friends/bridge";
import type { Outgoing } from "@friends/ListPage";
import { AttachRefused, type OutgoingFile } from "@friends/drops";
import type { AttachItem, AttachSource } from "@friends/Composer";
import { pendingLink, pendingOpen, pendingShare, useFriendsStatus } from "@friends/status";
import "@friends/theme.css";
import "./host.css";

const FriendsPanel = lazy(() => import("@friends/FriendsPanel"));
const FriendsSettings = lazy(() =>
  import("@friends/FriendsPanel").then((module) => ({ default: module.FriendsSettings })),
);

/** Something the app offers to attach with `#`: an open document, a recent one. */
type Attachable = { key: string; title: string; detail: string; kind_label: string; badge?: string };

declare global {
  interface Window {
    szfHost?: {
      open(conversationId: string | null): void;
      send(files: OutgoingFile[]): void;
      link(payload: string): void;
      /** "close" when the list is showing (the app leaves Friends), else "pop" after going back one page. */
      back(): string;
      theme(dark: boolean): void;
      /**
       * What `#` offers in a conversation, as the app lists them (open documents first, the front one marked), and
       * what to say when nothing matches. Until the app calls this, `#` offers nothing.
       */
      attachables(items: Attachable[], empty?: string): void;
    };
  }
}

let attachables: Attachable[] = [];
let attachEmpty = "Nothing open or recent has that name";
const attachListeners = new Set<() => void>();

const fold = (text: string) =>
  text
    .normalize("NFD")
    .replace(/\p{Diacritic}/gu, "")
    .toLowerCase();

// The app stages a private copy of the chosen item when it is chosen; nothing is sent until Send.
const attach: AttachSource = {
  get empty() {
    return attachEmpty;
  },
  items(query: string): AttachItem[] {
    const wanted = fold(query.trim());
    return attachables
      .filter((a) => !wanted || fold(a.title).includes(wanted) || fold(a.kind_label).includes(wanted))
      .slice(0, 12)
      .map((a) => ({
        title: a.title,
        detail: a.detail,
        kind_label: a.kind_label,
        badge: a.badge,
        async file() {
          try {
            return await call<OutgoingFile>("attachDocument", { key: a.key });
          } catch (e) {
            throw new AttachRefused(e instanceof Error ? e.message : `${a.title} can't be attached.`);
          }
        },
      }));
  },
};

window.szfHost = {
  open: (conversationId) => pendingOpen.request({ conversation_id: conversationId }),
  send: (files) => pendingShare.request({ files, names: files.map((file) => file.display_name) }),
  link: (payload) => pendingLink.request(payload),
  back() {
    const qr = document.querySelector<HTMLDialogElement>("dialog.szf-id-qr[open]");
    if (qr) {
      qr.close();
      return "pop";
    }
    const panel = document.querySelector('[data-szfriends="dropdown"]');
    const dialog = document.querySelector(".szf-confirm, [role='alertdialog']");
    if (dialog) {
      const cancel = dialog.querySelector<HTMLButtonElement>(".szf-confirm-box .szf-button.secondary");
      if (cancel) cancel.click();
      else window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
      return "pop";
    }
    const join = document.querySelector<HTMLButtonElement>('[data-szfriends="settings-join"] .szf-back');
    if (join) {
      join.click();
      return "pop";
    }
    if (!panel || panel.querySelector(".szf-list-page")) return "close";
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "[", ctrlKey: true }));
    return "pop";
  },
  theme(dark) {
    if (dark) delete document.documentElement.dataset.theme;
    else document.documentElement.dataset.theme = "light";
  },
  attachables(items, empty) {
    attachables = Array.isArray(items) ? items : [];
    if (typeof empty === "string" && empty) attachEmpty = empty;
    attachListeners.forEach((listener) => listener());
  },
};

/** Whether the app's look has a back arrow before the list's title (data-szf-back on <html>, from FriendsTheme). */
function useBackArrow(): boolean {
  const read = () => document.documentElement.hasAttribute("data-szf-back");
  const [on, setOn] = useState(read);
  useEffect(() => {
    const observer = new MutationObserver(() => setOn(read()));
    observer.observe(document.documentElement, { attributes: true, attributeFilter: ["data-szf-back"] });
    return () => observer.disconnect();
  }, []);
  return on;
}

/** Whether the app offers anything to attach with `#` (it has called szfHost.attachables). */
function useAttach(): AttachSource | null {
  const [on, setOn] = useState(false);
  useEffect(() => {
    const listener = () => setOn(true);
    attachListeners.add(listener);
    return () => {
      attachListeners.delete(listener);
    };
  }, []);
  return on ? attach : null;
}

function Panel() {
  const status = useFriendsStatus();
  const bridge = friendsBridge();
  const attachSource = useAttach();
  const backArrow = useBackArrow();
  const [outgoing, setOutgoing] = useState<Outgoing | null>(null);
  const [link, setLink] = useState<string | null>(null);
  const [openAt, setOpenAt] = useState<{ conversation_id: string | null } | null>(null);
  useEffect(() => pendingShare.listen(setOutgoing), []);
  useEffect(() => pendingLink.listen(setLink), []);
  useEffect(
    () =>
      pendingOpen.listen((target) => {
        setOutgoing(null);
        setOpenAt(target);
      }),
    [],
  );
  // Files another app sent with "Send to a friend" in the system's share sheet: choose who receives them.
  const sharing = Boolean(bridge?.sharedFiles && status?.available && status.enabled);
  useEffect(() => {
    if (!sharing || !bridge?.sharedFiles) return;
    const take = bridge.sharedFiles;
    let looking = false;
    const look = async () => {
      if (looking || document.visibilityState !== "visible") return;
      looking = true;
      try {
        const files = await take();
        if (files.length) setOutgoing({ files, names: files.map((file) => file.display_name) });
      } catch {
        // Nothing shared could be read: nothing to send.
      } finally {
        looking = false;
      }
    };
    void look();
    document.addEventListener("visibilitychange", look);
    return () => document.removeEventListener("visibilitychange", look);
  }, [sharing, bridge]);
  if (!bridge || !status) return null;
  if (!status.available) return <p className="szf-host-note">Friends can't run on this device.</p>;
  return (
    <Suspense fallback={null}>
      <FriendsPanel
        bridge={bridge}
        status={status}
        outgoing={outgoing}
        link={link}
        openAt={openAt}
        onOpenAtDone={() => setOpenAt(null)}
        attach={attachSource}
        onClose={() => {}}
        // The arrow does what the system's Back does on the list: the app closes Friends.
        onBack={backArrow ? () => void call("back").catch(() => {}) : undefined}
        onOutgoingDone={() => setOutgoing(null)}
        onLinkDone={() => setLink(null)}
      />
    </Suspense>
  );
}

function inlineJoin(open: boolean) {
  window.SZFriendsAndroid?.settingsJoin?.(open);
}

function Settings() {
  const status = useFriendsStatus();
  const bridge = friendsBridge();
  if (!bridge || !status?.available) return null;
  return (
    <Suspense fallback={null}>
      <FriendsSettings inlineJoin={inlineJoin} profileSettings={document.documentElement.dataset.szfProfileSettings === "true"}
        bridge={bridge} status={status} onEnabled={() => {}} />
    </Suspense>
  );
}

const settings = document.documentElement.dataset.szfMode === "settings" || location.hash === "#settings";
function mount() {
  createRoot(document.getElementById("root")!).render(<StrictMode>{settings ? <Settings /> : <Panel />}</StrictMode>);
}
if (document.documentElement.dataset.szfDefer === "true") {
  window.addEventListener("szf-mount", mount, { once: true });
} else {
  mount();
}
