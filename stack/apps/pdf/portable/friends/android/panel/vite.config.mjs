// Builds Friends' panel page for Android apps (build.sh sets the SZF_ variables): Friends' React panel
// (apps/3d/src/friends), unchanged, with this folder's page and Android bridge around it, as one classic script (no ES
// modules, which a WebView refuses from an APK's assets) and one stylesheet.
import { fileURLToPath, pathToFileURL } from "node:url";
import path from "node:path";

const here = path.dirname(fileURLToPath(import.meta.url));
const modules = process.env.SZF_NODE_MODULES;
const react = (await import(pathToFileURL(path.join(modules, "@vitejs/plugin-react/dist/index.js")).href)).default;

export default {
  root: here,
  publicDir: path.join(here, "public"),
  logLevel: "warn",
  plugins: [react()],
  define: { "process.env.NODE_ENV": JSON.stringify("production") },
  resolve: {
    alias: [
      { find: "@friends", replacement: process.env.SZF_PANEL_SRC },
      { find: /^@tauri-apps\/.*$/, replacement: path.join(here, "no-tauri.ts") },
      { find: /^react-dom(\/.*)?$/, replacement: path.join(modules, "react-dom") + "$1" },
      { find: /^react(\/.*)?$/, replacement: path.join(modules, "react") + "$1" },
    ],
  },
  build: {
    outDir: process.env.SZF_PANEL_OUT,
    emptyOutDir: true,
    target: "es2020",
    cssCodeSplit: false,
    lib: {
      entry: path.join(here, "main.tsx"),
      formats: ["iife"],
      name: "SZFriendsPanel",
      fileName: () => "panel.js",
      cssFileName: "panel",
    },
  },
};
