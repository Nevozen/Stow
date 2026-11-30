//! Update checks and installation through Tauri's signed updater.

use std::sync::{
    Mutex,
    atomic::{AtomicU64, Ordering},
};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State, ipc::Channel, menu::MenuItem};
use tauri_plugin_updater::{Update, UpdaterExt};
#[cfg(debug_assertions)]
use url::Url;

use crate::{
    commands::{self, LibraryState},
    fault::{Fault, Result},
    lifecycle,
};

pub const CHECK_TEXT: &str = "Check for updates…";

pub struct UpdateState {
    pending: Mutex<Option<Update>>,
    item: MenuItem<tauri::Wry>,
}

impl UpdateState {
    pub fn new(item: MenuItem<tauri::Wry>) -> Self {
        Self {
            pending: Mutex::new(None),
            item,
        }
    }

    fn store(&self, update: Option<Update>) {
        let text = update
            .as_ref()
            .map(|update| format!("Update to Stow {}…", update.version))
            .unwrap_or_else(|| CHECK_TEXT.to_string());
        let _ = self.item.set_text(text);
        if let Ok(mut pending) = self.pending.lock() {
            *pending = update;
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub version: String,
    pub notes: Option<String>,
    pub date: Option<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProgress {
    pub downloaded: u64,
    pub total: Option<u64>,
}

fn info(update: &Update) -> UpdateInfo {
    UpdateInfo {
        version: update.version.clone(),
        notes: update.body.clone(),
        date: update.date.map(|date| date.to_string()),
    }
}

fn builder(app: &AppHandle) -> Result<tauri_plugin_updater::Updater> {
    let builder = app.updater_builder();
    #[cfg(debug_assertions)]
    let builder = match std::env::var("STOW_TEST_UPDATE_URL") {
        Ok(endpoint) => builder
            .endpoints(vec![
                Url::parse(&endpoint).map_err(|_| Fault::UPDATE_CHECK)?,
            ])
            .map_err(|_| Fault::UPDATE_CHECK)?,
        Err(_) => builder,
    };
    builder.build().map_err(|_| Fault::UPDATE_CHECK)
}

async fn check(app: &AppHandle) -> Result<Option<UpdateInfo>> {
    let update = builder(app)?
        .check()
        .await
        .map_err(|_| Fault::UPDATE_CHECK)?;
    let state = app.state::<UpdateState>();
    state.store(update.clone());
    Ok(update.as_ref().map(info))
}

#[tauri::command]
pub async fn check_for_updates(app: AppHandle) -> Result<Option<UpdateInfo>> {
    let update = check(&app).await?;
    if let Some(update) = &update {
        let _ = app.emit("stow-update-available", update);
    }
    Ok(update)
}

#[tauri::command]
pub async fn install_update(
    app: AppHandle,
    state: State<'_, UpdateState>,
    on_progress: Channel<UpdateProgress>,
) -> Result<()> {
    let update = {
        let pending = state.pending.lock().map_err(|_| Fault::UPDATE_NONE)?;
        pending.clone().ok_or(Fault::UPDATE_NONE)?
    };
    let downloaded = AtomicU64::new(0);
    let bytes = update
        .download(
            |chunk, total| {
                let downloaded = downloaded
                    .fetch_add(chunk as u64, Ordering::Relaxed)
                    .saturating_add(chunk as u64);
                let _ = on_progress.send(UpdateProgress { downloaded, total });
            },
            || {
                let downloaded = downloaded.load(Ordering::Relaxed);
                let _ = on_progress.send(UpdateProgress {
                    downloaded,
                    total: Some(downloaded),
                });
            },
        )
        .await
        .map_err(|_| Fault::UPDATE_INSTALL)?;

    if let Ok(directory) = commands::library_directory(&app) {
        let _ = std::fs::write(directory.join("show-on-next-launch"), []);
    }
    if lifecycle::shutdown(&app).await.is_err() {
        app.restart();
    }
    if update.install(bytes).is_err() {
        app.restart();
    }
    Ok(())
}

#[tauri::command]
pub fn pending_update(state: State<'_, UpdateState>) -> Option<UpdateInfo> {
    state
        .pending
        .lock()
        .ok()
        .and_then(|pending| pending.as_ref().map(info))
}

/// Silent daily checks. Desktop tests opt out unless they provide a local endpoint.
/// A launch at sign-in waits longer so the first check stays out of the way of
/// everything else Windows is starting.
pub fn spawn_auto_checks(app: &AppHandle, at_sign_in: bool) {
    #[cfg(debug_assertions)]
    if std::env::var_os("STOW_TEST_DATA_DIR").is_some()
        && std::env::var_os("STOW_TEST_UPDATE_URL").is_none()
    {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(if at_sign_in { 180 } else { 15 })).await;
        let mut last_success: Option<Instant> = None;
        loop {
            let enabled = app
                .try_state::<LibraryState>()
                .and_then(|state| state.get().ok().and_then(|library| library.settings().ok()))
                .is_some_and(|settings| settings.check_updates);
            let due = last_success
                .is_none_or(|instant| instant.elapsed() >= Duration::from_secs(24 * 60 * 60));
            if enabled
                && due
                && let Ok(result) = check(&app).await
            {
                last_success = Some(Instant::now());
                if let Some(update) = result {
                    let _ = app.emit("stow-update-available", update);
                }
            }
            tokio::time::sleep(Duration::from_secs(60 * 60)).await;
        }
    });
}
