mod core;
mod daemon;
mod ipc;
mod remote;
mod work;

pub fn run() {
    core::install(ipc::registry());
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![core::ipc])
        .run(tauri::generate_context!())
        .expect("error while running Dripper");
}
