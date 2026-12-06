use std::io::Read;
use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use portable_pty::{MasterPty, PtySize};
use serde::Serialize;

use super::screen::ScreenModel;
use super::spawn::{pty_write, PtyProc, SpawnArgs};

const REFRESH_DELAY: Duration = Duration::from_millis(250);

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionMeta {
    pub key: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile_id: Option<String>,
    pub cwd: String,
    pub cmd: String,
    pub args: Vec<String>,
    pub status: &'static str,
    pub created_at: i64,
    pub last_activity_at: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i64>,
}

// One attached viewer's outputs. clean_frame carries a serialized screen the
// renderer resets-and-writes; size is the effective size to render the grid at
// (the host's when a host is attached, else smallest-wins), sent on attach and
// whenever it changes. Calls happen under the session lock, so they must not
// block (the server's sinks push onto an unbounded channel).
pub struct Sink {
    pub output: Box<dyn Fn(&[u8]) + Send + Sync>,
    pub clean_frame: Box<dyn Fn(&str) + Send + Sync>,
    pub size: Box<dyn Fn(u16, u16) + Send + Sync>,
    pub exit: Box<dyn Fn(i64) + Send + Sync>,
}

struct View {
    id: u64,
    sink: Arc<Sink>,
    cols: u16,
    rows: u16,
    host: bool,
}

struct Inner {
    meta: SessionMeta,
    model: ScreenModel,
    master: Box<dyn MasterPty + Send>,
    views: Vec<View>,
    next_view: u64,
    cur_cols: u16,
    cur_rows: u16,
    refresh_at: Option<Instant>,
    refresh_running: bool,
}

pub struct Session {
    inner: Mutex<Inner>,
    input: mpsc::Sender<Vec<u8>>,
    pid: Option<u32>,
}

pub struct Relay {
    session: Arc<Session>,
    id: u64,
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

// Length of the prefix that ends on a UTF-8 character boundary, so a multibyte
// character split across PTY reads is never sent as two halves (every viewer
// decodes each OUTPUT frame on its own, as node-pty's string chunks allowed).
pub(crate) fn complete_utf8_len(b: &[u8]) -> usize {
    let start = b.len().saturating_sub(3);
    for i in (start..b.len()).rev() {
        let c = b[i];
        if c & 0xC0 == 0x80 {
            continue;
        }
        let need = match c {
            0xF0..=0xFF => 4,
            0xE0..=0xEF => 3,
            0xC0..=0xDF => 2,
            _ => 1,
        };
        return if b.len() - i < need { i } else { b.len() };
    }
    b.len()
}

impl Session {
    pub fn start(
        key: &str,
        proc: PtyProc,
        args: &SpawnArgs,
        on_close: Box<dyn FnOnce(&Arc<Session>) + Send>,
    ) -> Arc<Session> {
        let PtyProc { master, mut reader, mut writer, mut child, pid } = proc;
        let (input, input_rx) = mpsc::channel::<Vec<u8>>();
        let now = now_ms();
        let session = Arc::new(Session {
            inner: Mutex::new(Inner {
                meta: SessionMeta {
                    key: key.to_string(),
                    profile_id: args.profile_id.clone(),
                    cwd: args.cwd.clone(),
                    cmd: args.cmd.clone(),
                    args: args.args.clone(),
                    status: "running",
                    created_at: now,
                    last_activity_at: now,
                    exit_code: None,
                },
                model: ScreenModel::new(args.cols, args.rows),
                master,
                views: Vec::new(),
                next_view: 0,
                cur_cols: args.cols,
                cur_rows: args.rows,
                refresh_at: None,
                refresh_running: false,
            }),
            input,
            pid,
        });

        thread::spawn(move || {
            for data in input_rx {
                if pty_write(&mut *writer, &data).is_err() {
                    break;
                }
            }
        });

        let (read_done, read_done_rx) = mpsc::channel::<()>();
        let s = session.clone();
        thread::spawn(move || {
            let mut buf = vec![0u8; 64 * 1024];
            let mut carry: Vec<u8> = Vec::new();
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        carry.extend_from_slice(&buf[..n]);
                        let cut = complete_utf8_len(&carry);
                        let chunk: Vec<u8> = carry.drain(..cut).collect();
                        s.on_data(&chunk);
                    }
                }
            }
            if !carry.is_empty() {
                s.on_data(&carry);
            }
            let _ = read_done.send(());
        });

        let s = session.clone();
        thread::spawn(move || {
            let code = child.wait().map_or(1, |st| st.exit_code() as i64);
            // Let the reader drain the tail of the output first; a grandchild
            // still holding the pty must not hold up the exit, though.
            let _ = read_done_rx.recv_timeout(Duration::from_millis(500));
            s.on_exit(code);
            on_close(&s);
        });

        session
    }

    fn on_data(self: &Arc<Self>, chunk: &[u8]) {
        if chunk.is_empty() {
            return;
        }
        let mut g = lock(&self.inner);
        // Feed the canonical model and fan out the same bytes live.
        g.model.write(chunk);
        g.meta.last_activity_at = now_ms();
        for v in &g.views {
            (v.sink.output)(chunk);
        }
        // While a post-resize refresh is pending, push it back on every chunk so
        // the clean frame is serialized only after the app's repaint has settled.
        if g.refresh_at.is_some() {
            g.refresh_at = Some(Instant::now() + REFRESH_DELAY);
        }
    }

    fn on_exit(&self, code: i64) {
        let views = {
            let mut g = lock(&self.inner);
            g.meta.status = "exited";
            g.meta.exit_code = Some(code);
            g.refresh_at = None;
            std::mem::take(&mut g.views)
        };
        for v in views {
            (v.sink.exit)(code);
        }
    }

    pub fn meta(&self) -> SessionMeta {
        lock(&self.inner).meta.clone()
    }

    // Register the viewer, then deliver its size and a clean serialized frame.
    // Model writes and live fan-out happen under the same lock, so the snapshot
    // is exactly "now": no live chunk can reach this viewer before the frame,
    // and none written before it is repeated. An empty model (fresh spawn)
    // sends no frame, so the renderer keeps its fresh-spawn startup wipe.
    pub fn attach(self: &Arc<Self>, sink: Sink, cols: u16, rows: u16, host: bool) -> Relay {
        let sink = Arc::new(sink);
        let mut g = lock(&self.inner);
        let id = g.next_view;
        g.next_view += 1;
        g.views.push(View { id, sink: sink.clone(), cols, rows, host });
        // Recompute the effective size BEFORE serialize so the clean frame
        // matches it, and tell the newcomer even when its arrival didn't change
        // it (apply_effective only broadcasts on a change).
        self.apply_effective(&mut g);
        (sink.size)(g.cur_cols, g.cur_rows);
        let snap = g.model.serialize();
        if !snap.is_empty() {
            (sink.clean_frame)(&snap);
        }
        Relay { session: self.clone(), id }
    }

    pub fn write(&self, data: Vec<u8>) {
        let _ = self.input.send(data);
    }

    // The HOST viewer is authoritative: when any host is attached, only host
    // viewers size the PTY (a smaller remote crops/scrolls instead of shrinking
    // the host). With no host attached, fall back to the smallest size any
    // remaining viewer wants. Viewers with no reported size (0) don't constrain
    // it; if none have a size, keep the current dims. Returns true when the
    // WIDTH changed — the only case that reflows wrapping and so leaves
    // inline-TUI ghosting that a clean-frame refresh repairs.
    fn apply_effective(&self, g: &mut Inner) -> bool {
        let has_host = g.views.iter().any(|v| v.host);
        let sizing = g.views.iter().filter(|v| !has_host || v.host);
        let cols = sizing.clone().filter(|v| v.cols > 0).map(|v| v.cols).min();
        let rows = sizing.filter(|v| v.rows > 0).map(|v| v.rows).min();
        let (Some(cols), Some(rows)) = (cols, rows) else { return false };
        if cols == g.cur_cols && rows == g.cur_rows {
            return false;
        }
        let width_changed = cols != g.cur_cols;
        g.cur_cols = cols;
        g.cur_rows = rows;
        let _ = g.master.resize(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 });
        g.model.resize(cols, rows);
        for v in &g.views {
            (v.sink.size)(cols, rows);
        }
        width_changed
    }

    // After a width reflow, Ink CLIs repaint inline with a cursor-up count based
    // on the pre-reflow line count, so the old frame isn't fully overwritten:
    // ghosting. Once the app's repaint settles, serialize the canonical model
    // and rebroadcast it as a clean frame; each viewer resets and rewrites it.
    fn arm_refresh(self: &Arc<Self>, g: &mut Inner) {
        g.refresh_at = Some(Instant::now() + REFRESH_DELAY);
        if g.refresh_running {
            return;
        }
        g.refresh_running = true;
        let weak = Arc::downgrade(self);
        thread::spawn(move || loop {
            let Some(s) = weak.upgrade() else { return };
            let mut g = lock(&s.inner);
            let Some(at) = g.refresh_at else {
                g.refresh_running = false;
                return;
            };
            let now = Instant::now();
            if now < at {
                drop(g);
                drop(s);
                thread::sleep(at - now);
                continue;
            }
            g.refresh_at = None;
            g.refresh_running = false;
            let snap = g.model.serialize();
            if !snap.is_empty() {
                for v in &g.views {
                    (v.sink.clean_frame)(&snap);
                }
            }
            return;
        });
    }

    // SIGHUP first: claude/cursor exit cleanly here. But agy re-execs into a
    // child node (--max-old-space-size) that ignores SIGHUP, so the pty leader
    // survives and the session never ends. The child runs in its own session
    // (setsid), so the pty pid leads the process group — escalate to a
    // group-wide SIGKILL if it hasn't exited shortly.
    pub fn kill(self: &Arc<Self>) {
        let Some(pid) = self.pid.map(|p| p as libc::pid_t) else { return };
        unsafe { libc::kill(pid, libc::SIGHUP) };
        let weak = Arc::downgrade(self);
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(300));
            let Some(s) = weak.upgrade() else { return };
            if lock(&s.inner).meta.status == "exited" {
                return;
            }
            if unsafe { libc::kill(-pid, libc::SIGKILL) } != 0 {
                unsafe { libc::kill(pid, libc::SIGKILL) };
            }
        });
    }
}

impl Relay {
    pub fn detach(&self) {
        let s = &self.session;
        let mut g = lock(&s.inner);
        g.views.retain(|v| v.id != self.id);
        // A departing small viewer no longer constrains the size — grow back.
        if s.apply_effective(&mut g) {
            s.arm_refresh(&mut g);
        }
    }

    pub fn resize(&self, cols: u16, rows: u16) {
        let s = &self.session;
        let mut g = lock(&s.inner);
        let Some(v) = g.views.iter_mut().find(|v| v.id == self.id) else { return };
        v.cols = cols;
        v.rows = rows;
        if s.apply_effective(&mut g) {
            s.arm_refresh(&mut g);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::complete_utf8_len;

    #[test]
    fn daemon_session_utf8_boundary() {
        let s = "a한".as_bytes();
        assert_eq!(complete_utf8_len(s), 4);
        assert_eq!(complete_utf8_len(&s[..3]), 1);
        assert_eq!(complete_utf8_len(&s[..2]), 1);
        assert_eq!(complete_utf8_len(b"abc"), 3);
        assert_eq!(complete_utf8_len(b""), 0);
    }
}
