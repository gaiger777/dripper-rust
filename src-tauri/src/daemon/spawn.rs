use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpawnArgs {
    pub cwd: String,
    pub cmd: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub cols: u16,
    #[serde(default)]
    pub rows: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_id: Option<String>,
}

pub struct PtyProc {
    pub master: Box<dyn MasterPty + Send>,
    pub reader: Box<dyn Read + Send>,
    pub writer: Box<dyn Write + Send>,
    pub child: Box<dyn Child + Send + Sync>,
    pub pid: Option<u32>,
}

pub type SpawnFn = Arc<dyn Fn(&SpawnArgs) -> Result<PtyProc, String> + Send + Sync>;

// macOS .app launches inherit a minimal env without the user's shell PATH,
// so things installed via Homebrew / npm-global / pnpm / bun aren't on PATH.
// Spawn the user's login shell once and read its $PATH.
fn shell_path() -> &'static str {
    static CACHE: OnceLock<String> = OnceLock::new();
    CACHE.get_or_init(|| {
        let found = login_shell_path().unwrap_or_default();
        if !found.is_empty() {
            return found;
        }
        let home = crate::core::home();
        let h = home.to_string_lossy();
        [
            format!("{h}/.bun/bin"),
            format!("{h}/.local/bin"),
            format!("{h}/.npm-global/bin"),
            "/opt/homebrew/bin".into(),
            "/opt/homebrew/sbin".into(),
            "/usr/local/bin".into(),
            "/usr/bin".into(),
            "/bin".into(),
            "/usr/sbin".into(),
            "/sbin".into(),
        ]
        .join(":")
    })
}

fn user_shell() -> String {
    std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/zsh".into())
}

fn login_shell_path() -> Option<String> {
    let mut child = Command::new(user_shell())
        .args(["-ilc", "command -p echo $PATH"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut s = String::new();
        let _ = stdout.read_to_string(&mut s);
        let _ = tx.send(s);
    });
    let out = rx.recv_timeout(Duration::from_secs(3));
    let _ = child.kill();
    let _ = child.wait();
    let out = out.ok()?;
    out.lines().map(str::trim).filter(|l| !l.is_empty()).last().map(str::to_string)
}

pub fn shell_quote(s: &str) -> String {
    if s.is_empty() {
        return "''".into();
    }
    let safe = s
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "_+,./:=@%^-".contains(c));
    if safe {
        return s.into();
    }
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn open(program: &str, argv: &[String], a: &SpawnArgs, env: Vec<(String, String)>) -> Result<PtyProc, String> {
    let pair = native_pty_system()
        .openpty(PtySize {
            rows: if a.rows > 0 { a.rows } else { 24 },
            cols: if a.cols > 0 { a.cols } else { 80 },
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|e| e.to_string())?;
    let mut cmd = CommandBuilder::new(program);
    cmd.args(argv);
    cmd.cwd(&a.cwd);
    cmd.env_clear();
    for (k, v) in env {
        cmd.env(k, v);
    }
    let child = pair.slave.spawn_command(cmd).map_err(|e| e.to_string())?;
    drop(pair.slave);
    let reader = pair.master.try_clone_reader().map_err(|e| e.to_string())?;
    let writer = pair.master.take_writer().map_err(|e| e.to_string())?;
    let pid = child.process_id();
    Ok(PtyProc { master: pair.master, reader, writer, child, pid })
}

fn base_env() -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> = std::env::vars()
        .filter(|(k, _)| {
            k != "TERM"
                && k != "PATH"
                && k != "ELECTRON_RUN_AS_NODE"
                && k != "ELECTRON_NO_ATTACH_CONSOLE"
        })
        .collect();
    env.push(("TERM".into(), "xterm-256color".into()));
    if std::env::var("LANG").map_or(true, |v| v.is_empty()) {
        env.retain(|(k, _)| k != "LANG");
        env.push(("LANG".into(), "en_US.UTF-8".into()));
    }
    let shell = shell_path();
    let path = match std::env::var("PATH") {
        Ok(p) if !p.is_empty() => format!("{shell}:{p}"),
        _ => shell.to_string(),
    };
    env.push(("PATH".into(), path));
    env
}

// Route through user's interactive login shell so aliases / functions
// / env from .zshrc/.bashrc resolve. This is what lets `d_claude`
// (alias) work the same as `claude`.
pub fn spawn_login_shell(a: &SpawnArgs) -> Result<PtyProc, String> {
    let cmd_line = std::iter::once(&a.cmd)
        .chain(a.args.iter())
        .map(|s| shell_quote(s))
        .collect::<Vec<_>>()
        .join(" ");
    open(&user_shell(), &["-ilc".into(), cmd_line], a, base_env())
}

// Spawns `program` directly (no login shell) — for tests.
#[cfg(test)]
pub fn spawn_direct(program: &'static str) -> SpawnFn {
    Arc::new(move |a: &SpawnArgs| {
        let env = std::env::vars().filter(|(k, _)| k != "TERM").chain([("TERM".into(), "xterm-256color".into())]).collect();
        open(program, &[], a, env)
    })
}

// Ink (claude's TUI) reads stdin chunk at a time, so a payload like "\x7f하"
// (Korean IME backspace+replace) gets treated as text and the Backspace is
// dropped. We split runs of \x7f from trailing text and insert a 20ms gap so
// Ink sees Backspace as its own stdin chunk before the replacement text arrives.
pub fn pty_write(w: &mut dyn Write, bytes: &[u8]) -> std::io::Result<()> {
    let mut i = 0;
    let mut prev_was_del = false;
    while i < bytes.len() {
        let is_del = bytes[i] == 0x7f;
        let start = i;
        while i < bytes.len() && (bytes[i] == 0x7f) == is_del {
            i += 1;
        }
        if prev_was_del && !is_del {
            std::thread::sleep(Duration::from_millis(20));
        }
        w.write_all(&bytes[start..i])?;
        w.flush()?;
        prev_was_del = is_del;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn daemon_spawn_shell_quote_matches_electron() {
        assert_eq!(shell_quote(""), "''");
        assert_eq!(shell_quote("claude"), "claude");
        assert_eq!(shell_quote("--settings=a/b.json"), "--settings=a/b.json");
        assert_eq!(shell_quote("a b"), "'a b'");
        assert_eq!(shell_quote("it's"), "'it'\\''s'");
        assert_eq!(shell_quote("한글"), "'한글'");
    }

    struct Rec(Vec<Vec<u8>>);
    impl Write for Rec {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.push(b.to_vec());
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn daemon_spawn_pty_write_splits_del_runs() {
        let mut r = Rec(Vec::new());
        pty_write(&mut r, "ab\x7f\x7f하x".as_bytes()).unwrap();
        assert_eq!(r.0, vec![b"ab".to_vec(), b"\x7f\x7f".to_vec(), "하x".as_bytes().to_vec()]);
    }
}
