use std::cmp::Ordering;
use std::collections::HashSet;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use serde::Serialize;
use tauri::AppHandle;

use crate::core::{arg, emit, err, ok, Registry};

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct DirEntryInfo {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_empty: Option<bool>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SearchMatch {
    pub line: usize,
    pub col: usize,
    pub len: usize,
    pub preview: String,
    pub preview_col: usize,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SearchFileResult {
    pub path: String,
    pub match_count: usize,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceSearchResult {
    pub name_matches: Vec<String>,
    pub content_matches: Vec<SearchFileResult>,
    pub truncated: bool,
}

const MAX_FILE_BYTES: u64 = 2_000_000;
const SEARCH_IGNORE_DIRS: [&str; 5] = [".git", "node_modules", "dist", "release", "coverage"];
const SEARCH_MAX_FILE_BYTES: u64 = 1_000_000;
const SEARCH_MAX_NAME_MATCHES: usize = 100;
// The workspace search only returns per-file match counts (previews are
// fetched lazily per file on expand), so the payload stays small even with
// a generous file cap.
const SEARCH_MAX_CONTENT_FILES: usize = 2000;
const SEARCH_MAX_MATCHES_PER_FILE: usize = 200;
const SEARCH_PREVIEW_MAX: usize = 200;

// Node-style error text ("ENOENT: no such file or directory, scandir '/x'"):
// the renderer pattern-matches the code (FileTree treats ENOENT as empty).
pub fn node_err(e: &io::Error, syscall: &str, p: &str) -> String {
    let (code, desc) = match e.raw_os_error() {
        Some(libc::ENOENT) => ("ENOENT", "no such file or directory"),
        Some(libc::EACCES) => ("EACCES", "permission denied"),
        Some(libc::EPERM) => ("EPERM", "operation not permitted"),
        Some(libc::EEXIST) => ("EEXIST", "file already exists"),
        Some(libc::ENOTDIR) => ("ENOTDIR", "not a directory"),
        Some(libc::EISDIR) => ("EISDIR", "illegal operation on a directory"),
        Some(libc::ENOTEMPTY) => ("ENOTEMPTY", "directory not empty"),
        _ => return e.to_string(),
    };
    format!("{code}: {desc}, {syscall} '{p}'")
}

// Approximates JS a.localeCompare(b): case-insensitive first, lowercase first on ties.
pub fn locale_cmp(a: &str, b: &str) -> Ordering {
    a.to_lowercase()
        .cmp(&b.to_lowercase())
        .then_with(|| b.cmp(a))
}

fn utf16(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn utf16_find(hay: &[u16], needle: &[u16]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    hay.windows(needle.len()).position(|w| w == needle)
}

fn make_preview(line: &[u16], col: usize, len: usize) -> (String, usize) {
    if line.len() <= SEARCH_PREVIEW_MAX {
        return (String::from_utf16_lossy(line), col);
    }
    let start = (col as i64 - 40)
        .min(line.len() as i64 - SEARCH_PREVIEW_MAX as i64)
        .max(0) as usize;
    let end = (start + SEARCH_PREVIEW_MAX.max(len + 80)).min(line.len());
    (String::from_utf16_lossy(&line[start..end]), col - start)
}

fn has_nul_prefix(buf: &[u8]) -> bool {
    buf[..buf.len().min(8000)].contains(&0)
}

fn fold(s: &str, case_sensitive: bool) -> String {
    if case_sensitive {
        s.to_string()
    } else {
        s.to_lowercase()
    }
}

fn read_small(p: &Path) -> Option<Vec<u8>> {
    let meta = std::fs::metadata(p).ok()?;
    if meta.len() > SEARCH_MAX_FILE_BYTES {
        return None;
    }
    std::fs::read(p).ok()
}

fn count_content_matches(p: &Path, needle: &str, case_sensitive: bool) -> usize {
    let Some(buf) = read_small(p) else {
        return 0;
    };
    if has_nul_prefix(&buf) {
        return 0;
    }
    let hay = fold(&String::from_utf8_lossy(&buf), case_sensitive);
    if !hay.contains(needle) {
        return 0;
    }
    hay.split('\n').filter(|l| l.contains(needle)).count()
}

fn search_workspace(root: &Path, query: &str, case_sensitive: bool) -> WorkspaceSearchResult {
    let mut result = WorkspaceSearchResult::default();
    if query.trim().encode_utf16().count() >= 2 {
        let needle = fold(query, case_sensitive);
        walk_search(root, &needle, case_sensitive, &mut result);
    }
    result
}

fn walk_search(dir: &Path, needle: &str, case_sensitive: bool, result: &mut WorkspaceSearchResult) {
    if result.name_matches.len() >= SEARCH_MAX_NAME_MATCHES
        && result.content_matches.len() >= SEARCH_MAX_CONTENT_FILES
    {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<(String, std::fs::FileType)> = rd
        .flatten()
        .filter_map(|e| Some((e.file_name().to_string_lossy().into_owned(), e.file_type().ok()?)))
        .collect();
    entries.sort_by(|a, b| {
        a.1.is_dir()
            .cmp(&b.1.is_dir())
            .then_with(|| locale_cmp(&a.0.to_lowercase(), &b.0.to_lowercase()))
    });
    for (name, ft) in entries {
        let full = dir.join(&name);
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            if !SEARCH_IGNORE_DIRS.contains(&name.as_str()) {
                walk_search(&full, needle, case_sensitive, result);
            }
            continue;
        }
        if !ft.is_file() {
            continue;
        }
        if fold(&name, case_sensitive).contains(needle)
            && result.name_matches.len() < SEARCH_MAX_NAME_MATCHES
        {
            result.name_matches.push(full.to_string_lossy().into_owned());
            if result.name_matches.len() >= SEARCH_MAX_NAME_MATCHES {
                result.truncated = true;
            }
        }
        if result.content_matches.len() < SEARCH_MAX_CONTENT_FILES {
            let n = count_content_matches(&full, needle, case_sensitive);
            if n > 0 {
                result.content_matches.push(SearchFileResult {
                    path: full.to_string_lossy().into_owned(),
                    match_count: n,
                });
                if result.content_matches.len() >= SEARCH_MAX_CONTENT_FILES {
                    result.truncated = true;
                }
            }
        }
    }
}

fn search_file_matches(p: &Path, query: &str, case_sensitive: bool) -> Vec<SearchMatch> {
    let Some(buf) = read_small(p) else {
        return vec![];
    };
    let text = String::from_utf8_lossy(&buf);
    let needle = utf16(&fold(query, case_sensitive));
    let qlen = query.encode_utf16().count();
    let hay_text = fold(&text, case_sensitive);
    let mut matches = vec![];
    for (i, (line, hay)) in text.split('\n').zip(hay_text.split('\n')).enumerate() {
        if matches.len() >= SEARCH_MAX_MATCHES_PER_FILE {
            break;
        }
        let Some(col) = utf16_find(&utf16(hay), &needle) else {
            continue;
        };
        let (preview, preview_col) = make_preview(&utf16(line), col, qlen);
        matches.push(SearchMatch {
            line: i + 1,
            col,
            len: qlen,
            preview,
            preview_col,
        });
    }
    matches
}

async fn is_dir_empty(p: &Path) -> bool {
    match tokio::fs::read_dir(p).await {
        Ok(mut rd) => matches!(rd.next_entry().await, Ok(None)),
        Err(_) => false,
    }
}

async fn read_dir(dir: &str) -> Result<Vec<DirEntryInfo>, String> {
    let mut rd = tokio::fs::read_dir(dir)
        .await
        .map_err(|e| node_err(&e, "scandir", dir))?;
    let mut entries = vec![];
    while let Some(d) = rd.next_entry().await.map_err(|e| node_err(&e, "scandir", dir))? {
        let full = Path::new(dir).join(d.file_name());
        let is_dir = d.file_type().await.map(|t| t.is_dir()).unwrap_or(false);
        entries.push(DirEntryInfo {
            name: d.file_name().to_string_lossy().into_owned(),
            path: full.to_string_lossy().into_owned(),
            is_dir,
            is_empty: if is_dir { Some(is_dir_empty(&full).await) } else { None },
        });
    }
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| locale_cmp(&a.name.to_lowercase(), &b.name.to_lowercase()))
    });
    Ok(entries)
}

async fn read_file_text(p: &str) -> Result<String, String> {
    let meta = tokio::fs::metadata(p).await.map_err(|e| node_err(&e, "stat", p))?;
    if meta.is_dir() {
        return Err("path is a directory".into());
    }
    if meta.len() > MAX_FILE_BYTES {
        return Err(format!(
            "file too large: {} bytes (max {MAX_FILE_BYTES})",
            meta.len()
        ));
    }
    let buf = tokio::fs::read(p).await.map_err(|e| node_err(&e, "open", p))?;
    if has_nul_prefix(&buf) {
        return Err("binary file (contains NUL bytes)".into());
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

async fn write_file_text(p: &str, content: &str) -> Result<(), String> {
    if tokio::fs::metadata(p).await.is_ok_and(|m| m.is_dir()) {
        return Err("path is a directory".into());
    }
    tokio::fs::write(p, content).await.map_err(|e| node_err(&e, "open", p))
}

async fn create_file(p: &str) -> Result<(), String> {
    if Path::new(p).exists() {
        return Err("file already exists".into());
    }
    if let Some(dir) = Path::new(p).parent() {
        tokio::fs::create_dir_all(dir).await.map_err(|e| node_err(&e, "mkdir", p))?;
    }
    tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(p)
        .await
        .map(|_| ())
        .map_err(|e| node_err(&e, "open", p))
}

async fn create_folder(p: &str) -> Result<(), String> {
    if Path::new(p).exists() {
        return Err("folder already exists".into());
    }
    tokio::fs::create_dir_all(p).await.map_err(|e| node_err(&e, "mkdir", p))
}

async fn rename_path(from: &str, to: &str) -> Result<(), String> {
    if from == to {
        return Ok(());
    }
    if Path::new(to).exists() {
        return Err("target already exists".into());
    }
    tokio::fs::rename(from, to)
        .await
        .map_err(|e| node_err(&e, "rename", &format!("{from}' -> '{to}")))
}

// Electron's shell.trashItem uses NSFileManager; trash's default Finder method
// goes through AppleScript (automation prompt + trash sound).
fn delete_path(p: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        use trash::macos::{DeleteMethod, TrashContextExtMacos};
        let mut ctx = trash::TrashContext::default();
        ctx.set_delete_method(DeleteMethod::NsFileManager);
        ctx.delete(p).map_err(err)
    }
    #[cfg(not(target_os = "macos"))]
    {
        trash::delete(p).map_err(err)
    }
}

fn reveal(p: &str) {
    let _ = std::process::Command::new("open").args(["-R", p]).spawn();
}

// One watcher follows the active project root (set via app:set_project_root).
// External create/modify/delete under the root is coalesced and broadcast to
// the renderer so the file tree and open editor tabs can refresh themselves.
// Heavy/noisy dirs are ignored — without this, `.git` (every commit) and
// `node_modules` would fire a constant stream of events.
const WATCH_IGNORE: [&str; 6] = [".git", "node_modules", "dist", "release", ".cache", ".DS_Store"];
const COALESCE: Duration = Duration::from_millis(120);

#[derive(Default)]
struct WatchState {
    watcher: Option<RecommendedWatcher>,
    generation: u64,
    pending: Vec<String>,
    seen: HashSet<String>,
    scheduled: bool,
}

static WATCH: LazyLock<Mutex<WatchState>> = LazyLock::new(|| Mutex::new(WatchState::default()));

fn is_ignored(rel: &Path) -> bool {
    rel.components().any(|c| match c {
        Component::Normal(s) => WATCH_IGNORE.contains(&s.to_string_lossy().as_ref()),
        _ => false,
    })
}

// FSEvents may report the canonical path (/private/var/… for /var/…), so try
// both the root as given and its canonical form when relativizing.
fn relativize(root: &Path, canon: &Path, p: &Path) -> Option<PathBuf> {
    p.strip_prefix(root)
        .or_else(|_| p.strip_prefix(canon))
        .ok()
        .map(Path::to_path_buf)
}

fn schedule(app: &AppHandle, generation: u64, p: String) {
    let mut st = WATCH.lock().unwrap_or_else(|e| e.into_inner());
    if st.generation != generation {
        return;
    }
    if st.seen.insert(p.clone()) {
        st.pending.push(p);
    }
    if st.scheduled {
        return;
    }
    st.scheduled = true;
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(COALESCE).await;
        let paths = {
            let mut st = WATCH.lock().unwrap_or_else(|e| e.into_inner());
            if st.generation != generation {
                return;
            }
            st.scheduled = false;
            st.seen.clear();
            std::mem::take(&mut st.pending)
        };
        if !paths.is_empty() {
            emit(&app, "fs:changed", serde_json::json!({ "paths": paths }));
        }
    });
}

// The old watcher is dropped outside the lock: FSEvents' drop joins its
// callback thread, which may itself be waiting on WATCH.
pub fn set_watch_root(app: &AppHandle, root: Option<String>) {
    let (old, generation) = {
        let mut st = WATCH.lock().unwrap_or_else(|e| e.into_inner());
        st.generation += 1;
        st.pending.clear();
        st.seen.clear();
        st.scheduled = false;
        (st.watcher.take(), st.generation)
    };
    drop(old);
    let Some(root) = root.filter(|r| !r.is_empty()) else {
        return;
    };
    let root = PathBuf::from(root);
    let canon = std::fs::canonicalize(&root).unwrap_or_else(|_| root.clone());
    let app = app.clone();
    let cb_root = root.clone();
    let handler = move |res: notify::Result<notify::Event>| match res {
        Ok(ev) => {
            if matches!(ev.kind, EventKind::Access(_)) {
                return;
            }
            for p in ev.paths {
                let Some(rel) = relativize(&cb_root, &canon, &p) else {
                    continue;
                };
                if rel.as_os_str().is_empty() || is_ignored(&rel) {
                    continue;
                }
                schedule(&app, generation, cb_root.join(rel).to_string_lossy().into_owned());
            }
        }
        Err(e) => eprintln!("[fs-watch] watcher error: {e}"),
    };
    let watcher = notify::recommended_watcher(handler).and_then(|mut w| {
        w.watch(&root, RecursiveMode::Recursive)?;
        Ok(w)
    });
    let w = match watcher {
        Ok(w) => w,
        Err(e) => {
            eprintln!("[fs-watch] watcher error: {e}");
            return;
        }
    };
    let stale = {
        let mut st = WATCH.lock().unwrap_or_else(|e| e.into_inner());
        if st.generation == generation {
            st.watcher = Some(w);
            None
        } else {
            Some(w)
        }
    };
    drop(stale);
}

pub fn register(r: &mut Registry) {
    r.add("fs:read_dir", |_app, args| async move {
        let p: String = arg(&args, 0)?;
        ok(read_dir(&p).await?)
    });
    r.add("fs:read_file_text", |_app, args| async move {
        let p: String = arg(&args, 0)?;
        ok(read_file_text(&p).await?)
    });
    r.add("fs:write_file_text", |_app, args| async move {
        let p: String = arg(&args, 0)?;
        let c: String = arg(&args, 1)?;
        ok(write_file_text(&p, &c).await?)
    });
    r.add("fs:create_file", |_app, args| async move {
        let p: String = arg(&args, 0)?;
        ok(create_file(&p).await?)
    });
    r.add("fs:create_folder", |_app, args| async move {
        let p: String = arg(&args, 0)?;
        ok(create_folder(&p).await?)
    });
    r.add("fs:rename", |_app, args| async move {
        let from: String = arg(&args, 0)?;
        let to: String = arg(&args, 1)?;
        ok(rename_path(&from, &to).await?)
    });
    r.add("fs:delete", |_app, args| async move {
        let p: String = arg(&args, 0)?;
        tokio::task::spawn_blocking(move || delete_path(&p))
            .await
            .map_err(err)??;
        ok(())
    });
    r.add("fs:reveal", |_app, args| async move {
        let p: String = arg(&args, 0)?;
        reveal(&p);
        ok(())
    });
    r.add("fs:exists", |_app, args| async move {
        let p: String = arg(&args, 0)?;
        ok(tokio::fs::try_exists(&p).await.unwrap_or(false))
    });
    r.add("fs:search", |_app, args| async move {
        let root: String = arg(&args, 0)?;
        let query: String = arg(&args, 1)?;
        let cs: Option<bool> = arg(&args, 2)?;
        let res = tokio::task::spawn_blocking(move || {
            search_workspace(Path::new(&root), &query, cs.unwrap_or(false))
        })
        .await
        .map_err(err)?;
        ok(res)
    });
    r.add("fs:search_file", |_app, args| async move {
        let p: String = arg(&args, 0)?;
        let query: String = arg(&args, 1)?;
        let cs: Option<bool> = arg(&args, 2)?;
        let res = tokio::task::spawn_blocking(move || {
            search_file_matches(Path::new(&p), &query, cs.unwrap_or(false))
        })
        .await
        .map_err(err)?;
        ok(res)
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp() -> PathBuf {
        let d = std::env::temp_dir().join(format!("dripper-fs-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[tokio::test]
    async fn read_dir_sorts_dirs_first_and_flags_empty() {
        let d = tmp();
        std::fs::create_dir(d.join("b-empty")).unwrap();
        std::fs::create_dir(d.join("A-full")).unwrap();
        std::fs::write(d.join("A-full/x"), "").unwrap();
        std::fs::write(d.join("a.txt"), "").unwrap();
        let e = read_dir(d.to_str().unwrap()).await.unwrap();
        let names: Vec<_> = e.iter().map(|x| x.name.as_str()).collect();
        assert_eq!(names, vec!["A-full", "b-empty", "a.txt"]);
        assert_eq!(e[0].is_empty, Some(false));
        assert_eq!(e[1].is_empty, Some(true));
        let v = serde_json::to_value(&e[2]).unwrap();
        assert!(v.get("is_empty").is_none());
        let missing = read_dir(d.join("nope").to_str().unwrap()).await.unwrap_err();
        assert!(missing.starts_with("ENOENT: no such file or directory, scandir"));
    }

    #[tokio::test]
    async fn file_ops() {
        let d = tmp();
        let f = d.join("sub/new.txt");
        let fs_ = f.to_str().unwrap();
        create_file(fs_).await.unwrap();
        assert_eq!(create_file(fs_).await.unwrap_err(), "file already exists");
        write_file_text(fs_, "héllo").await.unwrap();
        assert_eq!(read_file_text(fs_).await.unwrap(), "héllo");
        assert_eq!(
            read_file_text(d.to_str().unwrap()).await.unwrap_err(),
            "path is a directory"
        );
        std::fs::write(d.join("bin"), [1u8, 0, 2]).unwrap();
        assert!(read_file_text(d.join("bin").to_str().unwrap()).await.is_err());
        let g = d.join("g.txt");
        rename_path(fs_, g.to_str().unwrap()).await.unwrap();
        assert!(g.exists());
        std::fs::write(&f, "").unwrap();
        assert_eq!(
            rename_path(fs_, g.to_str().unwrap()).await.unwrap_err(),
            "target already exists"
        );
        assert_eq!(
            create_folder(d.join("sub").to_str().unwrap()).await.unwrap_err(),
            "folder already exists"
        );
    }

    #[test]
    fn workspace_search() {
        let d = tmp();
        std::fs::create_dir_all(d.join("node_modules")).unwrap();
        std::fs::write(d.join("node_modules/foo.js"), "Foo").unwrap();
        std::fs::write(d.join("foo.md"), "a Foo\nfoo foo\nbar").unwrap();
        std::fs::write(d.join("other.txt"), "nothing").unwrap();
        let r = search_workspace(&d, "foo", false);
        assert_eq!(r.name_matches.len(), 1);
        assert_eq!(r.content_matches.len(), 1);
        assert_eq!(r.content_matches[0].match_count, 2);
        let r = search_workspace(&d, "Foo", true);
        assert_eq!(r.content_matches[0].match_count, 1);
        assert!(r.name_matches.is_empty());
        assert_eq!(search_workspace(&d, " f ", false), WorkspaceSearchResult::default());
    }

    #[test]
    fn file_search_uses_utf16_columns() {
        let d = tmp();
        let p = d.join("x.txt");
        std::fs::write(&p, "😀 Needle\nnone\nneedle").unwrap();
        let m = search_file_matches(&p, "needle", false);
        assert_eq!(m.len(), 2);
        assert_eq!((m[0].line, m[0].col, m[0].len), (1, 3, 6));
        assert_eq!(m[1].line, 3);
        assert_eq!(m[0].preview, "😀 Needle");
    }

    #[test]
    fn long_line_preview_window() {
        let line: Vec<u16> = utf16(&"x".repeat(500));
        let (p, pc) = make_preview(&line, 300, 5);
        assert_eq!(p.len(), 200);
        assert_eq!(pc, 40);
        let (_, pc) = make_preview(&line, 490, 5);
        assert_eq!(pc, 190);
    }

    #[test]
    fn watch_ignore() {
        assert!(is_ignored(Path::new("a/.git/HEAD")));
        assert!(is_ignored(Path::new("node_modules")));
        assert!(!is_ignored(Path::new("src/distance.ts")));
        let root = Path::new("/r");
        assert_eq!(
            relativize(root, Path::new("/private/r"), Path::new("/private/r/a/b")),
            Some(PathBuf::from("a/b"))
        );
    }
}
