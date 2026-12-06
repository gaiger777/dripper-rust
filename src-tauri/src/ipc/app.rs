use std::sync::{LazyLock, Mutex};

use tauri::{AppHandle, Manager};

use crate::core::{arg, ok, Registry};

static PROJECT_ROOT: LazyLock<Mutex<Option<String>>> = LazyLock::new(|| Mutex::new(None));

pub fn project_root() -> Option<String> {
    PROJECT_ROOT.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

fn path_string(f: &rfd::FileHandle) -> String {
    f.path().to_string_lossy().into_owned()
}

// Sheet-attached to the main window like Electron's showOpenDialog(win, …).
pub fn dialog(app: &AppHandle) -> rfd::AsyncFileDialog {
    let d = rfd::AsyncFileDialog::new();
    match app.get_webview_window("main") {
        Some(w) => d.set_parent(&w),
        None => d,
    }
}

pub fn register(r: &mut Registry) {
    r.add("dialog:open_directory", |app, _args| async move {
        let picked = dialog(&app)
            .set_can_create_directories(true)
            .pick_folder()
            .await;
        ok(picked.as_ref().map(path_string))
    });
    r.add("dialog:open_files", |app, _args| async move {
        let picked = dialog(&app).pick_files().await;
        ok(picked.unwrap_or_default().iter().map(path_string).collect::<Vec<_>>())
    });
    r.add("app:set_project_root", |app, args| async move {
        let root: Option<String> = arg(&args, 0)?;
        *PROJECT_ROOT.lock().unwrap_or_else(|e| e.into_inner()) = root.clone();
        super::fs::set_watch_root(&app, root);
        ok(())
    });
}
