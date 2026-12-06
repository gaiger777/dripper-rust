import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";

// Electron-shaped ipcRenderer on top of Tauri, so electron/preload.ts runs
// unchanged as src/tauri/api.ts. Every invoke goes through one Rust command
// (`ipc`) that dispatches on the Electron channel name; every main→renderer
// push is a Tauri event named after the Electron channel.

// eslint-disable-next-line @typescript-eslint/no-explicit-any
type Listener = (event: any, payload: any) => void;

const subs = new Map<string, Map<Listener, Promise<UnlistenFn>>>();

export const ipcRenderer = {
  invoke(channel: string, ...args: unknown[]): Promise<any> {
    return invoke("ipc", { channel, args });
  },
  on(channel: string, listener: Listener) {
    let m = subs.get(channel);
    if (!m) subs.set(channel, (m = new Map()));
    m.set(
      listener,
      listen(channel, (e) => listener({}, e.payload))
    );
    return ipcRenderer;
  },
  off(channel: string, listener: Listener) {
    const m = subs.get(channel);
    const p = m?.get(listener);
    if (!p) return ipcRenderer;
    m!.delete(listener);
    if (m!.size === 0) subs.delete(channel);
    void p.then((un) => un());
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
