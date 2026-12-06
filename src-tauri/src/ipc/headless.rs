use std::collections::HashMap;
use std::process::Stdio;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio::sync::Mutex;

use crate::core::{dripper_home, Registry};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HeadlessResult {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub ms: u64,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum StdinMode {
    Args,
    #[default]
    Stdin,
}

#[derive(Debug, Clone, Default)]
pub struct HeadlessOpts {
    pub cmd: String,
    pub args: Vec<String>,
    pub prompt: String,
    pub cwd: String,
    pub timeout_ms: Option<u64>,
    pub stdin_mode: Option<StdinMode>,
}

const ENV_TTL: Duration = Duration::from_secs(5 * 60);

static ENV_CACHE: LazyLock<Mutex<Option<(Instant, HashMap<String, String>)>>> =
    LazyLock::new(|| Mutex::new(None));

// macOS .app launches inherit a minimal env without the user's shell PATH,
// so things installed via Homebrew / npm-global / pnpm / bun aren't found.
// Read the login shell's env once (re-read after a TTL) and layer it over ours.
pub async fn login_env() -> HashMap<String, String> {
    let mut cache = ENV_CACHE.lock().await;
    if let Some((ts, env)) = cache.as_ref() {
        if ts.elapsed() < ENV_TTL {
            return env.clone();
        }
    }
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
    let out = Command::new(shell)
        .args(["-ilc", "env"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .await;
    let mut env: HashMap<String, String> = std::env::vars().collect();
    let Ok(out) = out else {
        return env;
    };
    env.extend(parse_env(&String::from_utf8_lossy(&out.stdout)));
    *cache = Some((Instant::now(), env.clone()));
    env
}

fn parse_env(out: &str) -> Vec<(String, String)> {
    out.split('\n')
        .filter_map(|line| {
            let idx = line.find('=')?;
            (idx > 0).then(|| (line[..idx].to_string(), line[idx + 1..].to_string()))
        })
        .collect()
}

pub async fn run_headless(opts: HeadlessOpts) -> HeadlessResult {
    let timeout = Duration::from_millis(opts.timeout_ms.unwrap_or(60_000));
    let env = login_env().await;
    let started = Instant::now();
    let mode = opts.stdin_mode.unwrap_or_default();
    let mut argv = opts.args.clone();
    if mode == StdinMode::Args {
        argv.push(opts.prompt.clone());
    }

    let spawned = Command::new(&opts.cmd)
        .args(&argv)
        .current_dir(&opts.cwd)
        .env_clear()
        .envs(&env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn();
    let mut child = match spawned {
        Ok(c) => c,
        Err(e) => {
            return HeadlessResult {
                ok: false,
                stdout: String::new(),
                stderr: format!("Error: spawn {} {e}", opts.cmd),
                exit_code: None,
                timed_out: false,
                ms: started.elapsed().as_millis() as u64,
            }
        }
    };

    let mut stdin = child.stdin.take();
    let prompt = opts.prompt.clone();
    tokio::spawn(async move {
        if let Some(s) = stdin.as_mut() {
            if mode == StdinMode::Stdin {
                let _ = s.write_all(prompt.as_bytes()).await;
            }
            let _ = s.shutdown().await;
        }
    });
    let out_task = tokio::spawn(read_all(child.stdout.take()));
    let err_task = tokio::spawn(read_all(child.stderr.take()));

    let mut timed_out = false;
    let status = match tokio::time::timeout(timeout, child.wait()).await {
        Ok(s) => s,
        Err(_) => {
            timed_out = true;
            if let Some(pid) = child.id() {
                unsafe { libc::kill(pid as i32, libc::SIGTERM) };
            }
            child.wait().await
        }
    };
    let stdout = out_task.await.unwrap_or_default();
    let mut stderr = err_task.await.unwrap_or_default();
    let exit_code = match status {
        Ok(s) => s.code(),
        Err(e) => {
            stderr.push_str(&format!("Error: {e}"));
            None
        }
    };
    HeadlessResult {
        ok: !timed_out && exit_code == Some(0),
        stdout,
        stderr,
        exit_code,
        timed_out,
        ms: started.elapsed().as_millis() as u64,
    }
}

async fn read_all<R: tokio::io::AsyncRead + Unpin>(r: Option<R>) -> String {
    let mut buf = Vec::new();
    if let Some(mut r) = r {
        let _ = r.read_to_end(&mut buf).await;
    }
    String::from_utf8_lossy(&buf).into_owned()
}

pub async fn log_headless_trace(kind: &str, r: &HeadlessResult, meta: Value) {
    let dir = dripper_home().join("headless-traces");
    if tokio::fs::create_dir_all(&dir).await.is_err() {
        return;
    }
    let at = iso_now();
    let stamp = at.replace([':', '.'], "-");
    let fp = dir.join(format!("{stamp}-{kind}.json"));
    let body = trace_body(&at, r, meta);
    let text = serde_json::to_string_pretty(&body).unwrap_or_default();
    let _ = tokio::fs::write(fp, text).await;
}

fn trace_body(at: &str, r: &HeadlessResult, meta: Value) -> Value {
    let mut obj = Map::new();
    obj.insert("at".into(), Value::String(at.into()));
    if let Value::Object(m) = meta {
        obj.extend(m);
    }
    obj.insert("result".into(), serde_json::to_value(r).unwrap_or(Value::Null));
    Value::Object(obj)
}

pub fn iso_now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

pub fn register(_r: &mut Registry) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_env_skips_lines_without_key() {
        let got = parse_env("A=1\n=bad\nnoeq\nB=x=y\n");
        assert_eq!(
            got,
            vec![("A".into(), "1".into()), ("B".into(), "x=y".into())]
        );
    }

    #[test]
    fn trace_body_merges_meta_before_result() {
        let r = HeadlessResult {
            ok: true,
            stdout: "o".into(),
            stderr: String::new(),
            exit_code: Some(0),
            timed_out: false,
            ms: 3,
        };
        let v = trace_body("T", &r, serde_json::json!({ "path": "/p" }));
        assert_eq!(v["at"], "T");
        assert_eq!(v["path"], "/p");
        assert_eq!(v["result"]["exitCode"], 0);
        assert_eq!(v["result"]["timedOut"], false);
    }

    #[tokio::test]
    async fn run_headless_stdin_and_args_modes() {
        let r = run_headless(HeadlessOpts {
            cmd: "/bin/cat".into(),
            prompt: "hello".into(),
            cwd: "/".into(),
            ..Default::default()
        })
        .await;
        assert!(r.ok);
        assert_eq!(r.stdout, "hello");

        let r = run_headless(HeadlessOpts {
            cmd: "/bin/echo".into(),
            args: vec!["-n".into()],
            prompt: "hi".into(),
            cwd: "/".into(),
            stdin_mode: Some(StdinMode::Args),
            ..Default::default()
        })
        .await;
        assert_eq!(r.stdout, "hi");
    }

    #[tokio::test]
    async fn run_headless_timeout_and_spawn_error() {
        let r = run_headless(HeadlessOpts {
            cmd: "/bin/sleep".into(),
            args: vec!["5".into()],
            cwd: "/".into(),
            timeout_ms: Some(100),
            ..Default::default()
        })
        .await;
        assert!(r.timed_out);
        assert!(!r.ok);
        assert_eq!(r.exit_code, None);

        let r = run_headless(HeadlessOpts {
            cmd: "/nonexistent/bin".into(),
            cwd: "/".into(),
            ..Default::default()
        })
        .await;
        assert!(!r.ok);
        assert!(r.stderr.starts_with("Error: spawn"));
    }
}
