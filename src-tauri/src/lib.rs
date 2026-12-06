mod core;
mod daemon;
mod ipc;
mod remote;
mod work;

use tauri::menu::{Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::{AppHandle, Manager, RunEvent, Wry};

pub fn run_pty_daemon() -> i32 {
    daemon::run_pty_daemon()
}

fn teardown() {
    ipc::session::teardown_sessions();
    ipc::harness::shutdown_harness();
    ipc::remote::stop_all();
}

fn build_menu(app: &AppHandle) -> tauri::Result<Menu<Wry>> {
    let (quit, quit_stop) = if ipc::locale::read_locale(app) == "ko" {
        ("Dripper 종료", "종료하고 모든 세션 중지")
    } else {
        ("Quit Dripper", "Quit and Stop All Sessions")
    };
    let quit_stop =
        MenuItem::with_id(app, "quit-stop", quit_stop, true, Some("CmdOrCtrl+Shift+Q"))?;
    let quit = MenuItem::with_id(app, "quit", quit, true, Some("CmdOrCtrl+Q"))?;
    let sep = || PredefinedMenuItem::separator(app);
    let dripper = Submenu::with_items(
        app,
        "Dripper",
        true,
        &[
            &PredefinedMenuItem::about(app, None, None)?,
            &sep()?,
            &PredefinedMenuItem::hide(app, None)?,
            &PredefinedMenuItem::hide_others(app, None)?,
            &PredefinedMenuItem::show_all(app, None)?,
            &sep()?,
            &quit_stop,
            &quit,
        ],
    )?;
    let edit = Submenu::with_items(
        app,
        "Edit",
        true,
        &[
            &PredefinedMenuItem::undo(app, None)?,
            &PredefinedMenuItem::redo(app, None)?,
            &sep()?,
            &PredefinedMenuItem::cut(app, None)?,
            &PredefinedMenuItem::copy(app, None)?,
            &PredefinedMenuItem::paste(app, None)?,
            &PredefinedMenuItem::select_all(app, None)?,
        ],
    )?;
    let view = Submenu::with_items(
        app,
        "View",
        true,
        &[&PredefinedMenuItem::fullscreen(app, None)?],
    )?;
    let window = Submenu::with_items(
        app,
        "Window",
        true,
        &[
            &PredefinedMenuItem::minimize(app, None)?,
            &PredefinedMenuItem::maximize(app, None)?,
            &sep()?,
            &PredefinedMenuItem::close_window(app, None)?,
        ],
    )?;
    Menu::with_items(app, &[&dripper, &edit, &view, &window])
}

pub fn run() {
    core::install(ipc::registry());
    let app = tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![core::ipc])
        .setup(|app| {
            core::set_app(app.handle().clone());
            let menu = build_menu(app.handle())?;
            app.set_menu(menu)?;
            ipc::integrations::init_integrations();
            ipc::maestro::init(app.handle());
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.show();
                let _ = w.set_focus();
            }
            Ok(())
        })
        .on_menu_event(|app, event| match event.id().as_ref() {
            "quit-stop" => {
                daemon::client::local().kill_daemon();
                ipc::remote::stop_all();
                app.exit(0);
            }
            "quit" => app.exit(0),
            _ => {}
        })
        .build(tauri::generate_context!())
        .expect("error while building Dripper");
    app.run(|_app, event| {
        if let RunEvent::Exit = event {
            teardown();
            ipc::integrations::shutdown_integrations();
        }
    });
}
