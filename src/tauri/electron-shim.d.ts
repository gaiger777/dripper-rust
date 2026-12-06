// preload.ts (copied as api.ts) annotates listeners with Electron's event type.
declare namespace Electron {
  type IpcRendererEvent = unknown;
}
