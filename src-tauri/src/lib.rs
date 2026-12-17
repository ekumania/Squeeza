mod files;

/// Expands dropped/picked paths (files or folders) into queue entries.
#[tauri::command]
fn collect_files(paths: Vec<String>, recursive: bool) -> Vec<files::FileEntry> {
    files::collect(&paths, recursive)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![collect_files])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
