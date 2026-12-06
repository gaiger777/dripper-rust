// Ported from electron/daemon/*.ts + electron/daemon-client.ts. The daemon is
// this same executable started as `<exe> --pty-daemon [sock]` (see main.rs);
// it owns the PTYs so terminals survive app restarts.
pub mod client;
pub mod protocol;
pub mod registry;
pub mod screen;
pub mod server;
pub mod session;
pub mod spawn;

use std::path::{Path, PathBuf};

use tokio::net::UnixListener;

use crate::core::Registry;

pub fn register(_r: &mut Registry) {}

// Single-instance guard, dependency-free: probe the socket. A live daemon
// answers → we're a duplicate, exit. No answer (stale file or absent) → we own
// it; clear any stale file and listen. A bind failure closes the residual race
// where two daemons probe at the same instant.
fn is_daemon_alive(sock: &Path) -> bool {
    std::os::unix::net::UnixStream::connect(sock).is_ok()
}

pub fn run_daemon(sock: PathBuf) -> i32 {
    // Detach from the launching app's session and process group so quitting
    // the app (or a Ctrl-C in its terminal) doesn't take the PTYs down.
    unsafe { libc::setsid() };
    let _ = protocol::daemon_identity();
    if let Some(dir) = sock.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if is_daemon_alive(&sock) {
        return 0;
    }
    let _ = std::fs::remove_file(&sock);
    let rt = match tokio::runtime::Runtime::new() {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("pty-daemon runtime error: {e}");
            return 1;
        }
    };
    rt.block_on(async {
        let listener = match UnixListener::bind(&sock) {
            Ok(l) => l,
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => return 0,
            Err(e) => {
                eprintln!("pty-daemon server error: {e}");
                return 1;
            }
        };
        // pidfile lets the client kill this daemon on a version mismatch
        // (STALE) without trusting the old daemon's STALE payload format.
        let _ = std::fs::write(format!("{}.pid", sock.display()), std::process::id().to_string());
        println!("pty-daemon listening on {} (identity {})", sock.display(), protocol::daemon_identity());
        let reg = registry::Registry::new(std::sync::Arc::new(spawn::spawn_login_shell));
        server::serve(listener, reg).await;
        0
    })
}

pub fn run_pty_daemon() -> i32 {
    let sock = std::env::args_os()
        .skip_while(|a| a != "--pty-daemon")
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(client::local_sock_path);
    run_daemon(sock)
}
