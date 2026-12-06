fn main() {
    // The PTY daemon is this same executable started with --pty-daemon; it
    // must run its loop without ever initializing Tauri.
    if std::env::args().nth(1).as_deref() == Some("--pty-daemon") {
        std::process::exit(dripper_lib::run_pty_daemon());
    }
    dripper_lib::run();
}
