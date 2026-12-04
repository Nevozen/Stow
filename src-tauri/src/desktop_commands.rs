use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use tauri::{AppHandle, State, WebviewWindow};
use tauri_plugin_dialog::DialogExt;

use crate::{
    bulk::{BulkSaved, ReviewLine},
    commands::LibraryState,
    fault::{Fault, Result},
    library::{Library, Settings},
    transfer_commands::TransferState,
    transfers::{JobState, files},
};

#[tauri::command(async)]
pub fn preview_paste(
    state: State<'_, LibraryState>,
    batch_id: String,
    input: String,
) -> Result<Vec<ReviewLine>> {
    state.get()?.preview_paste(&batch_id, &input)
}

#[tauri::command(async)]
pub fn save_paste(
    state: State<'_, LibraryState>,
    batch_id: String,
    urls: Vec<String>,
) -> Result<BulkSaved> {
    state.get()?.save_paste(&batch_id, &urls)
}

#[tauri::command]
pub async fn choose_download_folder(
    window: WebviewWindow,
    state: State<'_, LibraryState>,
    transfers: State<'_, TransferState>,
    use_default: bool,
) -> Result<Settings> {
    let library = state.get()?;
    if use_default {
        return apply_directory(library, None);
    }
    let current = library.settings()?.download_directory;
    let mut picker = window
        .dialog()
        .file()
        .set_parent(&window)
        .set_title("Choose download folder");
    if let Some(directory) = current.as_deref().map(Path::new).or_else(|| {
        transfers
            .get()
            .ok()
            .and_then(|transfers| transfers.default_directory())
    }) {
        picker = picker.set_directory(directory);
    }
    let (send, receive) = tokio::sync::oneshot::channel();
    picker.pick_folder(move |folder| {
        let _ = send.send(folder);
    });
    let selected = receive.await.map_err(|_| Fault::STORAGE)?;
    if let Some(folder) = selected {
        let path = folder.into_path().map_err(|_| Fault::STORAGE)?;
        apply_directory(library, Some(&path))
    } else {
        library.settings()
    }
}

/// The folder downloads go to unless a download prompt picks another.
#[tauri::command(async)]
pub fn save_folder(transfers: State<'_, TransferState>) -> Result<String> {
    path_text(&transfers.get()?.download_root()?)
}

/// Pick a folder for the downloads a prompt is about to start. The download
/// folder in Settings stays as it is.
#[tauri::command]
pub async fn choose_save_folder(
    window: WebviewWindow,
    current: Option<PathBuf>,
) -> Result<Option<String>> {
    let mut picker = window
        .dialog()
        .file()
        .set_parent(&window)
        .set_title("Save to");
    if let Some(directory) = current.filter(|directory| directory.is_dir()) {
        picker = picker.set_directory(directory);
    }
    let (send, receive) = tokio::sync::oneshot::channel();
    picker.pick_folder(move |folder| {
        let _ = send.send(folder);
    });
    match receive.await.map_err(|_| Fault::STORAGE)? {
        Some(folder) => {
            let path = folder.into_path().map_err(|_| Fault::STORAGE)?;
            path_text(&files::directory(&path)?).map(Some)
        }
        None => Ok(None),
    }
}

fn path_text(path: &Path) -> Result<String> {
    path.to_str().map(str::to_owned).ok_or(Fault::STORAGE)
}

fn apply_directory(library: &Library, path: Option<&Path>) -> Result<Settings> {
    let directory = path.map(files::directory).transpose()?;
    let path = directory
        .as_ref()
        .map(|path| path.to_str().ok_or(Fault::STORAGE))
        .transpose()?;
    library.write(|tx| {
        tx.execute(
            "UPDATE settings SET download_directory = ?1 WHERE singleton = 1",
            [path],
        )?;
        Ok(())
    })?;
    library.settings()
}

#[tauri::command(async)]
pub fn update_concurrency(transfers: State<'_, TransferState>, value: u8) -> Result<Settings> {
    transfers.get()?.update_concurrency(value)
}

#[tauri::command(async)]
pub fn update_speed_limit(
    transfers: State<'_, TransferState>,
    value: Option<u64>,
) -> Result<Settings> {
    transfers.get()?.update_speed_limit(value)
}

#[tauri::command(async)]
pub fn update_connections(transfers: State<'_, TransferState>, value: u8) -> Result<Settings> {
    transfers.get()?.update_connections(value)
}

#[tauri::command(async)]
pub fn update_remember_sessions(state: State<'_, LibraryState>, value: bool) -> Result<Settings> {
    state.get()?.update_remember_sessions(value)
}

#[tauri::command(async)]
pub fn update_catch_downloads(state: State<'_, LibraryState>, value: bool) -> Result<Settings> {
    state.get()?.update_catch_downloads(value)
}

#[cfg(windows)]
#[tauri::command(async)]
pub fn update_start_with_windows(
    state: State<'_, LibraryState>,
    startup: State<'_, crate::startup::StartupState>,
    value: bool,
) -> Result<Settings> {
    if let Some(startup) = &startup.0 {
        startup.sync(value)?;
    }
    state.get()?.update_start_with_windows(value)
}

#[tauri::command(async)]
pub fn update_check_updates(state: State<'_, LibraryState>, value: bool) -> Result<Settings> {
    state.get()?.update_check_updates(value)
}

#[tauri::command]
pub fn quit_app(app: AppHandle) {
    crate::lifecycle::request_quit(&app);
}

#[tauri::command(async)]
pub fn next_batch_name(state: State<'_, LibraryState>) -> Result<String> {
    state.get()?.next_batch_name()
}

#[tauri::command(async)]
pub fn forget_sessions(state: State<'_, LibraryState>, item_id: Option<String>) -> Result<()> {
    state.get()?.forget_sessions(item_id.as_deref())
}

/// Move a completed job's file to a user-picked folder; false when the
/// picker is cancelled.
#[tauri::command]
pub async fn move_job_file(
    window: WebviewWindow,
    transfers: State<'_, TransferState>,
    id: String,
) -> Result<bool> {
    let transfers = Arc::clone(transfers.get()?);
    let current = transfers.job(&id)?.directory;
    let mut picker = window
        .dialog()
        .file()
        .set_parent(&window)
        .set_title("Move file to folder");
    if current.is_dir() {
        picker = picker.set_directory(&current);
    }
    let (send, receive) = tokio::sync::oneshot::channel();
    picker.pick_folder(move |folder| {
        let _ = send.send(folder);
    });
    let selected = receive.await.map_err(|_| Fault::STORAGE)?;
    let Some(folder) = selected else {
        return Ok(false);
    };
    let path = folder.into_path().map_err(|_| Fault::STORAGE)?;
    transfers.move_job_file(&id, &path)?;
    Ok(true)
}

/// Pick an image for a batch's thumbnail; false when cancelled.
#[tauri::command]
pub async fn choose_batch_thumbnail(
    window: WebviewWindow,
    state: State<'_, LibraryState>,
    batch_id: String,
) -> Result<bool> {
    let library = state.get()?;
    let (send, receive) = tokio::sync::oneshot::channel();
    window
        .dialog()
        .file()
        .set_parent(&window)
        .set_title("Choose batch thumbnail")
        .add_filter("Images", &["png", "jpg", "jpeg", "webp", "gif"])
        .pick_file(move |file| {
            let _ = send.send(file);
        });
    let selected = receive.await.map_err(|_| Fault::STORAGE)?;
    let Some(file) = selected else {
        return Ok(false);
    };
    let path = file.into_path().map_err(|_| Fault::STORAGE)?;
    library.save_thumbnail(&batch_id, &path)?;
    Ok(true)
}

#[tauri::command(async)]
pub fn remove_batch_thumbnail(state: State<'_, LibraryState>, batch_id: String) -> Result<()> {
    state.get()?.remove_thumbnail(&batch_id)
}

#[tauri::command(async)]
pub fn batch_thumbnail(state: State<'_, LibraryState>, batch_id: String) -> Result<Option<String>> {
    state.get()?.thumbnail_data(&batch_id)
}

/// Test-only shortcut: set a batch thumbnail from a known path so desktop
/// tests can screenshot grid covers without a native file dialog. Exists only
/// in debug builds and only when the test data directory is in use.
#[cfg(debug_assertions)]
#[tauri::command]
pub fn test_set_batch_thumbnail(
    state: State<'_, LibraryState>,
    batch_id: String,
    path: String,
) -> Result<()> {
    if std::env::var_os("STOW_TEST_DATA_DIR").is_none() {
        return Err(Fault::LIBRARY);
    }
    let library = state.get()?;
    library.save_thumbnail(&batch_id, Path::new(&path))?;
    Ok(())
}

#[tauri::command]
pub fn open_download_folder(
    state: State<'_, LibraryState>,
    transfers: State<'_, TransferState>,
) -> Result<()> {
    let directory = state
        .get()?
        .settings()?
        .download_directory
        .map(PathBuf::from)
        .or_else(|| {
            transfers
                .get()
                .ok()
                .and_then(|transfers| transfers.default_directory().map(Path::to_owned))
        })
        .ok_or(Fault::STORAGE)?;
    tauri_plugin_opener::open_path(directory.to_str().ok_or(Fault::STORAGE)?, None::<&str>)
        .map_err(|_| Fault::new("open_folder", "Windows could not open the download folder."))
}

fn managed_file(library: &Library, id: &str) -> Result<PathBuf> {
    let job = library.job(id)?;
    let path = job.path().ok_or(Fault::NOT_FOUND)?;
    if job.state != JobState::Completed || !files::is_managed_file(&job.directory, &path) {
        return Err(Fault::new(
            "file_missing",
            "This file is no longer in the original download folder.",
        ));
    }
    Ok(path)
}

#[tauri::command]
pub fn open_downloaded_file(state: State<'_, LibraryState>, id: String) -> Result<()> {
    let file = managed_file(state.get()?, &id)?;
    tauri_plugin_opener::open_path(file.to_str().ok_or(Fault::STORAGE)?, None::<&str>).map_err(
        |_| {
            Fault::new(
                "open_file",
                "Windows could not open this file. You can reveal it instead.",
            )
        },
    )
}

#[tauri::command]
pub fn reveal_downloaded_file(state: State<'_, LibraryState>, id: String) -> Result<()> {
    let file = managed_file(state.get()?, &id)?;
    tauri_plugin_opener::reveal_item_in_dir(file)
        .map_err(|_| Fault::new("reveal_file", "Windows could not reveal this file."))
}

#[cfg(windows)]
pub struct HandoffSetup(pub crate::browser::setup::Setup);

#[cfg(windows)]
#[tauri::command(async)]
pub fn browser_setup_status(
    setup: State<'_, HandoffSetup>,
    browser: State<'_, crate::browser::BrowserState>,
) -> Result<crate::browser::setup::Status> {
    let seen = browser
        .0
        .as_ref()
        .is_ok_and(|browser| browser.extension_seen());
    Ok(setup.0.status(seen))
}

#[cfg(windows)]
#[tauri::command(async)]
pub fn connect_browsers(
    setup: State<'_, HandoffSetup>,
    browser: State<'_, crate::browser::BrowserState>,
) -> Result<crate::browser::setup::Status> {
    setup.0.connect()?;
    browser_setup_status(setup, browser)
}

#[cfg(windows)]
#[tauri::command(async)]
pub fn open_browser_for_setup(
    setup: State<'_, HandoffSetup>,
    kind: crate::browser::setup::Kind,
) -> Result<()> {
    setup.0.open(kind)
}

#[cfg(windows)]
#[tauri::command]
pub fn reveal_extension_folder(setup: State<'_, HandoffSetup>) -> Result<()> {
    let folder = setup.0.extension_folder().ok_or(Fault::BROWSER_SETUP)?;
    tauri_plugin_opener::reveal_item_in_dir(folder)
        .map_err(|_| Fault::new("reveal_file", "Windows could not show this folder."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chosen_directory_is_validated_and_persists_until_reset() {
        let temp = tempfile::tempdir().unwrap();
        let database = temp.path().join("library.sqlite3");
        let directory = temp.path().join("Chosen folder");
        std::fs::create_dir(&directory).unwrap();
        let library = Library::open(&database).unwrap();
        assert!(apply_directory(&library, Some(&database)).is_err());
        assert!(library.settings().unwrap().download_directory.is_none());
        let stored = apply_directory(&library, Some(&directory))
            .unwrap()
            .download_directory;
        assert_eq!(
            stored.as_deref().map(Path::new),
            Some(files::directory(&directory).unwrap().as_path())
        );
        drop(library);
        let library = Library::open(&database).unwrap();
        assert_eq!(library.settings().unwrap().download_directory, stored);
        assert!(
            apply_directory(&library, None)
                .unwrap()
                .download_directory
                .is_none()
        );
    }
}
