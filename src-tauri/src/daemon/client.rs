use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::net::unix::OwnedReadHalf;
use tokio::net::UnixStream;
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};
use tokio::sync::Notify;

use super::protocol::{daemon_identity, encode_frame, encode_json, FrameReader, F};
pub use super::spawn::SpawnArgs;

// Upload chunk size — small enough to stay well under the protocol frame cap
// and to give the host frequent ACKs for a smooth progress bar, large enough
// to keep per-frame overhead negligible.
pub const UPLOAD_CHUNK_SIZE: usize = 256 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ControlResp {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sessions: Option<Vec<Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

pub struct AttachEvents {
    pub on_output: Box<dyn Fn(Vec<u8>) + Send + Sync>,
    pub on_clean_frame: Box<dyn Fn(String) + Send + Sync>,
    pub on_size: Box<dyn Fn(u16, u16) + Send + Sync>,
    pub on_exit: Box<dyn Fn(i64) + Send + Sync>,
}

pub struct AttachHandle {
    tx: UnboundedSender<Vec<u8>>,
}

impl AttachHandle {
    pub fn write(&self, data: &[u8]) {
        if let Ok(f) = encode_frame(F::INPUT, data) {
            let _ = self.tx.send(f);
        }
    }

    pub fn resize(&self, cols: u16, rows: u16) {
        let _ = self.tx.send(encode_json(F::RESIZE, &json!({ "cols": cols, "rows": rows })));
    }

    // Detaching does NOT kill the daemon session — that's the whole point of
    // survival; explicit kill goes through control().
    pub fn detach(self) {
        let _ = self.tx.send(encode_json(F::DETACH, &Value::Null));
    }
}

// Cancels an in-flight upload; the host's socket-close cleanup drops the
// partial temp file.
#[derive(Clone, Default)]
pub struct UploadCancel(Arc<(AtomicBool, Notify)>);

impl UploadCancel {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0 .0.store(true, Ordering::SeqCst);
        self.0 .1.notify_waiters();
    }

    pub fn is_cancelled(&self) -> bool {
        self.0 .0.load(Ordering::SeqCst)
    }

    async fn cancelled(&self) {
        loop {
            let n = self.0 .1.notified();
            if self.is_cancelled() {
                return;
            }
            n.await;
        }
    }
}

struct Inner {
    sock: PathBuf,
    // remote: this client reaches a daemon on another machine over the relay.
    // The host's BUILD_ID legitimately differs from ours, so a build drift is
    // NOT a reason to fail — and we can't (and must not) spawn or kill anything.
    remote: bool,
    up: tokio::sync::Mutex<bool>,
}

#[derive(Clone)]
pub struct DaemonClient {
    inner: Arc<Inner>,
}

pub fn local_sock_path() -> PathBuf {
    std::env::var_os("DRIPPER_TAURI_DAEMON_SOCK")
        .map(PathBuf::from)
        .unwrap_or_else(|| crate::core::dripper_home().join("pty-daemon.sock"))
}

pub fn local() -> &'static DaemonClient {
    static LOCAL: OnceLock<DaemonClient> = OnceLock::new();
    LOCAL.get_or_init(|| {
        let _ = daemon_identity();
        DaemonClient::new(local_sock_path(), false)
    })
}

async fn read_frames(rd: &mut OwnedReadHalf, reader: &mut FrameReader, buf: &mut [u8]) -> Option<Vec<(u8, Vec<u8>)>> {
    match rd.read(buf).await {
        Ok(0) | Err(_) => None,
        Ok(n) => reader.frames(&buf[..n]).ok(),
    }
}

fn hello() -> Vec<u8> {
    encode_json(F::HELLO, &json!({ "ver": daemon_identity() }))
}

impl DaemonClient {
    fn new(sock: PathBuf, remote: bool) -> Self {
        DaemonClient { inner: Arc::new(Inner { sock, remote, up: tokio::sync::Mutex::new(false) }) }
    }

    // A local client on a non-default socket (tests, or a second instance).
    pub fn with_sock(sock: impl Into<PathBuf>) -> Self {
        Self::new(sock.into(), false)
    }

    pub fn remote(sock: impl Into<PathBuf>) -> Self {
        Self::new(sock.into(), true)
    }

    pub fn sock(&self) -> &Path {
        &self.inner.sock
    }

    pub fn is_remote(&self) -> bool {
        self.inner.remote
    }

    pub fn kill_daemon(&self) {
        if self.inner.remote {
            return;
        }
        let pid_file = format!("{}.pid", self.inner.sock.display());
        let Ok(s) = std::fs::read_to_string(pid_file) else { return };
        if let Ok(pid) = s.trim().parse::<libc::pid_t>() {
            if pid > 0 {
                unsafe { libc::kill(pid, libc::SIGTERM) };
            }
        }
    }

    fn spawn_daemon(&self) {
        if self.inner.remote {
            return;
        }
        let Ok(exe) = std::env::current_exe() else { return };
        let child = Command::new(exe)
            .arg("--pty-daemon")
            .arg(&self.inner.sock)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        // The daemon setsid()s itself and outlives us; reap it if it exits
        // while we're still running so it doesn't linger as a zombie.
        if let Ok(mut c) = child {
            std::thread::spawn(move || {
                let _ = c.wait();
            });
        }
    }

    // Connect, handshake (HELLO + REQ list), true on RESP. The daemon echoes
    // its identity: locally a BUILD_ID drift means a stale daemon survived a
    // rebuild, so kill it and report false for bring_up to respawn; remotely
    // the host's build legitimately differs, so ignore it. STALE (a genuine
    // PROTOCOL_VERSION break) → false (kill only locally).
    async fn probe(&self) -> bool {
        tokio::time::timeout(Duration::from_secs(1), self.probe_inner())
            .await
            .unwrap_or(false)
    }

    async fn probe_inner(&self) -> bool {
        let Ok(stream) = UnixStream::connect(&self.inner.sock).await else { return false };
        let (mut rd, mut wr) = stream.into_split();
        let mut out = hello();
        out.extend(encode_json(F::REQ, &json!({ "op": "list" })));
        if wr.write_all(&out).await.is_err() {
            return false;
        }
        let mut reader = FrameReader::default();
        let mut buf = vec![0u8; 64 * 1024];
        while let Some(frames) = read_frames(&mut rd, &mut reader, &mut buf).await {
            for (ty, payload) in frames {
                match ty {
                    F::HELLO if !self.inner.remote => {
                        let theirs = serde_json::from_slice::<Value>(&payload)
                            .ok()
                            .and_then(|v| v.get("ver").and_then(Value::as_str).map(str::to_string));
                        if theirs.as_deref() != Some(daemon_identity()) {
                            self.kill_daemon();
                            return false;
                        }
                    }
                    F::RESP => return true,
                    F::STALE => {
                        self.kill_daemon();
                        return false;
                    }
                    _ => {}
                }
            }
        }
        false
    }

    async fn bring_up(&self) -> Result<(), String> {
        if self.probe().await {
            return Ok(());
        }
        self.spawn_daemon();
        for _ in 0..30 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            if self.probe().await {
                return Ok(());
            }
        }
        Err(if self.inner.remote {
            "could not reach the remote host — make sure it's still sharing on the same relay (the pairing code may be stale)".into()
        } else {
            "pty-daemon failed to start".into()
        })
    }

    pub async fn ensure_up(&self) -> Result<(), String> {
        let mut up = self.inner.up.lock().await;
        if *up {
            return Ok(());
        }
        self.bring_up().await?;
        *up = true;
        Ok(())
    }

    pub async fn attach(&self, key: &str, args: &SpawnArgs, ev: AttachEvents) -> Result<AttachHandle, String> {
        let stream = UnixStream::connect(&self.inner.sock).await.map_err(|e| e.to_string())?;
        let (mut rd, mut wr) = stream.into_split();
        let (tx, mut rx) = unbounded_channel::<Vec<u8>>();
        let mut attach = serde_json::to_value(args).map_err(|e| e.to_string())?;
        attach["key"] = json!(key);
        // host: a local client owns the PTY's window and is authoritative for
        // its size; a remote client crops/scrolls to the host's size instead.
        attach["host"] = json!(!self.inner.remote);
        // HELLO + ATTACH go first on the wire, before any INPUT queued later.
        let _ = tx.send(hello());
        let _ = tx.send(encode_json(F::ATTACH, &attach));
        tokio::spawn(async move {
            while let Some(buf) = rx.recv().await {
                let detach = buf.first() == Some(&F::DETACH);
                if wr.write_all(&buf).await.is_err() {
                    break;
                }
                if detach {
                    break;
                }
            }
            let _ = wr.shutdown().await;
        });
        tokio::spawn(async move {
            let mut reader = FrameReader::default();
            let mut buf = vec![0u8; 64 * 1024];
            while let Some(frames) = read_frames(&mut rd, &mut reader, &mut buf).await {
                for (ty, payload) in frames {
                    dispatch(&ev, ty, payload);
                }
            }
        });
        Ok(AttachHandle { tx })
    }

    pub async fn control(&self, op: &str, key: Option<&str>) -> Result<ControlResp, String> {
        self.ensure_up().await?;
        let mut req = json!({ "op": op });
        if let Some(k) = key {
            req["key"] = json!(k);
        }
        let fut = async {
            let stream = UnixStream::connect(&self.inner.sock).await.map_err(|e| e.to_string())?;
            let (mut rd, mut wr) = stream.into_split();
            let mut out = hello();
            out.extend(encode_json(F::REQ, &req));
            wr.write_all(&out).await.map_err(|e| e.to_string())?;
            let mut reader = FrameReader::default();
            let mut buf = vec![0u8; 64 * 1024];
            while let Some(frames) = read_frames(&mut rd, &mut reader, &mut buf).await {
                if let Some((_, p)) = frames.into_iter().find(|(t, _)| *t == F::RESP) {
                    return serde_json::from_slice::<ControlResp>(&p).map_err(|e| e.to_string());
                }
            }
            Err("control connection closed".to_string())
        };
        tokio::time::timeout(Duration::from_secs(2), fut)
            .await
            .map_err(|_| "control timeout".to_string())?
    }

    // Long-lived event connection: ensure the daemon is up, then SUBSCRIBE and
    // forward each CHANGED. Dropping the Subscription unsubscribes.
    pub fn subscribe(&self, cb: impl Fn(Vec<Value>) + Send + Sync + 'static) -> Subscription {
        let me = self.clone();
        Subscription(tauri::async_runtime::spawn(async move {
            if me.ensure_up().await.is_err() {
                return;
            }
            let Ok(stream) = UnixStream::connect(&me.inner.sock).await else { return };
            let (mut rd, mut wr) = stream.into_split();
            let mut out = hello();
            out.extend(encode_json(F::SUBSCRIBE, &Value::Null));
            if wr.write_all(&out).await.is_err() {
                return;
            }
            let mut reader = FrameReader::default();
            let mut buf = vec![0u8; 64 * 1024];
            while let Some(frames) = read_frames(&mut rd, &mut reader, &mut buf).await {
                for (ty, payload) in frames {
                    if ty != F::CHANGED {
                        continue;
                    }
                    if let Ok(v) = serde_json::from_slice::<Value>(&payload) {
                        let sessions = v.get("sessions").and_then(Value::as_array).cloned().unwrap_or_default();
                        cb(sessions);
                    }
                }
            }
        }))
    }

    // Stream a file to the (remote) host and get back the host path it was
    // written to, so a client-side attachment — whose path is unreadable on the
    // host — becomes a real host file before its path is pasted into the PTY.
    // The source is read UPLOAD_CHUNK_SIZE at a time (never buffered whole);
    // the host ACKs cumulative bytes, which drives on_progress and resets the
    // 60s stall timeout, so a slow but advancing transfer survives.
    pub async fn upload<R>(
        &self,
        name: &str,
        size: u64,
        mut source: R,
        on_progress: impl Fn(u64, u64) + Send,
        cancel: Option<UploadCancel>,
    ) -> Result<String, String>
    where
        R: AsyncRead + Unpin + Send,
    {
        let cancel = cancel.unwrap_or_default();
        if cancel.is_cancelled() {
            return Err("upload cancelled".into());
        }
        self.ensure_up().await?;
        let stream = UnixStream::connect(&self.inner.sock).await.map_err(|e| e.to_string())?;
        let (mut rd, mut wr) = stream.into_split();
        let send = async move {
            let mut out = hello();
            out.extend(encode_json(F::UPLOAD_BEGIN, &json!({ "name": name, "size": size })));
            wr.write_all(&out).await.map_err(|e| e.to_string())?;
            let mut chunk = vec![0u8; UPLOAD_CHUNK_SIZE];
            loop {
                let n = source.read(&mut chunk).await.map_err(|e| e.to_string())?;
                if n == 0 {
                    break;
                }
                let f = encode_frame(F::UPLOAD_CHUNK, &chunk[..n])?;
                wr.write_all(&f).await.map_err(|e| e.to_string())?;
            }
            wr.write_all(&encode_json(F::UPLOAD_END, &Value::Null)).await.map_err(|e| e.to_string())?;
            Ok::<_, String>(wr)
        };
        tokio::pin!(send);
        let mut sent = false;
        let mut _keep_open = None;
        let mut reader = FrameReader::default();
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            tokio::select! {
                _ = cancel.cancelled() => return Err("upload cancelled".into()),
                r = &mut send, if !sent => {
                    sent = true;
                    _keep_open = Some(r?);
                }
                r = tokio::time::timeout(Duration::from_secs(60), read_frames(&mut rd, &mut reader, &mut buf)) => {
                    let frames = r.map_err(|_| "upload timeout".to_string())?
                        .ok_or_else(|| "upload connection closed".to_string())?;
                    for (ty, payload) in frames {
                        let v: Value = serde_json::from_slice(&payload).unwrap_or(Value::Null);
                        if ty == F::UPLOAD_ACK {
                            on_progress(v["received"].as_u64().unwrap_or(0), size);
                        } else if ty == F::UPLOADED {
                            if let Some(e) = v.get("error").and_then(Value::as_str) {
                                return Err(e.to_string());
                            }
                            return Ok(v["path"].as_str().unwrap_or("").to_string());
                        }
                    }
                }
            }
        }
    }
}

fn dispatch(ev: &AttachEvents, ty: u8, payload: Vec<u8>) {
    let parsed = || serde_json::from_slice::<Value>(&payload).unwrap_or(Value::Null);
    match ty {
        F::OUTPUT => (ev.on_output)(payload),
        F::CLEAN_FRAME => (ev.on_clean_frame)(String::from_utf8_lossy(&payload).into_owned()),
        F::SIZE => {
            let v = parsed();
            let n = |k: &str| v[k].as_u64().unwrap_or(0).min(u16::MAX as u64) as u16;
            (ev.on_size)(n("cols"), n("rows"));
        }
        F::EXIT => (ev.on_exit)(parsed()["code"].as_i64().unwrap_or(0)),
        F::ERROR => {
            eprintln!("pty-daemon: {}", String::from_utf8_lossy(&payload));
            (ev.on_exit)(1);
        }
        _ => {}
    }
}

pub struct Subscription(tauri::async_runtime::JoinHandle<()>);

impl Drop for Subscription {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::daemon::registry::tests::args;
    use crate::daemon::server::tests::harness;
    use std::sync::Mutex;

    fn collect() -> (Arc<Mutex<Vec<u8>>>, Arc<Mutex<Vec<String>>>, AttachEvents) {
        let out = Arc::new(Mutex::new(Vec::new()));
        let frames = Arc::new(Mutex::new(Vec::new()));
        let (o, f) = (out.clone(), frames.clone());
        let ev = AttachEvents {
            on_output: Box::new(move |b| o.lock().unwrap().extend(b)),
            on_clean_frame: Box::new(move |s| f.lock().unwrap().push(s)),
            on_size: Box::new(|_, _| {}),
            on_exit: Box::new(|_| {}),
        };
        (out, frames, ev)
    }

    async fn eventually(f: impl Fn() -> bool) {
        for _ in 0..300 {
            if f() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("eventually timeout");
    }

    #[tokio::test]
    async fn daemon_client_attach_control_and_reattach() {
        let h = harness();
        let c = DaemonClient::with_sock(&h.sock);
        c.ensure_up().await.unwrap();
        let (out, _, ev) = collect();
        let handle = c.attach("c1", &args(), ev).await.unwrap();
        handle.write(b"ping\n");
        eventually(|| String::from_utf8_lossy(&out.lock().unwrap()).contains("ping")).await;
        handle.detach();

        let (_, frames, ev2) = collect();
        let _h2 = c.attach("c1", &args(), ev2).await.unwrap();
        eventually(|| frames.lock().unwrap().join("").contains("ping")).await;

        let list = c.control("list", None).await.unwrap();
        assert!(list.ok);
        assert_eq!(list.sessions.unwrap()[0]["key"], "c1");
        c.control("killAll", None).await.unwrap();
        let reg = h.reg.clone();
        eventually(|| reg.get("c1").is_none()).await;
    }

    #[tokio::test]
    async fn daemon_client_subscribe_and_upload() {
        let h = harness();
        let c = DaemonClient::with_sock(&h.sock);
        let seen = Arc::new(Mutex::new(Vec::<Vec<Value>>::new()));
        let s2 = seen.clone();
        let _sub = c.subscribe(move |s| s2.lock().unwrap().push(s));
        eventually(|| !seen.lock().unwrap().is_empty()).await;

        let body = vec![42u8; UPLOAD_CHUNK_SIZE * 2 + 17];
        let progress = Arc::new(Mutex::new(Vec::new()));
        let p2 = progress.clone();
        let path = c
            .upload("a b.bin", body.len() as u64, &body[..], move |r, t| p2.lock().unwrap().push((r, t)), None)
            .await
            .unwrap();
        assert!(path.ends_with("-a_b.bin"));
        assert_eq!(std::fs::read(&path).unwrap(), body);
        assert_eq!(progress.lock().unwrap().last(), Some(&(body.len() as u64, body.len() as u64)));

        let cancel = UploadCancel::new();
        cancel.cancel();
        let r = c.upload("x", 1, &b"x"[..], |_, _| {}, Some(cancel)).await;
        assert_eq!(r.unwrap_err(), "upload cancelled");
    }

    #[tokio::test]
    async fn daemon_client_remote_never_spawns() {
        let sock = PathBuf::from(format!("/tmp/dripper-tauri-nohost-{}.sock", std::process::id()));
        let c = DaemonClient::remote(&sock);
        let e = c.ensure_up().await.unwrap_err();
        assert!(e.contains("remote host"));
        assert!(!sock.exists());
    }
}
