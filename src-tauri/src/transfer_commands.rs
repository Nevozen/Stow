use std::{path::PathBuf, sync::Arc};

use tauri::{AppHandle, Manager, State};

use crate::{
    browser::BrowserState,
    fault::{Fault, Result},
    transfers::{Enqueued, Intent, Job, Preview, Priority, Transfers},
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
pub async fn list_jobs(
    state: State<'_, TransferState>,
    browser: State<'_, BrowserState>,
) -> Result<Vec<Job>> {
    let transfers = Arc::clone(state.get()?);
    let browser = browser.0.as_ref().ok().cloned();
    tauri::async_runtime::spawn_blocking(move || {
        let mut jobs = transfers.jobs()?;
        if let Some(browser) = browser {
            browser.update_jobs(&mut jobs);
        }
        Ok(jobs)
    })
    .await
    .map_err(|_| Fault::ENGINE)?
}

#[tauri::command(async)]
pub fn start_item(
    state: State<'_, TransferState>,
    item_id: String,
    intent: Intent,
    priority: Option<Priority>,
) -> Result<Enqueued> {
    state
        .get()?
        .enqueue(None, &[item_id], intent, priority.unwrap_or_default())
}

#[tauri::command(async)]
pub fn preview_batch(
    state: State<'_, TransferState>,
    batch_id: String,
    ids: Option<Vec<String>>,
) -> Result<Preview> {
    state.get()?.preview(&batch_id, ids)
}

#[tauri::command(async)]
pub fn start_batch(
    state: State<'_, TransferState>,
    batch_id: String,
    ids: Vec<String>,
    priority: Option<Priority>,
) -> Result<Enqueued> {
    state.get()?.enqueue(
        Some(&batch_id),
        &ids,
        Intent::Start,
        priority.unwrap_or_default(),
    )
}

#[tauri::command(async)]
pub fn pause_job(
    state: State<'_, TransferState>,
    browser: State<'_, BrowserState>,
    id: String,
) -> Result<()> {
    if let Ok(browser) = &browser.0
        && browser.pause(&id)?
    {
        return Ok(());
    }
    state.get()?.pause(&id)
}

#[tauri::command(async)]
pub fn resume_job(
    state: State<'_, TransferState>,
    browser: State<'_, BrowserState>,
    id: String,
) -> Result<()> {
    if let Ok(browser) = &browser.0
        && browser.resume(&id)?
    {
        return Ok(());
    }
    state.get()?.resume(&id)
}

#[tauri::command(async)]
pub fn pause_all(state: State<'_, TransferState>, browser: State<'_, BrowserState>) -> Result<u32> {
    let mut paused = state.get()?.pause_all()?;
    if let Ok(browser) = &browser.0
        && browser.pause_tracked()?
    {
        paused += 1;
    }
    Ok(paused)
}

#[tauri::command(async)]
pub fn resume_all(
    state: State<'_, TransferState>,
    browser: State<'_, BrowserState>,
) -> Result<u32> {
    let mut resumed = state.get()?.resume_all()?;
    if let Ok(browser) = &browser.0
        && browser.resume_tracked()?
    {
        resumed += 1;
    }
    Ok(resumed)
}

#[tauri::command]
pub fn remove_jobs(
    state: State<'_, TransferState>,
    ids: Vec<String>,
    delete_files: Option<bool>,
) -> Result<u32> {
    state
        .get()?
        .remove_jobs(&ids, delete_files.unwrap_or(false))
}

#[tauri::command(async)]
pub fn set_job_priority(
    state: State<'_, TransferState>,
    id: String,
    priority: Priority,
) -> Result<()> {
    state.get()?.set_job_priority(&id, priority)
}

#[tauri::command(async)]
pub fn rename_job(state: State<'_, TransferState>, id: String, name: String) -> Result<String> {
    state.get()?.rename_job(&id, &name)
}

#[tauri::command(async)]
pub fn cancel_job(
    state: State<'_, TransferState>,
    browser: State<'_, BrowserState>,
    id: String,
) -> Result<()> {
    if let Ok(browser) = &browser.0
        && browser.cancel(&id)?
    {
        return Ok(());
    }
    state.get()?.cancel(&id)
}

#[tauri::command]
pub async fn stop_and_exit(
    app: AppHandle,
    state: State<'_, TransferState>,
    browser: State<'_, BrowserState>,
) -> Result<()> {
    if let Ok(browser) = &browser.0 {
        browser.shutdown().await?;
    }
    let transfers = state.get()?.clone();
    transfers.shutdown().await?;
    app.exit(0);
    Ok(())
}
