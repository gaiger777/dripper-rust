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

// WKWebView only shows alert()/confirm() panels when the host implements them,
// and wry does not, so confirm() silently returned false (every "delete?"
// cancelled). The shim turns them into a synchronous XHR to this scheme; the
// handler runs on the main thread and shows a native modal.
fn native_dialog(
    request: tauri::http::Request<Vec<u8>>,
) -> tauri::http::Response<Vec<u8>> {
    use rfd::{MessageButtons, MessageDialog, MessageDialogResult, MessageLevel};
    let message = String::from_utf8_lossy(request.body()).into_owned();
    let confirm = request.uri().path() == "/confirm";
    let result = MessageDialog::new()
        .set_title("Dripper")
        .set_description(&message)
        .set_level(if confirm { MessageLevel::Warning } else { MessageLevel::Info })
        .set_buttons(if confirm { MessageButtons::OkCancel } else { MessageButtons::Ok })
        .show();
    let ok = matches!(result, MessageDialogResult::Ok | MessageDialogResult::Yes);
    tauri::http::Response::builder()
        .header("Access-Control-Allow-Origin", "*")
        .header("Content-Type", "text/plain")
        .body(if ok { b"1".to_vec() } else { b"0".to_vec() })
        .unwrap_or_default()
}

pub fn run() {
    core::install(ipc::registry());
    let app = tauri::Builder::default()
        .register_uri_scheme_protocol("dripperdialog", |_ctx, request| native_dialog(request))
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
