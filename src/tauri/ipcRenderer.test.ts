// @vitest-environment happy-dom
import { beforeAll, describe, expect, it, vi } from "vitest";

let emit: (m: { channel: string; payload: unknown }) => void = () => {};

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: (_name: string, cb: (e: { payload: unknown }) => void) => {
    emit = (m) => cb({ payload: m });
    return Promise.resolve(() => {});
  },
}));
vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({ onDragDropEvent: () => Promise.resolve(() => {}) }),
}));
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({}) }));

let ipcRenderer: typeof import("./ipcRenderer").ipcRenderer;
beforeAll(async () => {
  ({ ipcRenderer } = await import("./ipcRenderer"));
});

describe("harness:event replay buffer", () => {
  // Measured: switching to a project with a large ~/.claude history, Pulse open,
  // makes six claude subscriptions replay ~11.4k events each.
  it("absorbs a boot-replay burst without quadratic cost", () => {
    const n = 11_443 * 6;
    const t = performance.now();
    for (let i = 0; i < n; i++) {
      emit({ channel: "harness:event", payload: { subId: "sub-1", ev: i } });
    }
    expect(performance.now() - t).toBeLessThan(500);
  });

  it("still replays recent payloads to a late listener, in order", () => {
    emit({ channel: "harness:event", payload: { subId: "late", ev: "a" } });
    emit({ channel: "harness:event", payload: { subId: "late", ev: "b" } });
    const got: unknown[] = [];
    const l = (_e: unknown, p: { subId: string; ev: unknown }) => {
      if (p.subId === "late") got.push(p.ev);
    };
    ipcRenderer.on("harness:event", l);
    ipcRenderer.off("harness:event", l);
    expect(got).toEqual(["a", "b"]);
  });
});
