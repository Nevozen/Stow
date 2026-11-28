#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod fault;
mod library;
mod link;

use tauri::Manager;

fn main() {
    tauri::Builder::default()
        .setup(|app| {
            let library = commands::open_library(app);
            if let (Ok(library), Some(window)) = (&library, app.get_webview_window("main"))
                && let Ok(settings) = library.settings()
            {
                commands::apply_chrome_theme(&window, settings.theme);
            }
            app.manage(commands::LibraryState(library));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_batches,
            commands::create_batch,
            commands::rename_batch,
            commands::delete_batch,
            commands::batch_detail,
            commands::add_link,
            commands::rename_link,
            commands::remove_link,
            commands::move_link,
            commands::original_url,
            commands::open_link,
            commands::get_settings,
            commands::update_preferences,
        ])
        .run(tauri::generate_context!())
        .expect("could not start Stow");
}
