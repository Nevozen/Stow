//! Window visibility and coordinated shutdown shared by close, tray, and updates.
//!
//! The main window is created only when Stow is shown. A WebView2 that is
//! created hidden, or hidden only at the window level, can keep rendering in
//! the background, so Stow in the tray runs without one until it's opened and
//! hides the WebView itself whenever its window goes to the tray.

use std::{sync::Mutex, time::Duration};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, WebviewWindow, WebviewWindowBuilder};
use tokio::sync::watch;

use crate::{
    browser::BrowserState,
    commands::{self, LibraryState},
    fault::Result,
    transfer_commands::TransferState,
};

const MAIN: &str = "main";

/// Requests for the window that may arrive before its page is listening.
/// The page takes them when it opens and whenever `stow-ui-intent` fires.
#[derive(Default, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Intents {
    close_requested: bool,
    check_updates: bool,
}

#[derive(Default)]
pub struct UiState(Mutex<Intents>);

pub fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(MAIN) {
        reveal(&window);
        return;
    }
    // Building a window from a synchronous command or an event callback can
    // deadlock on Windows, so let the event loop do it.
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || create(&handle));
}

fn create(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(MAIN) {
        reveal(&window);
        return;
    }
    let Some(config) = app
        .config()
        .app
        .windows
        .iter()
        .find(|window| window.label == MAIN)
        .cloned()
    else {
        return;
    };
    let Ok(window) =
        WebviewWindowBuilder::from_config(app, &config).and_then(|builder| builder.build())
    else {
        return;
    };
    if let Some(settings) = app
        .try_state::<LibraryState>()
        .and_then(|state| state.get().ok().and_then(|library| library.settings().ok()))
    {
        commands::apply_chrome_theme(&window, settings.theme);
    }
    reveal(&window);
}

fn reveal(window: &WebviewWindow) {
    let _ = window.as_ref().show();
    let _ = window.unminimize();
    let _ = window.show();
    let _ = window.set_focus();
}

/// Tell an open window when downloads start, finish, or are removed, so a
/// short download shows while it runs instead of only at the next poll.
/// Changes that land within a moment of each other are sent as one event, and
/// nothing is sent while Stow has no window.
pub fn forward_job_changes(app: &AppHandle, mut changes: watch::Receiver<()>) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        while changes.changed().await.is_ok() {
            if app.get_webview_window(MAIN).is_some() {
                let _ = app.emit_to(MAIN, "stow-jobs-changed", ());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    });
}

/// Hide the window to the tray and stop its WebView from rendering.
pub fn hide_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(MAIN) {
        let _ = window.hide();
        let _ = window.as_ref().hide();
    }
}

/// Show the window and ask its page to act, even if the page isn't loaded yet.
pub fn request_ui(app: &AppHandle, set: impl FnOnce(&mut Intents)) {
    if let Some(state) = app.try_state::<UiState>()
        && let Ok(mut intents) = state.0.lock()
    {
        set(&mut intents);
    }
    show_main_window(app);
    let _ = app.emit_to(MAIN, "stow-ui-intent", ());
}

#[tauri::command]
pub fn take_ui_intents(state: tauri::State<'_, UiState>) -> Intents {
    state
        .0
        .lock()
        .map(|mut intents| std::mem::take(&mut *intents))
        .unwrap_or_default()
}

fn has_work(app: &AppHandle) -> bool {
    app.try_state::<TransferState>()
        .is_some_and(|state| state.get().is_ok_and(|transfers| transfers.has_work()))
        || app
            .try_state::<BrowserState>()
            .is_some_and(|state| state.0.as_ref().is_ok_and(|browser| browser.has_work()))
}

pub async fn shutdown(app: &AppHandle) -> Result<()> {
    let browser = app
        .try_state::<BrowserState>()
        .and_then(|state| state.0.as_ref().ok().cloned());
    if let Some(browser) = browser {
        browser.shutdown().await?;
    }
    let transfers = app
        .try_state::<TransferState>()
        .and_then(|state| state.get().ok().cloned());
    if let Some(transfers) = transfers {
        transfers.shutdown().await?;
    }
    Ok(())
}

/// Quit immediately when idle; otherwise ask the visible window to confirm.
pub fn request_quit(app: &AppHandle) {
    if has_work(app) {
        request_ui(app, |intents| intents.close_requested = true);
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if shutdown(&app).await.is_ok() {
            app.exit(0);
        }
    });
}

pub fn request_update_check(app: &AppHandle) {
    request_ui(app, |intents| intents.check_updates = true);
}
