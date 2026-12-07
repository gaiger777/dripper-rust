import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { getCurrentWindow } from "@tauri-apps/api/window";
import type { PptExportArgs } from "./exportPpt";

// Electron-shaped ipcRenderer on top of Tauri, so electron/preload.ts runs
// unchanged as src/tauri/api.ts. Every invoke goes through one Rust command
// (`ipc`) that dispatches on the Electron channel name; every main→renderer
// push is a Tauri event named after the Electron channel.

// eslint-disable-next-line @typescript-eslint/no-explicit-any
type Listener = (event: any, payload: any) => void;

// Electron's structured clone carries ArrayBuffers; Tauri's JSON IPC turns
// them into `{}`. Send binary as a plain byte array instead.
function toJson(v: unknown): unknown {
  if (v instanceof ArrayBuffer) return Array.from(new Uint8Array(v));
  if (ArrayBuffer.isView(v)) {
    return Array.from(new Uint8Array(v.buffer, v.byteOffset, v.byteLength));
  }
  return v;
}

// Channels whose Electron main-process work runs in the webview here because
// the library is JS-only (pptxgenjs).
const LOCAL: Record<string, (...args: any[]) => Promise<unknown>> = {
  "export:ppt": async (args: PptExportArgs) => {
    const { buildPpt } = await import("./exportPpt");
    const bytes = (await buildPpt(args).write({ outputType: "uint8array" })) as Uint8Array;
    let bin = "";
    for (let i = 0; i < bytes.length; i += 0x8000) {
      bin += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
    }
    return invoke("ipc", { channel: "export:ppt_save", args: [args.defaultFileName, btoa(bin)] });
  },
};

const listeners = new Map<string, Set<Listener>>();

// A terminal subscribes only after pty:spawn resolves, but its first SIZE /
// CLEAN_FRAME / OUTPUT can arrive before that reply. Hold unclaimed terminal
// events and hand them over, in order, when the listener registers.
const HOLD = /^(remote-)?pty:/;
const HOLD_MS = 10_000;
const held = new Map<string, { at: number; payload: unknown }[]>();

// harness:event is one shared channel filtered by subId, and a subscriber
// attaches its listener only after harness:subscribe resolves — by then its
// boot replay may already have been dispatched to the other subscribers.
// Keep a short window of recent payloads and replay them to each new listener;
// it ignores the subIds that aren't its own.
const REPLAY = new Set(["harness:event"]);
const REPLAY_MS = 5_000;
const recent = new Map<string, { at: number; payload: unknown }[]>();

// Entries arrive in time order, so only the expired prefix is dropped: a
// boot-replay burst of tens of thousands of events must not rescan the queue
// on every push (that was quadratic and froze the webview for seconds).
function remember(channel: string, payload: unknown) {
  const now = Date.now();
  let q = recent.get(channel);
  if (!q) recent.set(channel, (q = []));
  let expired = 0;
  while (expired < q.length && now - q[expired].at >= REPLAY_MS) expired++;
  if (expired) q.splice(0, expired);
  q.push({ at: now, payload });
}

void listen<{ channel: string; payload: unknown }>("ipc-event", ({ payload: m }) => {
  if (REPLAY.has(m.channel)) remember(m.channel, m.payload);
  const set = listeners.get(m.channel);
  if (set?.size) {
    for (const l of [...set]) l({}, m.payload);
    return;
  }
  if (!HOLD.test(m.channel)) return;
  const now = Date.now();
  const q = held.get(m.channel) ?? [];
  q.push({ at: now, payload: m.payload });
  held.set(m.channel, q);
  for (const [ch, items] of held) {
    if (now - items[items.length - 1].at > HOLD_MS) held.delete(ch);
  }
});

export const ipcRenderer = {
  invoke(channel: string, ...args: unknown[]): Promise<any> {
    const local = LOCAL[channel];
    if (local) return local(...args);
    return invoke("ipc", { channel, args: args.map(toJson) });
  },
  on(channel: string, listener: Listener) {
    let set = listeners.get(channel);
    if (!set) listeners.set(channel, (set = new Set()));
    set.add(listener);
    const q = held.get(channel);
    if (q) {
      held.delete(channel);
      for (const item of q) listener({}, item.payload);
    }
    const now = Date.now();
    for (const item of recent.get(channel) ?? []) {
      if (now - item.at < REPLAY_MS) listener({}, item.payload);
    }
    return ipcRenderer;
  },
  off(channel: string, listener: Listener) {
    const set = listeners.get(channel);
    set?.delete(listener);
    if (set && set.size === 0) listeners.delete(channel);
    return ipcRenderer;
  },
};

// WKWebView never exposes a dropped file's path, and with Tauri's native
// drag-drop enabled the page gets no HTML drop events at all. Re-dispatch the
// native events as HTML drag events on the element under the pointer, with
// placeholder File objects whose real path getPathForFile() looks up.
const filePaths = new WeakMap<File, string>();

export const webUtils = {
  getPathForFile(file: File): string {
    return filePaths.get(file) ?? "";
  },
};

function dataTransferFor(paths: string[]): DataTransfer {
  const dt = new DataTransfer();
  for (const p of paths) {
    const f = new File([], p.slice(p.lastIndexOf("/") + 1));
    filePaths.set(f, p);
    dt.items.add(f);
  }
  return dt;
}

let lastTarget: Element | null = null;
let lastPaths: string[] = [];

function fire(type: string, target: Element | null, x: number, y: number, paths: string[]) {
  if (!target) return;
  target.dispatchEvent(
    new DragEvent(type, {
      bubbles: true,
      cancelable: true,
      clientX: x,
      clientY: y,
      dataTransfer: dataTransferFor(paths),
    })
  );
}

void getCurrentWebview().onDragDropEvent(({ payload }) => {
  if (payload.type === "leave") {
    fire("dragleave", lastTarget, 0, 0, lastPaths);
    lastTarget = null;
    return;
  }
  const dpr = window.devicePixelRatio || 1;
  const x = payload.position.x / dpr;
  const y = payload.position.y / dpr;
  const target = document.elementFromPoint(x, y);
  if (payload.type === "enter") lastPaths = payload.paths;
  if (target !== lastTarget) {
    fire("dragleave", lastTarget, x, y, lastPaths);
    fire("dragenter", target, x, y, lastPaths);
    lastTarget = target;
  }
  if (payload.type === "drop") {
    fire("drop", target, x, y, payload.paths);
    lastTarget = null;
  } else {
    fire("dragover", target, x, y, lastPaths);
  }
});

// WebKit ignores Electron's `-webkit-app-region: drag` (App.css .titlebar), so
// start the native window drag ourselves; the no-drag children stay clickable.
const DRAG = ".titlebar";
const NO_DRAG = ".titlebar-action, .titlebar-logo, button, input, select, textarea, a";

document.addEventListener("mousedown", (e) => {
  if (e.button !== 0) return;
  const t = e.target as Element | null;
  if (!t?.closest(DRAG) || t.closest(NO_DRAG)) return;
  const win = getCurrentWindow();
  if (e.detail === 2) void win.toggleMaximize();
  else void win.startDragging();
});

// See native_dialog in src-tauri/src/lib.rs.
function nativeDialog(kind: "alert" | "confirm", message: unknown): boolean {
  const xhr = new XMLHttpRequest();
  xhr.open("POST", `dripperdialog://localhost/${kind}`, false);
  xhr.send(String(message ?? ""));
  return xhr.responseText === "1";
}
window.confirm = (message?: string) => nativeDialog("confirm", message);
window.alert = (message?: unknown) => {
  nativeDialog("alert", message);
};
