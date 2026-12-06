mod config;
mod fs_ops;
mod harness;
mod locale;
mod project;
mod pty;
mod work;

use std::sync::Mutex;

use tauri::Manager;

pub struct AppState {
    project_root: Mutex<Option<String>>,
    pty: pty::PtyState,
    harness: harness::HarnessState,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            project_root: Mutex::new(None),
            pty: pty::PtyState::default(),
            harness: harness::HarnessState::default(),
        }
    }
}

#[tauri::command]
fn set_project_root(state: tauri::State<'_, AppState>, root: Option<String>) -> Result<(), String> {
    *state.project_root.lock().map_err(|_| "project root lock poisoned".to_string())? = root;
    Ok(())
}

pub fn run() {
    tauri::Builder::default()
        .manage(AppState::default())
        .invoke_handler(tauri::generate_handler![
            fs_ops::open_directory,
            fs_ops::read_dir,
            fs_ops::read_file_text,
            fs_ops::write_file_text,
            fs_ops::create_file,
            fs_ops::create_folder,
            fs_ops::rename_path,
            fs_ops::delete_path,
            fs_ops::reveal_in_finder,
            fs_ops::path_exists,
            config::get_claude_config,
            config::get_cursor_config,
            locale::locale_get,
            locale::locale_set,
            set_project_root,
            project::project_read_spec,
            project::project_write_spec,
            project::project_init,
            project::project_bootstrap_seed,
            project::project_scan_graph,
            project::create_resource,
            project::save_clipboard_image,
            pty::pty_spawn,
            pty::pty_write,
            pty::pty_resize,
            pty::pty_kill,
            harness::harness_list_sessions,
            harness::harness_subscribe,
            harness::harness_unsubscribe,
            work::get_integration_capabilities,
            work::list_integration_connections,
            work::save_integration_connection,
            work::disconnect_integration,
            work::get_connection_secret,
            work::open_external_url,
            work::list_confluence_spaces,
            work::set_confluence_space_filter,
            work::list_jira_projects,
            work::set_jira_project_filter,
            work::pick_onedrive_folders,
            work::open_onedrive_app,
            work::reset_work_data,
            work::get_work_schema,
            work::search_work,
            work::get_work_agenda,
            work::sync_work,
            work::backfill_embeddings,
            work::semantic_search,
            work::rebuild_clusters,
            work::list_clusters,
            work::cluster_members,
            work::summarize_clusters,
            work::relabel_clusters,
            work::relation_search,
        ])
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(data_dir)?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::Destroyed = event {
                if let Some(state) = window.try_state::<AppState>() {
                    state.pty.kill_all();
                    state.harness.shutdown();
                }
            }
        })
        .run(tauri::generate_context!())
        .expect("error while running Dripper");
}
