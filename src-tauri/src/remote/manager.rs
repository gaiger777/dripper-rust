use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde_json::Value;
use tokio::task::JoinHandle;

use super::bridge::{client_bridge, host_bridge, BridgeOpts, ClientBridge, HostBridge, HostState};
use super::pairing::{format_code, generate_code, parse_code, PairCode};
use crate::daemon::client::{local_sock_path, DaemonClient, Subscription};

// Must exceed the host's reconnect backoff ceiling (30s in bridge.rs): on a
// simultaneous idle-drop of both legs, the host can take up to ~30s to rejoin
// the room, so the client has to keep polling past that or it gives up first.
const RECONNECT_GRACE_MS: u64 = 45_000;

pub type OnSessions = Arc<dyn Fn(Vec<Value>) + Send + Sync>;
pub type OnState = Arc<dyn Fn(&'static str) + Send + Sync>;

struct ConnParams {
    relay_url: String,
    code: PairCode,
    on_sessions: OnSessions,
    on_state: OnState,
}

#[derive(Default)]
struct State {
    host: Option<HostBridge>,
    host_code: Option<String>,
    // false between a relay WS drop and the next successful rejoin — the room
    // is gone from the relay during this window so no client can reach us.
    host_live: bool,
    host_seq: u64,

    client: Option<ClientBridge>,
    client_seq: u64,
    remote_client: Option<DaemonClient>,
    unsub: Option<Subscription>,

    // Client reconnection. Once connected, an unexpected relay WS drop (host
    // gone, network blip, relay redeploy) gets a grace window: retry the same
    // room with backoff for up to RECONNECT_GRACE_MS, then re-subscribe and
    // signal "connected" so the renderer re-attaches. If the host never comes
    // back within that window (it quit), give up, clean up, and signal
    // "disconnected" so the renderer returns to the connect form.
    conn: Option<Arc<ConnParams>>,
    // Bumped by disconnect(); an establish() that outlived its connection
    // sees the change and bails without touching the newer one.
    epoch: u64,
    manual_close: bool,
    establishing: bool,
    c_retry_delay: u64,
    c_retry_timer: Option<JoinHandle<()>>,
    // Set on the first drop, cleared on a successful rejoin or a manual
    // disconnect.
    c_deadline: Option<Instant>,
}

static STATE: LazyLock<Mutex<State>> = LazyLock::new(|| Mutex::new(State { c_retry_delay: 500, ..Default::default() }));

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

fn remote_sock() -> std::path::PathBuf {
    crate::core::dripper_home().join("remote-daemon.sock")
}

// Share THIS machine's local daemon socket. Returns the pairing code to
// display. on_live fires on every relay connect/reconnect transition so the
// renderer can reflect "reconnecting" while the share is unreachable.
pub fn start_share(relay_url: &str, on_live: impl Fn(bool) + Send + Sync + 'static) -> Result<String, String> {
    let mut st = state();
    if let Some(code) = &st.host_code {
        return Ok(code.clone());
    }
    if relay_url.is_empty() {
        return Err("relayUrl is not set".into());
    }
    let code = generate_code();
    st.host_seq += 1;
    let seq = st.host_seq;
    let opts = BridgeOpts {
        relay_url: relay_url.to_string(),
        room: code.room.clone(),
        secret: code.secret.clone(),
        heartbeat_ms: None,
    };
    st.host = Some(host_bridge(local_sock_path(), opts, move |s| {
        let mut st = state();
        if st.host_seq != seq || st.host.is_none() {
            return;
        }
        st.host_live = s == HostState::Open;
        on_live(st.host_live);
    }));
    let formatted = format_code(&code);
    st.host_code = Some(formatted.clone());
    Ok(formatted)
}

pub fn stop_share() {
    let mut st = state();
    if let Some(h) = st.host.take() {
        h.close();
    }
    st.host_code = None;
    st.host_live = false;
}

pub fn share_status() -> (bool, Option<String>, bool) {
    let st = state();
    (st.host.is_some(), st.host_code.clone(), st.host_live)
}

// Connect to a remote host. on_sessions is called with the remote session
// list whenever it changes; on_state fires on reconnection transitions. The
// first attempt fails (and self-cleans) when no host is sharing the room, so
// the UI shows a clean error; later attempts retry instead.
pub async fn connect(relay_url: &str, code: &str, on_sessions: OnSessions, on_state: OnState) -> Result<(), String> {
    if relay_url.is_empty() {
        return Err("relayUrl is not set".into());
    }
    let epoch = {
        let mut st = state();
        if st.client.is_some() || st.conn.is_some() {
            disconnect_locked(&mut st);
        }
        let code = parse_code(code)?;
        st.conn = Some(Arc::new(ConnParams { relay_url: relay_url.to_string(), code, on_sessions, on_state }));
        st.manual_close = false;
        st.c_retry_delay = 500;
        st.c_deadline = None;
        st.epoch
    };
    if let Err(e) = establish(false).await {
        let mut st = state();
        if st.epoch == epoch {
            disconnect_locked(&mut st);
        }
        return Err(e);
    }
    Ok(())
}

fn establish(is_reconnect: bool) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send>> {
    Box::pin(async move {
        let (epoch, rc) = {
            let mut st = state();
            let Some(conn) = st.conn.clone() else { return Ok(()) };
            st.establishing = true;
            let sock = remote_sock();
            let _ = std::fs::create_dir_all(crate::core::dripper_home());
            let _ = std::fs::remove_file(&sock);
            st.client_seq += 1;
            let id = st.client_seq;
            let opts = BridgeOpts {
                relay_url: conn.relay_url.clone(),
                room: conn.code.room.clone(),
                secret: conn.code.secret.clone(),
                heartbeat_ms: None,
            };
            let bridge = match client_bridge(&sock, opts, move |_, _| on_client_closed(id)) {
                Ok(b) => b,
                Err(e) => {
                    st.establishing = false;
                    return Err(e);
                }
            };
            st.client = Some(bridge);
            // A remote client never spawns or kills a daemon: on a mismatch it
            // surfaces the failure instead of binding a local one.
            let rc = DaemonClient::remote(&sock);
            st.remote_client = Some(rc.clone());
            (st.epoch, rc)
        };
        // ensure_up() fails (~3s) when the code is valid-format but NO host is
        // sharing that room — the relay closes the client WS (4002), no daemon
        // RESP ever comes, and the probe times out.
        let up = rc.ensure_up().await;
        let mut st = state();
        if st.epoch != epoch {
            return Ok(());
        }
        if let Err(e) = up {
            st.establishing = false;
            teardown_partial(&mut st);
            if is_reconnect {
                schedule_retry(&mut st);
                return Ok(());
            }
            return Err(e);
        }
        let conn = match (&st.conn, &st.remote_client) {
            (Some(c), Some(_)) if !st.manual_close => c.clone(),
            _ => {
                st.establishing = false;
                teardown_partial(&mut st);
                return Ok(());
            }
        };
        let on_sessions = conn.on_sessions.clone();
        st.unsub = Some(rc.subscribe(move |s| on_sessions(s)));
        st.c_retry_delay = 500;
        st.c_deadline = None;
        st.establishing = false;
        if is_reconnect {
            (conn.on_state)("connected");
        }
        Ok(())
    })
}

fn on_client_closed(id: u64) {
    let mut st = state();
    if st.client_seq != id || st.client.is_none() || st.manual_close {
        return;
    }
    if st.c_deadline.is_none() {
        st.c_deadline = Some(Instant::now() + Duration::from_millis(RECONNECT_GRACE_MS));
    }
    teardown_partial(&mut st);
    schedule_retry(&mut st);
}

fn schedule_retry(st: &mut State) {
    if st.manual_close || st.c_retry_timer.is_some() || st.establishing {
        return;
    }
    let Some(conn) = st.conn.clone() else { return };
    if st.c_deadline.is_some_and(|d| Instant::now() > d) {
        give_up(st);
        return;
    }
    (conn.on_state)("reconnecting");
    let delay = st.c_retry_delay;
    st.c_retry_timer = Some(tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(delay)).await;
        state().c_retry_timer = None;
        retry().await;
    }));
    st.c_retry_delay = (st.c_retry_delay * 2).min(30_000);
}

async fn retry() {
    if establish(true).await.is_err() {
        let mut st = state();
        st.establishing = false;
        schedule_retry(&mut st);
    }
}

// The host never came back within the grace window. Tear everything down and
// tell the renderer to return to the connect form.
fn give_up(st: &mut State) {
    let on_state = st.conn.as_ref().map(|c| c.on_state.clone());
    disconnect_locked(st);
    if let Some(f) = on_state {
        f("disconnected");
    }
}

// Drop the live connection objects but keep conn so a retry can rebuild.
fn teardown_partial(st: &mut State) {
    st.unsub = None;
    st.remote_client = None;
    if let Some(c) = st.client.take() {
        c.close();
    }
}

fn disconnect_locked(st: &mut State) {
    st.manual_close = true;
    if let Some(t) = st.c_retry_timer.take() {
        t.abort();
    }
    st.conn = None;
    st.epoch += 1;
    st.establishing = false;
    st.c_deadline = None;
    teardown_partial(st);
}

pub fn disconnect() {
    disconnect_locked(&mut state());
}

// The OS reported the network is back. Recover both legs immediately instead
// of waiting out heartbeat detection (~60s) or the client's grown backoff (up
// to 30s): a blip usually leaves a half-open socket that never fired a close,
// so the relay room sits empty and a fresh "Connect to remote" hits nothing.
// The host force-rejoins; a mid-reconnect client retries now on a fresh grace
// window.
pub fn network_online() {
    let mut st = state();
    if let Some(h) = &st.host {
        h.reconnect_now();
    }
    if st.conn.is_some()
        && !st.manual_close
        && !st.establishing
        && (st.c_deadline.is_some() || st.c_retry_timer.is_some())
    {
        if let Some(t) = st.c_retry_timer.take() {
            t.abort();
        }
        st.c_retry_delay = 500;
        st.c_deadline = Some(Instant::now() + Duration::from_millis(RECONNECT_GRACE_MS));
        tokio::spawn(retry());
    }
}

pub fn connect_status() -> bool {
    state().conn.is_some()
}

pub fn remote_client() -> Option<DaemonClient> {
    state().remote_client.clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::bridge::tests::{eventually, opts, start_relay};

    // One test: the manager is process-global state.
    #[tokio::test(flavor = "multi_thread")]
    async fn remote_manager_connect_reconnect_disconnect_and_no_host() {
        let h = crate::daemon::server::tests::harness();
        let relay = start_relay().await;
        let code = PairCode { room: "MGRROOM".into(), secret: "SECRET-abcdefghijklmnop".into() };
        let host = host_bridge(&h.sock, opts(&relay.url, &code.room, None), |_| {});
        host.ready().await;
        tokio::time::sleep(Duration::from_millis(50)).await;

        let states = Arc::new(Mutex::new(Vec::<&'static str>::new()));
        let sessions = Arc::new(Mutex::new(0usize));
        let (s1, s2) = (states.clone(), sessions.clone());
        connect(
            &relay.url,
            &format_code(&code),
            Arc::new(move |_| *s2.lock().unwrap() += 1),
            Arc::new(move |s| s1.lock().unwrap().push(s)),
        )
        .await
        .unwrap();
        assert!(connect_status());
        let rc = remote_client().unwrap();
        assert!(rc.control("list", None).await.unwrap().ok);
        let ss = sessions.clone();
        eventually(move || *ss.lock().unwrap() > 0).await;

        // Host leg drops (relay closes the client with 4004 "host gone"), host
        // rejoins; the client rides it out inside the grace window.
        host.reconnect_now();
        let st = states.clone();
        eventually(move || st.lock().unwrap().last() == Some(&"connected")).await;
        assert_eq!(states.lock().unwrap().first(), Some(&"reconnecting"));
        assert!(remote_client().unwrap().control("list", None).await.unwrap().ok);

        disconnect();
        assert!(!connect_status());
        assert!(remote_client().is_none());
        host.close();

        let e = connect(&relay.url, "NOHOST-SECRET", Arc::new(|_| {}), Arc::new(|_| {})).await.unwrap_err();
        assert!(e.contains("remote host"), "{e}");
        assert!(!connect_status());
        assert!(connect("", "A-B", Arc::new(|_| {}), Arc::new(|_| {})).await.unwrap_err().contains("relayUrl"));
        assert!(connect(&relay.url, "NOSEP", Arc::new(|_| {}), Arc::new(|_| {})).await.is_err());
    }
}
