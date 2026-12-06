// Ported from electron/remote/*.ts: end-to-end encrypted relay bridging of the
// pty-daemon socket between two machines. Wire-compatible with Electron.
pub mod bridge;
pub mod crypto;
pub mod manager;
pub mod mux;
pub mod pairing;
