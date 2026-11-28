use std::{path::PathBuf, sync::Arc};

use tauri::{AppHandle, Manager, State};

use crate::{
    fault::{Fault, Result},
    transfers::{Enqueued, Intent, Job, Preview, Transfers},
};

pub struct TransferState(pub Result<Arc<Transfers>>);

impl TransferState {
    pub fn get(&self) -> Result<&Arc<Transfers>> {
        self.0.as_ref().map_err(|error| *error)
    }
}

pub fn default_directory(app: &tauri::App) -> Option<PathBuf> {
    #[cfg(debug_assertions)]
    if let Some(local) = std::env::var_os("STOW_TEST_DATA_DIR") {
        let path = PathBuf::from(local).join("downloads");
        return std::fs::create_dir_all(&path).ok().map(|()| path);
    }
    app.path().download_dir().ok()
}

#[tauri::command]
pub async fn list_jobs(state: State<'_, TransferState>) -> Result<Vec<Job>> {
    let transfers = Arc::clone(state.get()?);
    tauri::async_runtime::spawn_blocking(move || transfers.jobs())
        .await
        .map_err(|_| Fault::ENGINE)?
}

#[tauri::command]
pub fn start_item(
    state: State<'_, TransferState>,
    item_id: String,
    intent: Intent,
) -> Result<Enqueued> {
    state.get()?.enqueue(None, &[item_id], intent)
}

#[tauri::command]
pub fn preview_batch(
    state: State<'_, TransferState>,
    batch_id: String,
    ids: Option<Vec<String>>,
) -> Result<Preview> {
    state.get()?.preview(&batch_id, ids)
}

#[tauri::command]
pub fn start_batch(
    state: State<'_, TransferState>,
    batch_id: String,
    ids: Vec<String>,
) -> Result<Enqueued> {
    state.get()?.enqueue(Some(&batch_id), &ids, Intent::Start)
}

#[tauri::command]
pub fn pause_job(state: State<'_, TransferState>, id: String) -> Result<()> {
    state.get()?.pause(&id)
}

#[tauri::command]
pub fn resume_job(state: State<'_, TransferState>, id: String) -> Result<()> {
    state.get()?.resume(&id)
}

#[tauri::command]
pub fn cancel_job(state: State<'_, TransferState>, id: String) -> Result<()> {
    state.get()?.cancel(&id)
}

#[tauri::command]
pub async fn stop_and_exit(app: AppHandle, state: State<'_, TransferState>) -> Result<()> {
    let transfers = state.get()?.clone();
    transfers.shutdown().await?;
    app.exit(0);
    Ok(())
}
