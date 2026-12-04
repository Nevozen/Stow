#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod browser;
mod bulk;
mod commands;
mod desktop_commands;
mod fault;
mod library;
mod lifecycle;
mod link;
#[cfg(windows)]
mod registry;
mod resolvers;
mod sessions;
#[cfg(windows)]
mod startup;
mod thumbnails;
mod transfer_commands;
mod transfers;
mod updates;

use std::sync::Arc;

use tauri::{
    Manager, WindowEvent,
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
};

fn main() {
    #[cfg(windows)]
    if browser::transport::run_if_native_host() {
        return;
    }

    let context = tauri::generate_context!();
    #[cfg(all(windows, debug_assertions))]
    let context = desktop_test_context(context);

    let mut builder = tauri::Builder::default();
    // The library lock already refuses a second copy with an error; bring
    // the running window forward instead, like other download managers.
    // Desktop tests run isolated copies against their own temporary library.
    #[cfg(debug_assertions)]
    let isolated = std::env::var_os("STOW_TEST_DATA_DIR").is_some();
    #[cfg(not(debug_assertions))]
    let isolated = false;
    if !isolated {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, args, _| {
            if args.iter().any(|arg| arg == "--background") {
                return;
            }
            lifecycle::show_main_window(app);
        }));
    }
    builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            let library = commands::open_library(app);
            if let Ok(library) = &library {
                lifecycle::forward_job_changes(app.handle(), library.watch_jobs());
            }
            let transfers = library
                .as_ref()
                .map_err(|error| *error)
                .and_then(|library| {
                    transfers::Transfers::open(
                        Arc::clone(library),
                        transfer_commands::default_directory(app),
                    )
                });
            #[cfg(windows)]
            let browser = library
                .as_ref()
                .map_err(|error| *error)
                .and_then(|library| {
                    browser::transport::start(
                        app.handle(),
                        browser::Browser::new(Arc::clone(library), transfers.clone()),
                    )
                });
            #[cfg(not(windows))]
            let browser = Err(fault::Fault::BROWSER_BRIDGE);
            app.manage(browser::BrowserState(browser));
            #[cfg(windows)]
            if let Ok(directory) = commands::library_directory(app) {
                let setup = handoff_setup(app, &directory);
                setup.refresh();
                app.manage(desktop_commands::HandoffSetup(setup));
            }
            app.manage(transfer_commands::TransferState(transfers));
            app.manage(commands::LibraryState(library.clone()));
            app.manage(lifecycle::UiState::default());

            let mut show_after_update = false;
            if let Ok(directory) = commands::library_directory(app) {
                #[cfg(windows)]
                {
                    #[cfg(debug_assertions)]
                    let startup = startup_state(&directory);
                    #[cfg(not(debug_assertions))]
                    let startup = startup_state();
                    if let (Ok(library), Some(startup)) = (&library, &startup.0)
                        && let Ok(settings) = library.settings()
                    {
                        let _ = startup.sync(settings.start_with_windows);
                    }
                    app.manage(startup);
                }

                let marker = directory.join("show-on-next-launch");
                show_after_update = marker.exists();
                if show_after_update {
                    let _ = std::fs::remove_file(marker);
                }
            }
            let background = std::env::args().any(|arg| arg == "--background");
            if !background || show_after_update {
                lifecycle::show_main_window(app.handle());
            }
            updates::spawn_auto_checks(app.handle(), background && !show_after_update);
            build_tray(app)?;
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
            transfer_commands::list_jobs,
            transfer_commands::start_item,
            transfer_commands::preview_batch,
            transfer_commands::start_batch,
            transfer_commands::pause_job,
            transfer_commands::resume_job,
            transfer_commands::pause_all,
            transfer_commands::resume_all,
            transfer_commands::remove_jobs,
            transfer_commands::set_job_priority,
            transfer_commands::rename_job,
            transfer_commands::cancel_job,
            transfer_commands::stop_and_exit,
            desktop_commands::preview_paste,
            desktop_commands::save_paste,
            desktop_commands::choose_download_folder,
            desktop_commands::save_folder,
            desktop_commands::choose_save_folder,
            desktop_commands::update_concurrency,
            desktop_commands::update_speed_limit,
            desktop_commands::update_connections,
            desktop_commands::update_remember_sessions,
            desktop_commands::update_catch_downloads,
            #[cfg(windows)]
            desktop_commands::update_start_with_windows,
            desktop_commands::update_check_updates,
            desktop_commands::quit_app,
            lifecycle::take_ui_intents,
            desktop_commands::next_batch_name,
            desktop_commands::forget_sessions,
            desktop_commands::move_job_file,
            desktop_commands::choose_batch_thumbnail,
            desktop_commands::remove_batch_thumbnail,
            desktop_commands::batch_thumbnail,
            #[cfg(debug_assertions)]
            desktop_commands::test_set_batch_thumbnail,
            desktop_commands::open_download_folder,
            desktop_commands::open_downloaded_file,
            desktop_commands::reveal_downloaded_file,
            #[cfg(windows)]
            desktop_commands::browser_setup_status,
            #[cfg(windows)]
            desktop_commands::connect_browsers,
            #[cfg(windows)]
            desktop_commands::open_browser_for_setup,
            #[cfg(windows)]
            desktop_commands::reveal_extension_folder,
            browser::continue_browser_download,
            browser::decide_browser_download,
            browser::browser_prompts,
            updates::check_for_updates,
            updates::install_update,
            updates::pending_update,
        ])
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                lifecycle::hide_main_window(window.app_handle());
            }
        })
        .run(context)
        .expect("could not start Stow");
}

fn build_tray(app: &tauri::App) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "tray-open", "Open Stow", true, None::<&str>)?;
    let check = MenuItem::with_id(app, "tray-updates", updates::CHECK_TEXT, true, None::<&str>)?;
    let separator = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, "tray-quit", "Quit Stow", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &check, &separator, &quit])?;
    app.manage(updates::UpdateState::new(check.clone()));
    TrayIconBuilder::new()
        .icon(app.default_window_icon().unwrap().clone())
        .tooltip("Stow")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "tray-open" => lifecycle::show_main_window(app),
            "tray-updates" => lifecycle::request_update_check(app),
            "tray-quit" => lifecycle::request_quit(app),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                lifecycle::show_main_window(tray.app_handle());
            }
        })
        .build(app)?;
    Ok(())
}

#[cfg(all(windows, debug_assertions))]
fn startup_state(directory: &std::path::Path) -> startup::StartupState {
    let exe = std::env::current_exe().unwrap_or_default();
    if std::env::var_os("STOW_TEST_DATA_DIR").is_none() {
        return startup::StartupState(None);
    }
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hash = DefaultHasher::new();
    directory.hash(&mut hash);
    startup::StartupState(Some(startup::Startup::isolated(
        format!(r"Software\StowTests\{:016x}\", hash.finish()),
        exe,
    )))
}

#[cfg(all(windows, not(debug_assertions)))]
fn startup_state() -> startup::StartupState {
    startup::StartupState(Some(startup::Startup::new(
        std::env::current_exe().unwrap_or_default(),
    )))
}

#[cfg(windows)]
fn handoff_setup(app: &tauri::App, directory: &std::path::Path) -> browser::setup::Setup {
    // Without the \\?\ prefix: the user copies this path into a folder picker.
    let extension = app
        .path()
        .resource_dir()
        .ok()
        .map(|resources| dunce::simplified(&resources).join("browser-extension"));
    let exe = std::env::current_exe().unwrap_or_default();
    let setup = browser::setup::Setup::new(directory, extension, exe);
    // Desktop tests keep registry writes in a throwaway subtree and choose
    // which browsers appear installed.
    #[cfg(debug_assertions)]
    if std::env::var_os("STOW_TEST_DATA_DIR").is_some() {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut hash = DefaultHasher::new();
        directory.hash(&mut hash);
        let browsers = std::env::var("STOW_TEST_BROWSERS")
            .unwrap_or_default()
            .split(',')
            .filter_map(|name| serde_json::from_value(serde_json::json!(name.trim())).ok())
            .collect();
        return setup.isolated(
            format!(r"Software\StowTests\{:016x}\", hash.finish()),
            browsers,
        );
    }
    setup
}

#[cfg(all(windows, debug_assertions))]
fn desktop_test_context(mut context: tauri::Context<tauri::Wry>) -> tauri::Context<tauri::Wry> {
    if std::env::var_os("STOW_TEST_DATA_DIR").is_some()
        && let Some(profile) = std::env::var_os("STOW_TEST_WEBVIEW_DIR")
        && let Some(port) = std::env::var("STOW_TEST_DEVTOOLS_PORT")
            .ok()
            .and_then(|port| port.parse::<std::num::NonZeroU16>().ok())
        && let Some(window) = context
            .config_mut()
            .app
            .windows
            .iter_mut()
            .find(|window| window.label == "main")
    {
        // WebView2 can discard DevTools environment arguments on elevated CI runners.
        window.data_directory = Some(profile.into());
        window.additional_browser_args = Some(format!(
            "{} --remote-debugging-address=127.0.0.1 --remote-debugging-port={port}",
            window
                .additional_browser_args
                .as_deref()
                .unwrap_or_default()
        ));
    }
    context
}
