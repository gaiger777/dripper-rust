use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::Deserialize;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};

use super::protocol::{daemon_identity, encode_frame, encode_json, protocol_of, FrameReader, F};
use super::registry::Registry;
use super::session::{lock, Relay, Sink};
use super::spawn::SpawnArgs;

type Tx = UnboundedSender<Vec<u8>>;

struct Shared {
    registry: Arc<Registry>,
    subscribers: Mutex<HashMap<u64, Tx>>,
    upload_seq: AtomicU64,
    upload_dir: PathBuf,
}

// Host temp dir for uploaded attachments. Distinct from Electron's
// "dripper-remote-uploads" so the two daemons never overwrite each other's
// numbered files while both apps run.
pub fn default_upload_dir() -> PathBuf {
    std::env::temp_dir().join("dripper-tauri-remote-uploads")
}

pub async fn serve(listener: UnixListener, registry: Arc<Registry>) {
    serve_with(listener, registry, default_upload_dir()).await
}

pub async fn serve_with(listener: UnixListener, registry: Arc<Registry>, upload_dir: PathBuf) {
    let shared = Arc::new(Shared {
        registry: registry.clone(),
        subscribers: Mutex::new(HashMap::new()),
        upload_seq: AtomicU64::new(0),
        upload_dir,
    });
    let weak = Arc::downgrade(&shared);
    registry.set_on_change(move || {
        if let Some(sh) = weak.upgrade() {
            broadcast_changed(&sh);
        }
    });
    let mut conn_id = 0u64;
    while let Ok((stream, _)) = listener.accept().await {
        conn_id += 1;
        tokio::spawn(handle_conn(stream, shared.clone(), conn_id));
    }
}

fn changed_frame(sh: &Shared) -> Vec<u8> {
    encode_json(F::CHANGED, &json!({ "sessions": sh.registry.list() }))
}

fn broadcast_changed(sh: &Shared) {
    let frame = changed_frame(sh);
    lock(&sh.subscribers).retain(|_, tx| tx.send(frame.clone()).is_ok());
}

#[derive(Deserialize)]
struct AttachReq {
    key: String,
    #[serde(flatten)]
    args: SpawnArgs,
    #[serde(default)]
    host: bool,
}

#[derive(Deserialize)]
struct Req {
    op: Option<String>,
    key: Option<String>,
}

#[derive(Deserialize)]
struct Size {
    cols: u16,
    rows: u16,
}

// A remote client's attachments live on the client's disk — only the path
// string would reach the host, unreadable here. The upload frames stream the
// bytes into a host temp file whose path we hand back; the client then pastes
// THAT path into the PTY so the host CLI reads a file it can see.
struct Upload {
    file: tokio::fs::File,
    path: PathBuf,
    received: u64,
}

struct Conn {
    sh: Arc<Shared>,
    id: u64,
    tx: Tx,
    hello_done: bool,
    relay: Option<Relay>,
    attached_key: Option<String>,
    upload: Option<Upload>,
}

enum Flow {
    Continue,
    Close,
}

async fn handle_conn(stream: UnixStream, sh: Arc<Shared>, id: u64) {
    let (mut rd, mut wr) = stream.into_split();
    let (tx, mut rx) = unbounded_channel::<Vec<u8>>();
    let writer = tokio::spawn(async move {
        while let Some(buf) = rx.recv().await {
            if wr.write_all(&buf).await.is_err() {
                break;
            }
        }
        let _ = wr.shutdown().await;
    });
    let mut c = Conn { sh, id, tx, hello_done: false, relay: None, attached_key: None, upload: None };
    let mut reader = FrameReader::default();
    let mut buf = vec![0u8; 64 * 1024];
    'outer: loop {
        let n = match rd.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        let frames = match reader.frames(&buf[..n]) {
            Ok(f) => f,
            Err(e) => {
                c.send_json(F::ERROR, &json!({ "msg": format!("Error: {e}") }));
                break;
            }
        };
        for (ty, payload) in frames {
            if let Flow::Close = c.handle_frame(ty, &payload).await {
                break 'outer;
            }
        }
    }
    c.close().await;
    drop(c);
    let _ = writer.await;
}

impl Conn {
    fn send(&self, frame: Vec<u8>) {
        let _ = self.tx.send(frame);
    }

    fn send_json(&self, ty: u8, v: &Value) {
        self.send(encode_json(ty, v));
    }

    // Socket close (incl. a client-side cancel) while a transfer is still
    // open drops the half-written temp file, so cancels leave nothing behind.
    async fn close_upload(&mut self) {
        if let Some(u) = self.upload.take() {
            drop(u.file);
            let _ = tokio::fs::remove_file(&u.path).await;
        }
    }

    async fn close(&mut self) {
        if let Some(r) = self.relay.take() {
            r.detach();
        }
        self.close_upload().await;
        lock(&self.sh.subscribers).remove(&self.id);
    }

    async fn handle_frame(&mut self, ty: u8, payload: &[u8]) -> Flow {
        if !self.hello_done {
            return self.handle_hello(ty, payload);
        }
        match ty {
            F::REQ => self.handle_req(payload),
            F::ATTACH => self.handle_attach(payload),
            F::UPLOAD_BEGIN => self.handle_upload_begin(payload).await,
            F::UPLOAD_CHUNK => self.handle_upload_chunk(payload).await,
            F::UPLOAD_END => self.handle_upload_end().await,
            F::SUBSCRIBE => {
                lock(&self.sh.subscribers).insert(self.id, self.tx.clone());
                self.send(changed_frame(&self.sh));
            }
            F::INPUT => {
                if let Some(s) = self.attached_key.as_deref().and_then(|k| self.sh.registry.get(k)) {
                    s.write(payload.to_vec());
                }
            }
            F::RESIZE => {
                // Route to THIS connection's relay so the size is recorded per
                // viewer, not blindly forced onto the shared PTY.
                if let Some(r) = &self.relay {
                    match serde_json::from_slice::<Size>(payload) {
                        Ok(sz) => r.resize(sz.cols, sz.rows),
                        Err(e) => {
                            self.send_json(F::ERROR, &json!({ "msg": format!("Error: {e}") }));
                            return Flow::Close;
                        }
                    }
                }
            }
            F::DETACH => {
                if let Some(r) = self.relay.take() {
                    r.detach();
                }
                self.attached_key = None;
            }
            _ => {}
        }
        Flow::Continue
    }

    fn handle_hello(&mut self, ty: u8, payload: &[u8]) -> Flow {
        if ty != F::HELLO {
            return Flow::Close;
        }
        let Some(ver) = serde_json::from_slice::<Value>(payload).ok().and_then(|v| v.get("ver").cloned()) else {
            return Flow::Close;
        };
        let ver = match ver {
            Value::String(s) => s,
            other => other.to_string(),
        };
        // Gate on PROTOCOL_VERSION (wire compatibility) only — a BUILD_ID-only
        // difference is wire-compatible, so a remote client on a different
        // build of the same protocol can connect.
        if protocol_of(&ver) != protocol_of(daemon_identity()) {
            self.send_json(F::STALE, &json!({ "ver": daemon_identity() }));
            return Flow::Close;
        }
        self.hello_done = true;
        // Echo our identity back so a LOCAL client can self-heal (kill +
        // respawn) when this daemon is a stale build; other callers ignore it.
        self.send_json(F::HELLO, &json!({ "ver": daemon_identity() }));
        Flow::Continue
    }

    fn handle_req(&self, payload: &[u8]) {
        let resp = match serde_json::from_slice::<Req>(payload) {
            Err(e) => json!({ "ok": false, "error": format!("Error: {e}") }),
            Ok(req) => match req.op.as_deref() {
                Some("list") => json!({ "ok": true, "sessions": self.sh.registry.list() }),
                Some("kill") => {
                    self.sh.registry.kill(req.key.as_deref().unwrap_or(""));
                    json!({ "ok": true })
                }
                Some("killAll") => {
                    self.sh.registry.kill_all();
                    json!({ "ok": true })
                }
                op => json!({ "ok": false, "error": format!("unknown op: {}", op.unwrap_or("undefined")) }),
            },
        };
        self.send_json(F::RESP, &resp);
    }

    fn handle_attach(&mut self, payload: &[u8]) {
        let req: AttachReq = match serde_json::from_slice(payload) {
            Ok(r) => r,
            Err(e) => return self.send_json(F::ERROR, &json!({ "msg": format!("Error: {e}") })),
        };
        let session = match self.sh.registry.ensure(&req.key, &req.args) {
            Ok(s) => s,
            Err(e) => return self.send_json(F::ERROR, &json!({ "msg": format!("Error: {e}") })),
        };
        if let Some(old) = self.relay.take() {
            old.detach();
        }
        self.attached_key = Some(req.key);
        let (t1, t2, t3, t4) = (self.tx.clone(), self.tx.clone(), self.tx.clone(), self.tx.clone());
        let sink = Sink {
            output: Box::new(move |b| {
                if let Ok(f) = encode_frame(F::OUTPUT, b) {
                    let _ = t1.send(f);
                }
            }),
            clean_frame: Box::new(move |s| {
                if let Ok(f) = encode_frame(F::CLEAN_FRAME, s.as_bytes()) {
                    let _ = t2.send(f);
                }
            }),
            size: Box::new(move |cols, rows| {
                let _ = t3.send(encode_json(F::SIZE, &json!({ "cols": cols, "rows": rows })));
            }),
            exit: Box::new(move |code| {
                let _ = t4.send(encode_json(F::EXIT, &json!({ "code": code })));
            }),
        };
        self.relay = Some(session.attach(sink, req.args.cols, req.args.rows, req.host));
    }

    async fn handle_upload_begin(&mut self, payload: &[u8]) {
        self.close_upload().await;
        let name = serde_json::from_slice::<Value>(payload)
            .ok()
            .and_then(|v| v.get("name").and_then(Value::as_str).map(str::to_string))
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "file".into());
        let seq = self.sh.upload_seq.fetch_add(1, Ordering::SeqCst) + 1;
        let path = self.sh.upload_dir.join(format!("{seq}-{}", safe_name(&name)));
        let opened = async {
            tokio::fs::create_dir_all(&self.sh.upload_dir).await?;
            tokio::fs::File::create(&path).await
        }
        .await;
        match opened {
            Ok(file) => self.upload = Some(Upload { file, path, received: 0 }),
            Err(e) => self.send_json(F::UPLOADED, &json!({ "error": format!("Error: {e}") })),
        }
    }

    async fn handle_upload_chunk(&mut self, payload: &[u8]) {
        let Some(u) = self.upload.as_mut() else { return };
        if let Err(e) = u.file.write_all(payload).await {
            self.close_upload().await;
            return self.send_json(F::UPLOADED, &json!({ "error": format!("Error: {e}") }));
        }
        u.received += payload.len() as u64;
        let received = u.received;
        self.send_json(F::UPLOAD_ACK, &json!({ "received": received }));
    }

    async fn handle_upload_end(&mut self) {
        let Some(mut u) = self.upload.take() else { return };
        let res = u.file.flush().await;
        drop(u.file);
        let path = u.path.to_string_lossy().into_owned();
        match res {
            Ok(()) => self.send_json(F::UPLOADED, &json!({ "path": path })),
            Err(e) => self.send_json(F::UPLOADED, &json!({ "error": format!("Error: {e}") })),
        }
    }
}

// Mirrors JS `name.replace(/[^a-zA-Z0-9._-]/g, "_")`, which replaces per UTF-16
// code unit (an astral char becomes "__").
fn safe_name(name: &str) -> String {
    name.chars()
        .flat_map(|c| {
            let keep = c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
            let n = if keep { 1 } else { c.len_utf16() };
            std::iter::repeat(if keep { c } else { '_' }).take(n)
        })
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::daemon::registry::tests::args;
    use crate::daemon::spawn::spawn_direct;
    use std::path::Path;
    use std::time::Duration;

    static SOCK_N: AtomicU64 = AtomicU64::new(0);

    pub struct Harness {
        pub sock: PathBuf,
        pub reg: Arc<Registry>,
        pub upload_dir: PathBuf,
        task: tokio::task::JoinHandle<()>,
    }

    impl Drop for Harness {
        fn drop(&mut self) {
            self.task.abort();
            self.reg.kill_all();
            let _ = std::fs::remove_file(&self.sock);
            let _ = std::fs::remove_dir_all(&self.upload_dir);
        }
    }

    // A short /tmp socket path (macOS sun_path is ~104 chars).
    pub fn harness() -> Harness {
        let n = SOCK_N.fetch_add(1, Ordering::SeqCst);
        let sock = PathBuf::from(format!("/tmp/dripper-tauri-srv-{}-{n}.sock", std::process::id()));
        let _ = std::fs::remove_file(&sock);
        let upload_dir = std::env::temp_dir().join(format!("dripper-tauri-test-uploads-{}-{n}", std::process::id()));
        let reg = Registry::new(spawn_direct("cat"));
        let listener = UnixListener::bind(&sock).unwrap();
        let task = tokio::spawn(serve_with(listener, reg.clone(), upload_dir.clone()));
        Harness { sock, reg, upload_dir, task }
    }

    pub struct Client {
        stream: UnixStream,
        reader: FrameReader,
        pub frames: Vec<(u8, Vec<u8>)>,
    }

    impl Client {
        pub async fn connect(sock: &Path) -> Client {
            Client { stream: UnixStream::connect(sock).await.unwrap(), reader: FrameReader::default(), frames: vec![] }
        }
        async fn raw(&mut self, ty: u8, b: &[u8]) {
            self.stream.write_all(&encode_frame(ty, b).unwrap()).await.unwrap();
        }
        async fn json(&mut self, ty: u8, v: Value) {
            self.stream.write_all(&encode_json(ty, &v)).await.unwrap();
        }
        async fn hello(&mut self, ver: &str) {
            self.json(F::HELLO, json!({ "ver": ver })).await;
        }
        fn of(&self, ty: u8) -> Vec<&Vec<u8>> {
            self.frames.iter().filter(|(t, _)| *t == ty).map(|(_, p)| p).collect()
        }
        fn last_json(&self, ty: u8) -> Value {
            serde_json::from_slice(self.of(ty).last().unwrap()).unwrap()
        }
        fn joined(&self, ty: u8) -> String {
            self.of(ty).iter().map(|p| String::from_utf8_lossy(p).into_owned()).collect()
        }
        async fn until(&mut self, mut f: impl FnMut(&Client) -> bool) {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
            let mut buf = vec![0u8; 65536];
            while !f(self) {
                let n = tokio::time::timeout_at(deadline, self.stream.read(&mut buf))
                    .await
                    .expect("until timeout")
                    .unwrap();
                assert!(n > 0, "connection closed");
                let fr = self.reader.frames(&buf[..n]).unwrap();
                self.frames.extend(fr);
            }
        }
    }

    fn attach_json(key: &str) -> Value {
        let mut v = serde_json::to_value(args()).unwrap();
        v["key"] = json!(key);
        v
    }

    async fn wait_reg(f: impl Fn() -> bool) {
        for _ in 0..300 {
            if f() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("wait_reg timeout");
    }

    #[tokio::test]
    async fn daemon_server_hello_protocol_mismatch_is_stale() {
        let h = harness();
        let mut c = Client::connect(&h.sock).await;
        c.hello(&format!("999:{}", crate::daemon::protocol::build_id())).await;
        c.until(|c| !c.of(F::STALE).is_empty()).await;
        assert_eq!(c.last_json(F::STALE)["ver"], daemon_identity());
    }

    #[tokio::test]
    async fn daemon_server_build_only_mismatch_accepted() {
        let h = harness();
        let mut c = Client::connect(&h.sock).await;
        c.hello("3:some-other-build").await;
        c.until(|c| !c.of(F::HELLO).is_empty()).await;
        assert_eq!(c.last_json(F::HELLO)["ver"], daemon_identity());
        assert!(c.of(F::STALE).is_empty());
        c.json(F::REQ, json!({ "op": "list" })).await;
        c.until(|c| !c.of(F::RESP).is_empty()).await;
        assert_eq!(c.last_json(F::RESP)["ok"], true);
    }

    #[tokio::test]
    async fn daemon_server_attach_creates_session_control_list_kill() {
        let h = harness();
        let mut data = Client::connect(&h.sock).await;
        data.hello(daemon_identity()).await;
        data.json(F::ATTACH, attach_json("k1")).await;
        let reg = h.reg.clone();
        wait_reg(|| reg.get("k1").is_some()).await;

        let mut ctrl = Client::connect(&h.sock).await;
        ctrl.hello(daemon_identity()).await;
        ctrl.json(F::REQ, json!({ "op": "list" })).await;
        ctrl.until(|c| !c.of(F::RESP).is_empty()).await;
        let listed = ctrl.last_json(F::RESP);
        assert_eq!(listed["ok"], true);
        assert_eq!(listed["sessions"].as_array().unwrap().len(), 1);
        assert_eq!(listed["sessions"][0]["key"], "k1");
        assert_eq!(listed["sessions"][0]["profileId"], "p1");
        assert_eq!(listed["sessions"][0]["status"], "running");

        ctrl.json(F::REQ, json!({ "op": "kill", "key": "k1" })).await;
        wait_reg(|| reg.get("k1").is_none()).await;
    }

    #[tokio::test]
    async fn daemon_server_attach_echo_and_reattach_clean_frame() {
        let h = harness();
        let mut c1 = Client::connect(&h.sock).await;
        c1.hello(daemon_identity()).await;
        c1.json(F::ATTACH, attach_json("k2")).await;
        c1.raw(F::INPUT, b"hello\n").await;
        c1.until(|c| c.joined(F::OUTPUT).contains("hello")).await;
        c1.json(F::DETACH, Value::Null).await;

        let mut c2 = Client::connect(&h.sock).await;
        c2.hello(daemon_identity()).await;
        c2.json(F::ATTACH, attach_json("k2")).await;
        c2.until(|c| c.joined(F::CLEAN_FRAME).contains("hello")).await;
        assert!(!c2.of(F::SIZE).is_empty());
        assert!(c1.of(F::CLEAN_FRAME).is_empty(), "fresh attach gets no clean frame");
    }

    #[tokio::test]
    async fn daemon_server_subscribe_receives_changed() {
        let h = harness();
        let mut ev = Client::connect(&h.sock).await;
        ev.hello(daemon_identity()).await;
        ev.json(F::SUBSCRIBE, Value::Null).await;
        ev.until(|c| !c.of(F::CHANGED).is_empty()).await;
        let initial = ev.of(F::CHANGED).len();

        let mut data = Client::connect(&h.sock).await;
        data.hello(daemon_identity()).await;
        data.json(F::ATTACH, attach_json("k3")).await;
        ev.until(|c| c.of(F::CHANGED).len() > initial).await;
        let sessions = ev.last_json(F::CHANGED)["sessions"].clone();
        assert!(sessions.as_array().unwrap().iter().any(|s| s["key"] == "k3"));
    }

    #[tokio::test]
    async fn daemon_server_upload_streams_chunks_and_acks() {
        let h = harness();
        let mut c = Client::connect(&h.sock).await;
        c.hello(daemon_identity()).await;
        c.until(|c| !c.of(F::HELLO).is_empty()).await;

        let body = "한글 + binary \x00\x01\x02 payload".repeat(100).into_bytes();
        let mid = body.len() / 2;
        c.json(F::UPLOAD_BEGIN, json!({ "name": "shot.png" })).await;
        c.raw(F::UPLOAD_CHUNK, &body[..mid]).await;
        c.raw(F::UPLOAD_CHUNK, &body[mid..]).await;
        c.json(F::UPLOAD_END, Value::Null).await;
        c.until(|c| !c.of(F::UPLOADED).is_empty()).await;

        let acks: Vec<u64> = c
            .of(F::UPLOAD_ACK)
            .iter()
            .map(|p| serde_json::from_slice::<Value>(p).unwrap()["received"].as_u64().unwrap())
            .collect();
        assert_eq!(acks, vec![mid as u64, body.len() as u64]);
        let up = c.last_json(F::UPLOADED);
        assert!(up.get("error").is_none());
        let host_path = up["path"].as_str().unwrap();
        assert!(host_path.ends_with("-shot.png"));
        assert_eq!(std::fs::read(host_path).unwrap(), body);
    }

    #[tokio::test]
    async fn daemon_server_upload_cancel_drops_partial() {
        let h = harness();
        let mut c = Client::connect(&h.sock).await;
        c.hello(daemon_identity()).await;
        c.until(|c| !c.of(F::HELLO).is_empty()).await;
        c.json(F::UPLOAD_BEGIN, json!({ "name": "big.bin" })).await;
        c.raw(F::UPLOAD_CHUNK, &vec![7u8; 64 * 1024]).await;
        c.until(|c| !c.of(F::UPLOAD_ACK).is_empty()).await;
        let partial = h.upload_dir.join("1-big.bin");
        assert!(partial.exists());
        drop(c);
        wait_reg(|| !partial.exists()).await;
    }

    #[test]
    fn daemon_server_safe_name() {
        assert_eq!(safe_name("shot.png"), "shot.png");
        assert_eq!(safe_name("my file (1).png"), "my_file__1_.png");
        assert_eq!(safe_name("한글.txt"), "__.txt");
        assert_eq!(safe_name("😀.txt"), "__.txt");
    }
}
