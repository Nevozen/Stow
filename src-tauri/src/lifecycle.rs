//! Window visibility and coordinated shutdown shared by close, tray, and updates.

use tauri::{AppHandle, Emitter, Manager};

use crate::{browser::BrowserState, fault::Result, transfer_commands::TransferState};

pub fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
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
        show_main_window(app);
        let _ = app.emit("stow-close-requested", ());
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if shutdown(&app).await.is_ok() {
            app.exit(0);
        }
    });
}
