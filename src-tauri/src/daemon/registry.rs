use std::sync::{Arc, Mutex, Weak};

use super::session::{lock, Session, SessionMeta};
use super::spawn::{SpawnArgs, SpawnFn};

const DEFAULT_MAX: usize = 20;

type OnChange = Arc<dyn Fn() + Send + Sync>;

pub struct Registry {
    // Insertion-ordered like the Electron Map, so list() order is stable.
    sessions: Mutex<Vec<(String, Arc<Session>)>>,
    spawn: SpawnFn,
    max: usize,
    on_change: Mutex<Option<OnChange>>,
    me: Weak<Registry>,
}

impl Registry {
    pub fn new(spawn: SpawnFn) -> Arc<Registry> {
        Self::with_max(spawn, DEFAULT_MAX)
    }

    pub fn with_max(spawn: SpawnFn, max: usize) -> Arc<Registry> {
        Arc::new_cyclic(|me| Registry {
            sessions: Mutex::new(Vec::new()),
            spawn,
            max,
            on_change: Mutex::new(None),
            me: me.clone(),
        })
    }

    pub fn set_on_change(&self, f: impl Fn() + Send + Sync + 'static) {
        *lock(&self.on_change) = Some(Arc::new(f));
    }

    fn changed(&self) {
        let f = lock(&self.on_change).clone();
        if let Some(f) = f {
            f();
        }
    }

    pub fn ensure(&self, key: &str, args: &SpawnArgs) -> Result<Arc<Session>, String> {
        let mut map = lock(&self.sessions);
        if let Some((_, s)) = map.iter().find(|(k, _)| k == key) {
            return Ok(s.clone());
        }
        if map.len() >= self.max {
            return Err(format!("session limit reached ({})", self.max));
        }
        let proc = (self.spawn)(args)?;
        let me = self.me.clone();
        let owned_key = key.to_string();
        let session = Session::start(
            key,
            proc,
            args,
            Box::new(move |s| {
                let Some(reg) = me.upgrade() else { return };
                // Only clear if this exact session still owns the key — a kill()
                // followed by a fresh ensure() can rebind the key before the old
                // proc's exit fires, and we must not delete the replacement.
                let removed = {
                    let mut map = lock(&reg.sessions);
                    let before = map.len();
                    map.retain(|(k, cur)| !(k == &owned_key && Arc::ptr_eq(cur, s)));
                    map.len() != before
                };
                if removed {
                    reg.changed();
                }
            }),
        );
        map.push((key.to_string(), session.clone()));
        drop(map);
        self.changed();
        Ok(session)
    }

    pub fn get(&self, key: &str) -> Option<Arc<Session>> {
        lock(&self.sessions).iter().find(|(k, _)| k == key).map(|(_, s)| s.clone())
    }

    pub fn list(&self) -> Vec<SessionMeta> {
        let sessions: Vec<Arc<Session>> = lock(&self.sessions).iter().map(|(_, s)| s.clone()).collect();
        sessions.iter().map(|s| s.meta()).collect()
    }

    // Delete eagerly (not via the async proc-exit path) so an ensure() with the
    // same key right after — e.g. a tab restart — spawns a fresh session
    // instead of re-attaching to the dying one.
    pub fn kill(&self, key: &str) {
        let s = {
            let mut map = lock(&self.sessions);
            let Some(i) = map.iter().position(|(k, _)| k == key) else { return };
            map.remove(i).1
        };
        s.kill();
        self.changed();
    }

    pub fn kill_all(&self) {
        let keys: Vec<String> = lock(&self.sessions).iter().map(|(k, _)| k.clone()).collect();
        for k in keys {
            self.kill(&k);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::daemon::session::Sink;
    use crate::daemon::spawn::spawn_direct;
    use std::time::{Duration, Instant};

    pub fn wait_for(mut f: impl FnMut() -> bool) {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(3) {
            if f() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("wait_for timeout");
    }

    pub fn args() -> SpawnArgs {
        SpawnArgs {
            cwd: std::env::temp_dir().to_string_lossy().into_owned(),
            cmd: "cat".into(),
            args: vec![],
            cols: 80,
            rows: 24,
            profile_id: Some("p1".into()),
        }
    }

    type Log<T> = Arc<Mutex<Vec<T>>>;

    struct Rec {
        out: Log<u8>,
        frames: Log<String>,
        sizes: Log<(u16, u16)>,
        exits: Log<i64>,
    }

    fn rec() -> (Rec, Sink) {
        let r = Rec {
            out: Default::default(),
            frames: Default::default(),
            sizes: Default::default(),
            exits: Default::default(),
        };
        let (o, f, s, e) = (r.out.clone(), r.frames.clone(), r.sizes.clone(), r.exits.clone());
        let sink = Sink {
            output: Box::new(move |b| lock(&o).extend_from_slice(b)),
            clean_frame: Box::new(move |x| lock(&f).push(x.to_string())),
            size: Box::new(move |c, r| lock(&s).push((c, r))),
            exit: Box::new(move |c| lock(&e).push(c)),
        };
        (r, sink)
    }

    struct KillAll(Arc<Registry>);
    impl Drop for KillAll {
        fn drop(&mut self) {
            self.0.kill_all();
        }
    }

    fn reg() -> (Arc<Registry>, KillAll) {
        let r = Registry::new(spawn_direct("cat"));
        (r.clone(), KillAll(r))
    }

    #[test]
    fn daemon_registry_attach_echo_detach_reensure_clean_frame() {
        let (reg, _g) = reg();
        let s1 = reg.ensure("k1", &args()).unwrap();
        assert_eq!(reg.list().len(), 1);
        let (r, sink) = rec();
        let relay = s1.attach(sink, 0, 0, false);
        s1.write(b"hello\n".to_vec());
        wait_for(|| String::from_utf8_lossy(&lock(&r.out)).contains("hello"));

        relay.detach();
        let s2 = reg.ensure("k1", &args()).unwrap();
        assert!(Arc::ptr_eq(&s1, &s2), "re-ensure returns the same live session");

        let (r2, sink2) = rec();
        s2.attach(sink2, 0, 0, false);
        wait_for(|| lock(&r2.frames).join("").contains("hello"));
    }

    #[test]
    fn daemon_registry_effective_size_smallest_wins() {
        let (reg, _g) = reg();
        let s = reg.ensure("sz1", &args()).unwrap();
        let (a, sa) = rec();
        s.attach(sa, 100, 30, false);
        assert_eq!(lock(&a.sizes).last(), Some(&(100, 30)));
        let (b, sb) = rec();
        s.attach(sb, 60, 20, false);
        assert_eq!(lock(&b.sizes).last(), Some(&(60, 20)));
        assert_eq!(lock(&a.sizes).last(), Some(&(60, 20)));
    }

    #[test]
    fn daemon_registry_host_is_authoritative() {
        let (reg, _g) = reg();
        let s = reg.ensure("hostsz1", &args()).unwrap();
        let (h, sh) = rec();
        s.attach(sh, 120, 40, true);
        assert_eq!(lock(&h.sizes).last(), Some(&(120, 40)));
        let (r, sr) = rec();
        s.attach(sr, 60, 20, false);
        assert_eq!(lock(&r.sizes).last(), Some(&(120, 40)));
        assert_eq!(lock(&h.sizes).last(), Some(&(120, 40)));
    }

    #[test]
    fn daemon_registry_width_change_rebroadcasts_clean_frame() {
        let (reg, _g) = reg();
        let s = reg.ensure("refresh1", &args()).unwrap();
        let (a, sa) = rec();
        let ra = s.attach(sa, 80, 24, true);
        s.write(b"some text\n".to_vec());
        wait_for(|| String::from_utf8_lossy(&lock(&a.out)).contains("some text"));
        ra.resize(70, 24);
        wait_for(|| lock(&a.frames).iter().any(|f| f.contains("some text")));
    }

    #[test]
    fn daemon_registry_session_cap() {
        let r = Registry::with_max(spawn_direct("cat"), 20);
        let _g = KillAll(r.clone());
        for i in 0..20 {
            r.ensure(&format!("k{i}"), &args()).unwrap();
        }
        let e = r.ensure("k20", &args()).err().unwrap();
        assert!(e.contains("limit"));
        assert!(r.ensure("k0", &args()).is_ok());
    }

    #[test]
    fn daemon_registry_kill_then_reensure_is_fresh() {
        let (reg, _g) = reg();
        let s1 = reg.ensure("r1", &args()).unwrap();
        let (_r, sink) = rec();
        s1.attach(sink, 0, 0, false);
        reg.kill("r1");
        assert!(reg.get("r1").is_none(), "kill deletes eagerly");
        let s2 = reg.ensure("r1", &args()).unwrap();
        assert!(!Arc::ptr_eq(&s1, &s2));
    }

    #[test]
    fn daemon_registry_proc_exit_removes_session_and_notifies() {
        let (reg, _g) = reg();
        let s = reg.ensure("e1", &args()).unwrap();
        let (r, sink) = rec();
        s.attach(sink, 0, 0, false);
        s.kill();
        wait_for(|| reg.get("e1").is_none());
        wait_for(|| lock(&r.exits).len() == 1);
        assert_eq!(s.meta().status, "exited");
    }
}
