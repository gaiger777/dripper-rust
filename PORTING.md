# Porting Dripper (Electron) → Tauri 2 / Rust

Reference implementation (read-only, do not edit): `/Users/mskim/ai-pjt/wFlowApp/electron/**`.
Target: `/Users/mskim/ai-pjt/wFlowApp-Rust/src-tauri/src/**`.

## Contract with the renderer

- The renderer is the Electron renderer, unchanged. `src/tauri/api.ts` is a verbatim copy of
  `electron/preload.ts`; `src/tauri/ipcRenderer.ts` forwards every `ipcRenderer.invoke(channel, ...args)`
  to the single Rust command `ipc(channel, args)`, and every `ipcRenderer.on(channel)` to a Tauri event of
  the same name.
- So each Electron `ipcMain.handle("<channel>", (_e, a, b, …) => …)` becomes
  `r.add("<channel>", |app, args| async move { let a: T = arg(&args, 0)?; … ok(result) })`.
  Channel names, argument order, JSON field names (camelCase as in TS) and return shapes MUST match
  exactly — the renderer's types are in `src/global.d.ts`. Use `#[serde(rename_all = "camelCase")]`.
- `undefined`/omitted args arrive as JSON `null` → use `Option<T>`.
- Every `win.webContents.send(channel, payload)` becomes `core::emit(&app, channel, payload)` with the
  same channel string and payload shape.
- Errors: return `Err(String)`; the dispatcher prefixes `Error: `. Never panic in a handler.

## Core API (`src-tauri/src/core.rs`)

`Registry::add`, `arg::<T>(&args, i)`, `ok(v)`, `emit(&app, ch, payload)`, `home()`,
`dripper_home()` (= `~/.dripper-tauri`, replaces Electron's `dripperHome()` = `~/.dripper`),
`user_data(&app)` (replaces `app.getPath("userData")`), `err(e)`.

Each `src-tauri/src/ipc/<area>.rs` exposes `pub fn register(r: &mut Registry)`; `ipc/mod.rs` already
calls them all. Shared state: module-level `static X: OnceLock<…>` / `LazyLock<Mutex<…>>` — do not
add Tauri managed state (that would need lib.rs edits from several people at once).

## Hard rules

- NEVER read/write `~/.dripper` (the Electron app's live data), never touch
  `~/.dripper/pty-daemon.sock`, never kill processes you did not start. The Electron app and its
  daemon are running and in use.
- Do not run `pnpm dev`, `tauri dev`, `tauri build` or anything that opens a window.
- Verify with `cd src-tauri && cargo check` and `cargo test <your_module>`. Port the Electron
  `*.test.ts` of your modules as Rust `#[cfg(test)]` tests where they exist.
- Only edit the files assigned to you. Do not edit `Cargo.toml`, `lib.rs`, `core.rs`, `ipc/mod.rs`
  or another area's files. All likely crates are already in Cargo.toml (tokio full, serde_json,
  portable-pty, vt100, notify, rusqlite, reqwest, tokio-tungstenite, aes-gcm, hkdf, sha1/sha2,
  regex, glob, walkdir, rfd, trash, open, uuid, chrono, base64, hex, rand, libc, dirs). If you truly
  need another crate, say so in your final report instead of adding it.
- If you need a function from another area that is not written yet, call it by the path listed in
  "Cross-area interfaces" below; if it does not exist yet when you finish, leave a `todo!()`-free
  minimal stub in YOUR file and report it.
- Style: 4-space rustfmt, small functions, no comments except a genuinely non-obvious WHY (keep the
  Electron WHY comments that still apply). Match Electron behaviour, including edge cases.
- Paths are POSIX; use `Path::join`.

## Cross-area interfaces (owner → signature)

- foundation (`ipc/headless.rs`):
  - `pub async fn login_env() -> HashMap<String,String>` — login-shell env with PATH, cached once.
  - `pub async fn run_headless(opts: HeadlessOpts) -> HeadlessResult` and
    `pub async fn log_headless_trace(kind: &str, r: &HeadlessResult, meta: serde_json::Value)`
    mirroring `electron/ipc/headless.ts` (`HeadlessOpts { cmd, args, prompt, cwd, timeout_ms, stdin_mode }`).
- foundation (`ipc/harness_paths.rs`): Rust ports of every export of `electron/ipc/harness-paths.ts`
  (`transcript_dirs_for(agent, project_root)`, `all_transcript_dirs_for(agent)`, etc.).
- foundation (`ipc/cli.rs`): `pub async fn list_profiles() -> Vec<CliProfile>` (store at
  `dripper_home()/cli-profiles.json`; on first run seed it by copying `~/.dripper/cli-profiles.json`
  if present — the ONLY permitted read of `~/.dripper`, read-only).
- foundation (`ipc/settings.rs`): `pub async fn get_settings() -> serde_json::Value`,
  `pub fn relay_url() -> String`, same first-run copy rule for `settings.json`
  (Electron stores it under userData — copy from `~/Library/Application Support/dripper/settings.json`).
- daemon (`daemon/client.rs`): `pub struct DaemonClient` with `ensure_up`, `attach(key, SpawnArgs) ->
  AttachHandle`, `control(op) -> Value`, `subscribe(cb)`, `upload(...)`; `pub fn local() -> &'static DaemonClient`;
  `DaemonClient::remote(sock_path)` for the remote client side.
- daemon (`ipc/pty.rs`): `pub fn set_profile_exit_handler(...)`, `pub fn set_pty_quiet_handler(...)`
  mirroring `setProfileExitHandler` / `setPtyQuietHandler`.
