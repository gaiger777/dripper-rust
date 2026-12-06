use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, UnixListener, UnixStream};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio::time::{interval_at, Instant, Interval};
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{connect_async, MaybeTlsStream, WebSocketStream};

use super::crypto::{derive_key, open, seal, Key};
use super::mux::{decode_frame, encode_frame, CLOSE, DATA, OPEN};

type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

// An idle WebSocket carries no frames, so Cloudflare's edge closes it (~100s)
// and the relay Durable Object can be evicted. Worse, a half-open TCP drop may
// never surface as a close event, so the side just freezes with no reconnect.
// Ping on an interval to keep each leg warm AND to detect death: if a ping goes
// unanswered for a full interval, terminate to force the close path so
// reconnection (host backoff / client manager) kicks in. The relay (ws /
// Cloudflare) auto-replies pong, so no relay change is needed.
pub const DEFAULT_HEARTBEAT_MS: u64 = 30_000;

#[derive(Clone)]
pub struct BridgeOpts {
    pub relay_url: String,
    pub room: String,
    pub secret: String,
    // Tests pass a small value; prod leaves it at DEFAULT_HEARTBEAT_MS.
    pub heartbeat_ms: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostState {
    Open,
    Reconnecting,
}

enum Cmd {
    Close,
    ReconnectNow,
}

enum Ev {
    Frame(Vec<u8>),
    Closed(u32, u64),
}

struct Chan {
    tx: UnboundedSender<Option<Vec<u8>>>,
    task: JoinHandle<()>,
    gen: u64,
}

// One relay session's channels. Events from channel tasks go through a
// per-session queue, so a task outliving its session can't leak frames into
// the next ws.
struct Channels {
    map: HashMap<u32, Chan>,
    gen: u64,
    ev_tx: UnboundedSender<Ev>,
}

impl Channels {
    fn new() -> (Self, UnboundedReceiver<Ev>) {
        let (ev_tx, ev_rx) = unbounded_channel();
        (Channels { map: HashMap::new(), gen: 0, ev_tx }, ev_rx)
    }

    fn open<F>(&mut self, ch: u32, connect: F)
    where
        F: Future<Output = std::io::Result<UnixStream>> + Send + 'static,
    {
        // A repeated OPEN for a live channel number means the prior client is
        // gone (a network blip dropped its ws before it could MUX.CLOSE) and a
        // reconnected client is reusing the number (clientBridge's next_ch
        // resets to 1 per instance). The old daemon socket is a zombie: it
        // still forwards PTY output through the current ws on this same
        // channel, so every byte would reach the renderer twice. Drop it first
        // — silently, so it neither MUX.CLOSEs the channel we're about to
        // reopen nor removes the new socket from the map.
        if let Some(stale) = self.map.remove(&ch) {
            stale.task.abort();
        }
        self.gen += 1;
        let (tx, rx) = unbounded_channel();
        let task = tokio::spawn(pump(ch, self.gen, connect, rx, self.ev_tx.clone()));
        self.map.insert(ch, Chan { tx, task, gen: self.gen });
    }

    fn write(&self, ch: u32, data: Vec<u8>) {
        if let Some(c) = self.map.get(&ch) {
            let _ = c.tx.send(Some(data));
        }
    }

    fn end(&mut self, ch: u32) {
        if let Some(c) = self.map.remove(&ch) {
            let _ = c.tx.send(None);
        }
    }

    // A channel's socket closed: whether to MUX.CLOSE it to the peer.
    fn closed(&mut self, ch: u32, gen: u64) -> bool {
        match self.map.get(&ch) {
            Some(c) if c.gen != gen => false,
            Some(_) => {
                self.map.remove(&ch);
                true
            }
            None => true,
        }
    }

    fn destroy_all(&mut self) {
        for (_, c) in self.map.drain() {
            c.task.abort();
        }
    }
}

async fn pump<F>(ch: u32, gen: u64, connect: F, mut rx: UnboundedReceiver<Option<Vec<u8>>>, ev: UnboundedSender<Ev>)
where
    F: Future<Output = std::io::Result<UnixStream>>,
{
    if let Ok(stream) = connect.await {
        let (mut rd, mut wr) = stream.into_split();
        let mut buf = vec![0u8; 64 * 1024];
        let mut writing = true;
        loop {
            tokio::select! {
                r = rd.read(&mut buf) => match r {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if ev.send(Ev::Frame(encode_frame(DATA, ch, &buf[..n]))).is_err() {
                            return;
                        }
                    }
                },
                m = rx.recv(), if writing => match m {
                    Some(Some(d)) => {
                        if wr.write_all(&d).await.is_err() {
                            break;
                        }
                    }
                    _ => {
                        let _ = wr.shutdown().await;
                        writing = false;
                    }
                },
            }
        }
    }
    let _ = ev.send(Ev::Closed(ch, gen));
}

fn heartbeat(ms: Option<u64>) -> Interval {
    let period = Duration::from_millis(ms.unwrap_or(DEFAULT_HEARTBEAT_MS));
    interval_at(Instant::now() + period, period)
}

async fn send_sealed(ws: &mut Ws, key: &Key, frame: &[u8]) {
    let _ = ws.send(Message::binary(seal(key, frame))).await;
}

// Graceful close: send the close frame, then let tungstenite finish the
// handshake (bounded, so a dead peer can't stall reconnection).
async fn close_ws(ws: &mut Ws, frame: Option<CloseFrame>) {
    let _ = ws.close(frame).await;
    let _ = tokio::time::timeout(Duration::from_secs(2), async {
        while let Some(Ok(_)) = ws.next().await {}
    })
    .await;
}

fn decryption_error() -> Option<CloseFrame> {
    Some(CloseFrame { code: 4005.into(), reason: "decryption error".into() })
}

fn hello(role: &str, room: &str) -> Message {
    Message::text(json!({ "role": role, "room": room }).to_string())
}

fn payload(m: Message) -> Option<Vec<u8>> {
    match m {
        Message::Binary(b) => Some(b.to_vec()),
        Message::Text(t) => Some(t.as_bytes().to_vec()),
        _ => None,
    }
}

pub struct HostBridge {
    cmd: UnboundedSender<Cmd>,
    ready: watch::Receiver<bool>,
}

impl HostBridge {
    pub async fn ready(&self) {
        let _ = self.ready.clone().wait_for(|v| *v).await;
    }

    pub fn close(&self) {
        let _ = self.cmd.send(Cmd::Close);
    }

    // Force an immediate rejoin — called when the OS reports the network is
    // back. After a blip the ws is often half-open (no close seen), so the
    // relay room is already gone but we don't know it yet and wouldn't until
    // the heartbeat notices (~2 intervals). Drop the stale socket and
    // reconnect now with the backoff reset, instead of leaving the share
    // unreachable.
    pub fn reconnect_now(&self) {
        let _ = self.cmd.send(Cmd::ReconnectNow);
    }
}

// Host side: relay → real daemon socket. Client opens channels; we connect.
// The relay deletes the room the moment THIS ws drops (relay redeploy, DO
// eviction, transient network), which strands the share — the host UI would
// still say "sharing" but no client could ever reach it. So we auto-reconnect
// with backoff and rejoin the same room, and report open/reconnecting state up
// via on_status so the panel can stop lying.
pub fn host_bridge(
    real_sock: impl Into<PathBuf>,
    opts: BridgeOpts,
    on_status: impl Fn(HostState) + Send + Sync + 'static,
) -> HostBridge {
    let (cmd_tx, cmd_rx) = unbounded_channel();
    let (ready_tx, ready_rx) = watch::channel(false);
    tokio::spawn(host_run(real_sock.into(), opts, on_status, cmd_rx, ready_tx));
    HostBridge { cmd: cmd_tx, ready: ready_rx }
}

enum End {
    User,
    Dropped,
    ReconnectNow,
}

async fn host_run(
    real_sock: PathBuf,
    opts: BridgeOpts,
    on_status: impl Fn(HostState) + Send + Sync + 'static,
    mut cmd: UnboundedReceiver<Cmd>,
    ready: watch::Sender<bool>,
) {
    let key = derive_key(&opts.secret);
    let mut delay = 500u64;
    loop {
        let conn = tokio::select! {
            r = connect_async(opts.relay_url.as_str()) => r.map_err(|e| eprintln!("hostBridge: ws error: {e}")).ok(),
            c = cmd.recv() => match c {
                Some(Cmd::ReconnectNow) => {
                    delay = 500;
                    None
                }
                _ => return,
            },
        };
        if let Some((mut ws, _)) = conn {
            let _ = ws.send(hello("host", &opts.room)).await;
            delay = 500;
            let _ = ready.send(true);
            on_status(HostState::Open);
            match host_session(&mut ws, &key, &real_sock, opts.heartbeat_ms, &mut cmd).await {
                End::User => return,
                End::ReconnectNow => delay = 500,
                End::Dropped => {}
            }
        }
        eprintln!("hostBridge: ws closed");
        on_status(HostState::Reconnecting);
        let wait = delay;
        delay = (delay * 2).min(30_000);
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_millis(wait)) => {}
            c = cmd.recv() => match c {
                Some(Cmd::ReconnectNow) => delay = 500,
                _ => return,
            },
        }
    }
}

async fn host_session(
    ws: &mut Ws,
    key: &Key,
    real_sock: &Path,
    heartbeat_ms: Option<u64>,
    cmd: &mut UnboundedReceiver<Cmd>,
) -> End {
    let (mut chans, mut ev_rx) = Channels::new();
    let mut hb = heartbeat(heartbeat_ms);
    let mut alive = true;
    let end = loop {
        tokio::select! {
            m = ws.next() => match m {
                None | Some(Err(_)) => break End::Dropped,
                Some(Ok(Message::Pong(_))) => alive = true,
                Some(Ok(m)) => {
                    let Some(blob) = payload(m) else { continue };
                    let Ok(f) = open(key, &blob).and_then(|p| decode_frame(&p)) else {
                        eprintln!("hostBridge: bad frame, closing");
                        close_ws(ws, decryption_error()).await;
                        break End::Dropped;
                    };
                    match f.ty {
                        OPEN => {
                            let path = real_sock.to_path_buf();
                            chans.open(f.channel, async move { UnixStream::connect(path).await });
                        }
                        DATA => chans.write(f.channel, f.payload),
                        CLOSE => chans.end(f.channel),
                        _ => {}
                    }
                }
            },
            Some(ev) = ev_rx.recv() => match ev {
                Ev::Frame(f) => send_sealed(ws, key, &f).await,
                Ev::Closed(ch, gen) => {
                    if chans.closed(ch, gen) {
                        send_sealed(ws, key, &encode_frame(CLOSE, ch, &[])).await;
                    }
                }
            },
            _ = hb.tick() => {
                if !alive {
                    break End::Dropped;
                }
                alive = false;
                let _ = ws.send(Message::Ping(Default::default())).await;
            }
            c = cmd.recv() => match c {
                Some(Cmd::ReconnectNow) => break End::ReconnectNow,
                _ => {
                    close_ws(ws, None).await;
                    break End::User;
                }
            },
        }
    };
    chans.destroy_all();
    end
}

pub struct ClientBridge {
    cmd: UnboundedSender<Cmd>,
    ready: watch::Receiver<bool>,
}

impl ClientBridge {
    pub async fn ready(&self) {
        let _ = self.ready.clone().wait_for(|v| *v).await;
    }

    pub fn close(&self) {
        let _ = self.cmd.send(Cmd::Close);
    }
}

// Client side: local socket → relay. Each local connection = a channel.
// on_close fires once when the relay WS drops (host stopped sharing, network
// gone, relay restarted, or close()) so the caller can reflect the dead
// connection in the UI. The local socket is removed at that point.
pub fn client_bridge(
    local_sock: impl Into<PathBuf>,
    opts: BridgeOpts,
    on_close: impl FnOnce(u16, String) + Send + 'static,
) -> Result<ClientBridge, String> {
    let local_sock = local_sock.into();
    let listener = UnixListener::bind(&local_sock).map_err(|e| e.to_string())?;
    let (cmd_tx, cmd_rx) = unbounded_channel();
    let (ready_tx, ready_rx) = watch::channel(false);
    tokio::spawn(async move {
        let (code, reason) = client_run(&listener, opts, cmd_rx, ready_tx).await;
        eprintln!("clientBridge: ws closed code={code} reason={}", if reason.is_empty() { "(none)" } else { &reason });
        drop(listener);
        let _ = std::fs::remove_file(&local_sock);
        on_close(code, reason);
    });
    Ok(ClientBridge { cmd: cmd_tx, ready: ready_rx })
}

fn accept_local(chans: &mut Channels, next_ch: &mut u32, s: UnixStream) -> Vec<u8> {
    let ch = *next_ch;
    *next_ch += 1;
    chans.open(ch, std::future::ready(Ok(s)));
    encode_frame(OPEN, ch, &[])
}

fn local_event(chans: &mut Channels, ev: Ev) -> Option<Vec<u8>> {
    match ev {
        Ev::Frame(f) => Some(f),
        Ev::Closed(ch, gen) => chans.closed(ch, gen).then(|| encode_frame(CLOSE, ch, &[])),
    }
}

async fn client_run(
    listener: &UnixListener,
    opts: BridgeOpts,
    mut cmd: UnboundedReceiver<Cmd>,
    ready: watch::Sender<bool>,
) -> (u16, String) {
    let key = derive_key(&opts.secret);
    let (mut chans, mut ev_rx) = Channels::new();
    let mut next_ch = 1u32;
    let mut pending: Vec<Vec<u8>> = Vec::new();

    let connect = connect_async(opts.relay_url.as_str());
    tokio::pin!(connect);
    let mut ws = loop {
        tokio::select! {
            r = &mut connect => match r {
                Ok((ws, _)) => break ws,
                Err(e) => {
                    eprintln!("clientBridge: ws error: {e}");
                    chans.destroy_all();
                    return (1006, String::new());
                }
            },
            a = listener.accept() => {
                if let Ok((s, _)) = a {
                    pending.push(accept_local(&mut chans, &mut next_ch, s));
                }
            }
            Some(ev) = ev_rx.recv() => pending.extend(local_event(&mut chans, ev)),
            c = cmd.recv() => {
                if matches!(c, Some(Cmd::Close) | None) {
                    chans.destroy_all();
                    return (1006, "closed before the connection was established".into());
                }
            }
        }
    };

    eprintln!("clientBridge: ws open, joining room {}", opts.room);
    let _ = ws.send(hello("client", &opts.room)).await;
    for f in pending.drain(..) {
        send_sealed(&mut ws, &key, &f).await;
    }
    let _ = ready.send(true);
    let mut hb = heartbeat(opts.heartbeat_ms);
    let mut alive = true;
    let mut close = (1006u16, String::new());
    loop {
        tokio::select! {
            m = ws.next() => match m {
                None | Some(Err(_)) => break,
                Some(Ok(Message::Pong(_))) => alive = true,
                Some(Ok(Message::Close(f))) => {
                    close = f.map(|f| (u16::from(f.code), f.reason.to_string())).unwrap_or((1005, String::new()));
                }
                Some(Ok(m)) => {
                    let Some(blob) = payload(m) else { continue };
                    let Ok(f) = open(&key, &blob).and_then(|p| decode_frame(&p)) else {
                        eprintln!("clientBridge: bad frame, closing");
                        close_ws(&mut ws, decryption_error()).await;
                        close = (4005, "decryption error".into());
                        break;
                    };
                    match f.ty {
                        DATA => chans.write(f.channel, f.payload),
                        CLOSE => chans.end(f.channel),
                        _ => {}
                    }
                }
            },
            a = listener.accept() => {
                if let Ok((s, _)) = a {
                    let f = accept_local(&mut chans, &mut next_ch, s);
                    send_sealed(&mut ws, &key, &f).await;
                }
            }
            Some(ev) = ev_rx.recv() => {
                if let Some(f) = local_event(&mut chans, ev) {
                    send_sealed(&mut ws, &key, &f).await;
                }
            }
            _ = hb.tick() => {
                if !alive {
                    break;
                }
                alive = false;
                let _ = ws.send(Message::Ping(Default::default())).await;
            }
            c = cmd.recv() => {
                if matches!(c, Some(Cmd::Close) | None) {
                    close_ws(&mut ws, None).await;
                    close = (1005, String::new());
                    break;
                }
            }
        }
    }
    chans.destroy_all();
    close
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};
    use tokio::net::TcpListener;
    use tokio_tungstenite::accept_async;

    type Tx = UnboundedSender<Message>;

    #[derive(Default)]
    struct Room {
        host: Option<(u64, Tx)>,
        client: Option<(u64, Tx)>,
    }

    type Rooms = Arc<Mutex<HashMap<String, Room>>>;

    pub struct Relay {
        pub url: String,
        task: JoinHandle<()>,
    }

    impl Drop for Relay {
        fn drop(&mut self) {
            self.task.abort();
        }
    }

    fn close_msg(code: u16, reason: &str) -> Message {
        Message::Close(Some(CloseFrame { code: code.into(), reason: reason.into() }))
    }

    // Port of relay/src/relay.ts: pair one host + one client per room, forward
    // frames to the peer, and close with the same codes (4000 bad hello, 4001
    // room taken, 4002 no host, 4003 room full, 4004 host gone).
    pub async fn start_relay() -> Relay {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", l.local_addr().unwrap());
        let rooms: Rooms = Arc::default();
        let task = tokio::spawn(async move {
            let mut id = 0u64;
            while let Ok((s, _)) = l.accept().await {
                id += 1;
                tokio::spawn(relay_conn(s, rooms.clone(), id));
            }
        });
        Relay { url, task }
    }

    async fn relay_conn(s: TcpStream, rooms: Rooms, id: u64) {
        let Ok(ws) = accept_async(s).await else { return };
        let (mut sink, mut src) = ws.split();
        let (tx, mut rx) = unbounded_channel::<Message>();
        tokio::spawn(async move {
            while let Some(m) = rx.recv().await {
                let close = matches!(m, Message::Close(_));
                if sink.send(m).await.is_err() || close {
                    break;
                }
            }
        });
        let mut joined: Option<(bool, String)> = None;
        while let Some(Ok(m)) = src.next().await {
            if !matches!(m, Message::Binary(_) | Message::Text(_)) {
                continue;
            }
            let mut r = rooms.lock().unwrap();
            let Some((is_host, room)) = &joined else {
                let hello: Value = serde_json::from_slice(&m.into_data()).unwrap_or_default();
                let (role, room) = (hello["role"].as_str(), hello["room"].as_str());
                let reply = match (role, room) {
                    (Some("host"), Some(room)) if r.contains_key(room) => Some(close_msg(4001, "room taken")),
                    (Some("host"), Some(room)) => {
                        r.insert(room.into(), Room { host: Some((id, tx.clone())), client: None });
                        joined = Some((true, room.into()));
                        None
                    }
                    (Some("client"), Some(room)) => match r.get_mut(room) {
                        None => Some(close_msg(4002, "no host")),
                        Some(x) if x.client.is_some() => Some(close_msg(4003, "room full")),
                        Some(x) => {
                            x.client = Some((id, tx.clone()));
                            joined = Some((false, room.into()));
                            None
                        }
                    },
                    _ => Some(close_msg(4000, "bad hello")),
                };
                if let Some(c) = reply {
                    let _ = tx.send(c);
                }
                continue;
            };
            let peer = r.get(room).and_then(|x| if *is_host { x.client.as_ref() } else { x.host.as_ref() });
            if let Some((_, p)) = peer {
                let _ = p.send(m);
            }
        }
        let Some((is_host, room)) = joined else { return };
        let mut r = rooms.lock().unwrap();
        if is_host {
            if let Some(x) = r.remove(&room) {
                if let Some((_, c)) = x.client {
                    let _ = c.send(close_msg(4004, "host gone"));
                }
            }
        } else if let Some(x) = r.get_mut(&room) {
            if x.client.as_ref().is_some_and(|(cid, _)| *cid == id) {
                x.client = None;
            }
        }
    }

    use serde_json::Value;

    static N: AtomicU64 = AtomicU64::new(0);

    pub fn tmp_sock(name: &str) -> PathBuf {
        let n = N.fetch_add(1, Ordering::SeqCst);
        std::env::temp_dir().join(format!("drip-{name}-{}-{n}.sock", std::process::id()))
    }

    // Fake daemon: uppercases whatever it receives.
    fn upper_daemon(sock: &Path) -> JoinHandle<()> {
        let _ = std::fs::remove_file(sock);
        let l = UnixListener::bind(sock).unwrap();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = l.accept().await {
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    while let Ok(n) = s.read(&mut buf).await {
                        if n == 0 || s.write_all(&buf[..n].to_ascii_uppercase()).await.is_err() {
                            break;
                        }
                    }
                });
            }
        })
    }

    pub fn opts(url: &str, room: &str, heartbeat_ms: Option<u64>) -> BridgeOpts {
        BridgeOpts { relay_url: url.into(), room: room.into(), secret: "SECRET-abcdefghijklmnop".into(), heartbeat_ms }
    }

    async fn rpc(sock: &Path, msg: &str) -> String {
        let mut c = UnixStream::connect(sock).await.unwrap();
        c.write_all(msg.as_bytes()).await.unwrap();
        let mut buf = [0u8; 256];
        let n = tokio::time::timeout(Duration::from_secs(5), c.read(&mut buf)).await.unwrap().unwrap();
        String::from_utf8_lossy(&buf[..n]).into_owned()
    }

    pub async fn eventually(f: impl Fn() -> bool) {
        for _ in 0..500 {
            if f() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("eventually timeout");
    }

    async fn with_timeout<T>(f: impl Future<Output = T>) -> T {
        tokio::time::timeout(Duration::from_secs(5), f).await.expect("timed out")
    }

    async fn joined_host(relay: &Relay, real: &Path, room: &str, hb: Option<u64>) -> (HostBridge, Arc<Mutex<Vec<HostState>>>) {
        let states = Arc::new(Mutex::new(Vec::new()));
        let s2 = states.clone();
        let host = host_bridge(real, opts(&relay.url, room, hb), move |s| s2.lock().unwrap().push(s));
        with_timeout(host.ready()).await;
        tokio::time::sleep(Duration::from_millis(50)).await; // let relay register the host
        (host, states)
    }

    #[tokio::test]
    async fn remote_bridge_two_concurrent_channels_round_trip() {
        let relay = start_relay().await;
        let (real, local) = (tmp_sock("daemon"), tmp_sock("local"));
        let _d = upper_daemon(&real);
        let (host, _) = joined_host(&relay, &real, "ROOM1", None).await;
        let client = client_bridge(&local, opts(&relay.url, "ROOM1", None), |_, _| {}).unwrap();
        with_timeout(client.ready()).await;

        let (a, b) = tokio::join!(rpc(&local, "hello"), rpc(&local, "world"));
        assert_eq!(a, "HELLO");
        assert_eq!(b, "WORLD");

        client.close();
        host.close();
        eventually(|| !local.exists()).await;
    }

    async fn raw_client(relay: &Relay, room: &str) -> Ws {
        let (mut ws, _) = connect_async(relay.url.as_str()).await.unwrap();
        ws.send(hello("client", room)).await.unwrap();
        tokio::time::sleep(Duration::from_millis(30)).await;
        ws
    }

    #[tokio::test]
    async fn remote_bridge_survives_a_malformed_frame_and_rejoins() {
        let relay = start_relay().await;
        let (real, local) = (tmp_sock("daemon2"), tmp_sock("local2"));
        let _d = upper_daemon(&real);
        let (host, states) = joined_host(&relay, &real, "ROOM2", None).await;

        let mut raw = raw_client(&relay, "ROOM2").await;
        raw.send(Message::binary(vec![1u8, 2, 3, 4, 5])).await.unwrap(); // too short → open() fails
        let closed = with_timeout(async {
            loop {
                match raw.next().await {
                    Some(Ok(Message::Close(f))) => break f.map(|f| u16::from(f.code)),
                    None | Some(Err(_)) => break None,
                    _ => {}
                }
            }
        })
        .await;
        assert_eq!(closed, Some(4004), "host closed its leg (4005) so the relay dropped the room");

        let st = states.clone();
        eventually(move || st.lock().unwrap().as_slice() == [HostState::Open, HostState::Reconnecting, HostState::Open]).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        let client = client_bridge(&local, opts(&relay.url, "ROOM2", None), |_, _| {}).unwrap();
        with_timeout(client.ready()).await;
        assert_eq!(rpc(&local, "again").await, "AGAIN");
        client.close();
        host.close();
    }

    #[tokio::test]
    async fn remote_bridge_heartbeat_keeps_a_healthy_connection_alive() {
        let relay = start_relay().await;
        let (real, local) = (tmp_sock("daemon3"), tmp_sock("local3"));
        let _d = upper_daemon(&real);
        let (host, states) = joined_host(&relay, &real, "ROOM3", Some(30)).await;
        let closed = Arc::new(Mutex::new(false));
        let c2 = closed.clone();
        let client = client_bridge(&local, opts(&relay.url, "ROOM3", Some(30)), move |_, _| *c2.lock().unwrap() = true).unwrap();
        with_timeout(client.ready()).await;

        // Span well over 10 ping intervals — a buggy liveness check would terminate.
        tokio::time::sleep(Duration::from_millis(350)).await;
        assert!(!*closed.lock().unwrap(), "healthy connection was not falsely terminated");
        assert_eq!(states.lock().unwrap().as_slice(), [HostState::Open]);
        assert_eq!(rpc(&local, "ping").await, "PING", "still forwards after many heartbeats");
        client.close();
        host.close();
    }

    #[tokio::test]
    async fn remote_bridge_client_heartbeat_terminates_a_half_open_connection() {
        // A relay that goes deaf after the hello: pings are never read, so no
        // pong comes back and the client's liveness check must terminate.
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", l.local_addr().unwrap());
        let deaf = tokio::spawn(async move {
            let (s, _) = l.accept().await.unwrap();
            let mut ws = accept_async(s).await.unwrap();
            let _ = ws.next().await;
            std::future::pending::<()>().await;
            drop(ws);
        });
        let (tx, rx) = tokio::sync::oneshot::channel();
        let _client = client_bridge(&tmp_sock("local4"), opts(&url, "ROOM4", Some(40)), move |code, _| {
            let _ = tx.send(code);
        })
        .unwrap();
        let code = tokio::time::timeout(Duration::from_millis(1500), rx).await;
        assert!(code.is_ok(), "half-open connection was detected and torn down");
        deaf.abort();
    }

    #[tokio::test]
    async fn remote_bridge_client_reports_no_host() {
        let relay = start_relay().await;
        let local = tmp_sock("local5");
        let (tx, rx) = tokio::sync::oneshot::channel();
        let _client = client_bridge(&local, opts(&relay.url, "NOBODY", None), move |code, reason| {
            let _ = tx.send((code, reason));
        })
        .unwrap();
        let (code, reason) = with_timeout(rx).await.unwrap();
        assert_eq!((code, reason.as_str()), (4002, "no host"));
        assert!(!local.exists(), "local socket removed on close");
    }

    #[tokio::test]
    async fn remote_bridge_host_reconnect_now_rejoins() {
        let relay = start_relay().await;
        let real = tmp_sock("daemon6");
        let _d = upper_daemon(&real);
        let (host, states) = joined_host(&relay, &real, "ROOM6", None).await;
        host.reconnect_now();
        let st = states.clone();
        eventually(move || {
            let s = st.lock().unwrap();
            s.len() >= 3 && s[1] == HostState::Reconnecting && s.last() == Some(&HostState::Open)
        })
        .await;
        host.close();
    }

    #[tokio::test]
    async fn remote_bridge_repeated_open_replaces_the_stale_channel() {
        let relay = start_relay().await;
        let real = tmp_sock("daemon7");
        let _d = upper_daemon(&real);
        let (host, _) = joined_host(&relay, &real, "ROOM7", None).await;
        let key = derive_key("SECRET-abcdefghijklmnop");
        let mut raw = raw_client(&relay, "ROOM7").await;
        let send = |f: Vec<u8>| Message::binary(seal(&key, &f));
        raw.send(send(encode_frame(OPEN, 1, &[]))).await.unwrap();
        raw.send(send(encode_frame(DATA, 1, b"a"))).await.unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        raw.send(send(encode_frame(OPEN, 1, &[]))).await.unwrap();
        raw.send(send(encode_frame(DATA, 1, b"b"))).await.unwrap();

        let mut frames = Vec::new();
        let _ = tokio::time::timeout(Duration::from_millis(300), async {
            while let Some(Ok(m)) = raw.next().await {
                if let Message::Binary(b) = m {
                    let f = decode_frame(&open(&key, &b).unwrap()).unwrap();
                    frames.push((f.ty, f.channel, f.payload));
                }
            }
        })
        .await;
        assert_eq!(frames, [(DATA, 1, b"A".to_vec()), (DATA, 1, b"B".to_vec())]);
        host.close();
    }

    #[tokio::test]
    async fn remote_bridge_end_to_end_with_real_daemon() {
        use crate::daemon::client::{AttachEvents, DaemonClient};
        let h = crate::daemon::server::tests::harness();
        let relay = start_relay().await;
        let local = tmp_sock("local8");
        let (host, _) = joined_host(&relay, &h.sock, "ROOM8", None).await;
        let client = client_bridge(&local, opts(&relay.url, "ROOM8", None), |_, _| {}).unwrap();
        with_timeout(client.ready()).await;

        let rc = DaemonClient::remote(&local);
        with_timeout(rc.ensure_up()).await.unwrap();
        let out = Arc::new(Mutex::new(Vec::new()));
        let o = out.clone();
        let ev = AttachEvents {
            on_output: Box::new(move |b| o.lock().unwrap().extend(b)),
            on_clean_frame: Box::new(|_| {}),
            on_size: Box::new(|_, _| {}),
            on_exit: Box::new(|_| {}),
        };
        let handle = rc.attach("r1", &crate::daemon::registry::tests::args(), ev).await.unwrap();
        handle.write(b"over the relay\n");
        eventually(|| String::from_utf8_lossy(&out.lock().unwrap()).contains("over the relay")).await;
        let list = rc.control("list", None).await.unwrap();
        assert_eq!(list.sessions.unwrap()[0]["key"], "r1");
        rc.control("killAll", None).await.unwrap();
        handle.detach();
        client.close();
        host.close();
    }
}
