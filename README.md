# Dripper (Tauri)

Rust/Tauri 2 port of the Electron app in `../wFlowApp`. Runs side by side with it:
data lives in `~/.dripper-tauri` (first run copies CLI profiles and settings from the
Electron app), and the PTY daemon socket is `~/.dripper-tauri/pty-daemon.sock`.

## Layout

- `src/` — the Electron renderer, unchanged except `src/tauri/` and the IME hook in
  `Terminal.tsx`.
  - `src/tauri/api.ts` — `electron/preload.ts` verbatim (re-sync with
    `scripts/sync-api.sh` when the Electron preload changes).
  - `src/tauri/ipcRenderer.ts` — Electron-shaped `ipcRenderer` over Tauri: one `ipc`
    command, one ordered `ipc-event` stream, terminal-event hold, harness replay window,
    native file drop, titlebar drag, native `alert`/`confirm`, webview-side PPT export.
  - `src/tauri/ime.ts` — Korean/IME input for WKWebView: the composing syllable stays
    local (overlay), only committed text reaches the PTY.
  - `src/tauri/embedder.ts` — transformers.js embeddings serving the Rust Work backend.
- `src-tauri/src/core.rs` — channel registry and helpers; `ipc/<area>.rs` mirrors
  `electron/ipc/<area>.ts` channel for channel.
- `src-tauri/src/daemon/` — PTY daemon (`dripper --pty-daemon`), wire-compatible with
  the Electron daemon protocol v3.
- `src-tauri/src/remote/` — relay sharing, byte-compatible with Electron (a Tauri host
  accepts Electron clients and vice versa).
- `src-tauri/src/work/` — Work/integrations backend (SQLite).

## Develop

```bash
pnpm install
pnpm dev          # tauri dev (frontend on :1430)
pnpm test         # vitest (renderer)
cd src-tauri && cargo test --lib
pnpm build        # .app + .dmg
```

Debug IME events: `localStorage["dripper.imeDebug"] = "1"` in the webview console.
